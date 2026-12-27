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

const IO: Duration = Duration::from_millis(250);

// A previous holder may resume between checking its lease and sending this write.
// Check absence on the cache server in the same operation that writes the hash.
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

/// Shared Redis cache with local and cross-process load coalescing.
/// Use the same cache and lock namespaces on every instance.
#[derive(Clone)]
pub struct LockedCache<C: RedisConnection> {
    store: RedisCacheStore<C>,
    connection: C,
    fill: Script,
}

impl<C: RedisConnection> fmt::Debug for LockedCache<C> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LockedCache")
            .field("name", self.store.name())
            .finish_non_exhaustive()
    }
}

impl<C: RedisConnection> LockedCache<C> {
    /// Build the store and its conditional writer from the same cache connection.
    pub fn new(name: &str, connection: C) -> Result<Self, CacheError> {
        Ok(Self {
            store: RedisCacheStore::new(name, connection.clone())?,
            connection,
            fill: Script::new(FILL),
        })
    }

    /// The underlying sisa-caching store for normal reads and invalidation.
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
            tracing::warn!(cache = %self.store.name(), "cache serialization failed");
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
        if !guard.is_lost() {
            match timeout(IO, command.invoke_async::<bool>(&mut connection)).await {
                Ok(Ok(_)) => {}
                Ok(Err(error)) => {
                    tracing::warn!(cache = %self.store.name(), kind = ?error.kind(), "cache publication failed")
                }
                Err(_) => tracing::warn!(cache = %self.store.name(), "cache publication timed out"),
            }
        }
    }

    /// Recheck under a renewable Redis lease and publish only into an absent cache key.
    /// Failed reads or lock calls return the loader result without publishing it.
    /// A concurrent fill wins in the cache. Each caller still gets its own successful load.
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

#[tokio::test]
async fn failed_recheck_bypasses_publication_even_if_the_store_recovers() {
    let server = sisa_lock_testing::Redis::start().await;
    let cache = LockedCache::new("app", server.connection().await).unwrap();
    let locks = RedisLocks::new("locks", server.connection().await).unwrap();
    let guard = locks.acquire("job", &locks.options()).await.unwrap();
    // This entry cannot decode as an integer. Remove it during the fallback
    // load so an accidental publish would succeed and become visible.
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
