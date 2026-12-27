use crate::{LockOptions, LockProvider, RedisLocks, sisa_caching_redis::RedisConnection};
use siphasher::sip::SipHasher24;
use sisa_caching_core::{CacheOptions, CacheStore, CacheValue};
use std::{hash::Hasher, time::Duration};
use tokio::time::{sleep, timeout};

const IO: Duration = Duration::from_millis(250);

/// Cross-process load coalescing for stores sharing a cache and a lock namespace.
pub trait LockedCache: CacheStore {
    /// Read, coalesce misses locally, then recheck under a renewable Redis lease.
    /// Cache and lock outages fail open. Only loader errors reach the caller.
    fn get_or_compute_locked<V, C, F, Fut, E>(
        &self,
        key: &str,
        ttl: Duration,
        locks: &RedisLocks<C>,
        load: F,
    ) -> impl Future<Output = Result<V, E>> + Send
    where
        V: CacheValue,
        C: RedisConnection,
        F: FnOnce() -> Fut + Send,
        Fut: Future<Output = Result<V, E>> + Send,
        E: Send,
    {
        async move {
            let read = async || {
                timeout(IO, self.get::<V>(key))
                    .await
                    .ok()
                    .and_then(Result::ok)
            };
            match read().await {
                Some(Some(value)) => return Ok(value),
                None => return load().await,
                Some(None) => {}
            }
            let _local = self.locker().lock(key).await;
            let mut hash = SipHasher24::new();
            hash.write(self.name().format_key(key).as_bytes());
            let name = format!("cache:{:016x}", hash.finish());
            let lease = LockOptions::lease(Duration::from_secs(3));
            let guard = loop {
                match read().await {
                    Some(Some(value)) => return Ok(value),
                    None => return load().await,
                    Some(None) => {}
                }
                match timeout(IO, locks.try_acquire(&name, &lease)).await {
                    Ok(Ok(Some(guard))) => break Some(guard),
                    Ok(Ok(None)) => sleep(Duration::from_millis(50)).await,
                    _ => break None,
                }
            };
            if let Some(Some(value)) = read().await {
                return Ok(value);
            }
            let result = load().await;
            if let Ok(value) = &result
                && guard.as_ref().is_none_or(|held| !held.is_lost())
            {
                let _ = timeout(
                    IO,
                    self.set(key, value.clone(), CacheOptions::with_ttl(ttl)),
                )
                .await;
            }
            // Drop signals the background release even on a cancelled or failed load.
            result
        }
    }
}

impl<S: CacheStore> LockedCache for S {}
