//! A shared cache whose missing value one instance loads, under a lock, while the others wait.

use std::{
    fmt,
    hash::Hasher,
    time::{Duration, SystemTime},
};

use siphasher::sip::SipHasher24;
use sisa_caching_core::{
    CacheOptions, CacheStore, CacheValue, cache::CacheError, clock::Clock, locker::KeyGuard,
};
use tokio::time::{sleep, timeout};

use crate::{
    LockGuard, LockOptions, LockProvider, RedisLocks,
    redis::Script,
    sisa_caching_redis::{RedisCacheStore, RedisConnection},
};

/// How long one call to the cache or the locks may take before the value is loaded without them.
const IO: Duration = Duration::from_millis(250);

/// Writes the value only while the key has none, in one step on the cache's server: a holder
/// whose lease ran out may resume between the check of its lease and this write.
const FILL: &str = r"
if redis.call('EXISTS', KEYS[1]) ~= 0 then
  return 0
end
-- Redis does not roll back earlier script writes on command errors.
-- Check permissions before writing on servers that support the ACL API.
if redis.acl_check_cmd and not redis.acl_check_cmd('PEXPIRE', KEYS[1], ARGV[3]) then
  return redis.error_reply('cache expiry denied')
end
redis.call('HSET', KEYS[1], 'value', ARGV[1], 'created_at', ARGV[2], 'ttl_ms', ARGV[3])
local expiry = redis.pcall('PEXPIRE', KEYS[1], ARGV[3])
if expiry ~= 1 then
  redis.call('DEL', KEYS[1])
  return redis.error_reply('cache expiry failed')
end
return 1
";

/// A shared Redis cache that loads a missing value once for all callers, in this process and in
/// the others. Use the same cache name and lock namespace on every instance.
#[derive(Clone)]
pub struct LockedCache<C: RedisConnection> {
    store: RedisCacheStore<C>,
    connection: C,
    fill: Script,
}

// The cache's name; never the connection.
impl<C: RedisConnection> fmt::Debug for LockedCache<C> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LockedCache")
            .field("name", self.store.name())
            .finish_non_exhaustive()
    }
}

impl<C: RedisConnection> LockedCache<C> {
    /// The cache `name` on `connection`.
    pub fn new(name: &str, connection: C) -> Result<Self, CacheError> {
        Ok(Self {
            store: RedisCacheStore::new(name, connection.clone())?,
            connection,
            fill: Script::new(FILL),
        })
    }

    /// The sisa-caching store underneath, for other reads and for removing a value.
    pub fn store(&self) -> &RedisCacheStore<C> {
        &self.store
    }

    async fn read<V: CacheValue>(&self, key: &str) -> Result<Option<V>, ()> {
        timeout(IO, self.store.get(key))
            .await
            .map_err(|_| ())?
            .map_err(|_| ())
    }

    async fn publish<V: CacheValue>(&self, key: &str, value: &V, ttl: Duration, guard: &LockGuard) {
        if ttl.is_zero() || CacheOptions::with_ttl(ttl).validate().is_err() {
            return;
        }

        let Ok(encoded) = serde_json::to_vec(value) else {
            tracing::warn!(cache = %self.store.name(), "a loaded value couldn't be encoded for the cache");

            return;
        };

        let created = self
            .store
            .clock()
            .now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        let mut connection = self.connection.clone();
        let mut command = self.fill.key(self.store.name().format_key(key));
        command
            .arg(encoded)
            .arg(created.as_millis() as u64)
            .arg(ttl.as_nanos().div_ceil(1_000_000) as u64);

        if guard.is_lost() {
            return;
        }

        match timeout(IO, command.invoke_async::<bool>(&mut connection)).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                tracing::warn!(cache = %self.store.name(), kind = ?error.kind(), "a loaded value wasn't cached");
            }
            Err(_) => {
                tracing::warn!(cache = %self.store.name(), "caching a loaded value timed out");
            }
        }
    }

    /// The cached value, or the one `load` returns, which one caller at a time loads under a lock
    /// and caches for `ttl`.
    ///
    /// When the cache or the locks fail, the caller loads the value itself and doesn't cache it.
    /// A value that was cached meanwhile stays; the caller still gets the one it loaded.
    pub async fn get_or_compute_locked<V, L, F, Fut, E>(
        &self,
        key: &str,
        ttl: Duration,
        locks: &RedisLocks<L>,
        load: F,
    ) -> Result<V, E>
    where
        V: CacheValue,
        L: RedisConnection,
        F: FnOnce() -> Fut + Send,
        Fut: Future<Output = Result<V, E>> + Send,
        E: Send,
    {
        match self.read(key).await {
            Ok(Some(value)) => return Ok(value),
            Err(()) => return load().await,
            Ok(None) => {}
        }

        let local = self.store.locker().lock(key).await;
        let mut hash = SipHasher24::new();
        hash.write(self.store.name().format_key(key).as_bytes());
        let name = format!("cache:{:016x}", hash.finish());
        let lease = LockOptions::lease(Duration::from_secs(3));

        let guard = loop {
            match self.read(key).await {
                Ok(Some(value)) => return Ok(value),
                Err(()) => {
                    drop(local);

                    return load().await;
                }
                Ok(None) => {}
            }

            match timeout(IO, locks.try_acquire(&name, &lease)).await {
                Ok(Ok(Some(guard))) => break guard,
                Ok(Ok(None)) => sleep(Duration::from_millis(50)).await,
                _ => {
                    drop(local);

                    return load().await;
                }
            }
        };

        self.load_under_lease(key, ttl, local, guard, load).await
    }

    /// Loads and caches the value while `guard` is held, unless another caller cached it since.
    async fn load_under_lease<V: CacheValue, E, Fut: Future<Output = Result<V, E>>>(
        &self,
        key: &str,
        ttl: Duration,
        local: KeyGuard<'_>,
        guard: LockGuard,
        load: impl FnOnce() -> Fut,
    ) -> Result<V, E> {
        match self.read(key).await {
            Ok(Some(value)) => Ok(value),
            Err(()) => {
                drop(guard);
                drop(local);

                load().await
            }
            Ok(None) => {
                let value = load().await?;
                self.publish(key, &value, ttl, &guard).await;

                Ok(value)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_failed_second_read_caches_nothing_even_if_the_store_recovers() {
        let server = sisa_lock_testing::Redis::start().await;
        let cache = LockedCache::new("app", server.connection().await).unwrap();
        let locks = RedisLocks::new("locks", server.connection().await).unwrap();
        let guard = locks.acquire("job", &locks.options()).await.unwrap();
        // The entry doesn't decode as an integer. The load removes it, so a value cached by mistake
        // would be seen.
        cache
            .store()
            .set("key", String::from("different type"), None)
            .await
            .unwrap();
        let local = cache.store().locker().lock("key").await;
        let result = cache
            .load_under_lease("key", Duration::from_secs(60), local, guard, || async {
                assert!(cache.store().locker().try_lock("key").is_some());
                cache.store().remove("key").await.unwrap();
                Ok::<_, ()>(42)
            })
            .await;

        assert_eq!(result, Ok(42));
        assert_eq!(cache.store().get::<i32>("key").await.unwrap(), None);
    }
}
