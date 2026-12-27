//! Shared cold keys and outages.
#![cfg(feature = "cache")]
use sisa_lock::{LockedCache, RedisLocks};
use sisa_lock_testing::Redis;
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

const TTL: Duration = Duration::from_secs(60);

#[tokio::test]
async fn three_stores_load_once() {
    let server = Redis::start().await;
    let loads = Arc::new(AtomicUsize::new(0));
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..3 {
        let conn = server.connection().await;
        let store = Arc::new(LockedCache::new("app", conn.clone()).unwrap());
        let locks = Arc::new(RedisLocks::new("app", conn).unwrap());
        for _ in 0..20 {
            let (store, locks, loads) = (store.clone(), locks.clone(), loads.clone());
            tasks.spawn(async move {
                store
                    .get_or_compute_locked("cold", TTL, &locks, || async {
                        loads.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(150)).await;
                        Ok::<_, ()>(42)
                    })
                    .await
                    .unwrap()
            });
        }
    }
    while let Some(result) = tasks.join_next().await {
        assert_eq!(result.unwrap(), 42);
    }
    assert_eq!(loads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn failure_releases_and_outage_bypasses() {
    let server = Redis::start().await;
    let conn = server.connection().await;
    let store = LockedCache::new("app", conn.clone()).unwrap();
    let locks = RedisLocks::new("app", conn).unwrap();
    assert!(
        store
            .get_or_compute_locked("cold", TTL, &locks, || async { Err::<i32, _>(()) })
            .await
            .is_err()
    );
    for key in ["cold", "other"] {
        let value = tokio::time::timeout(
            Duration::from_secs(1),
            store.get_or_compute_locked(key, TTL, &locks, || async { Ok::<_, ()>(42) }),
        )
        .await
        .unwrap();
        assert_eq!(value, Ok(42));
        if key == "cold" {
            server.pause().await;
        }
    }
    server.unpause().await;
}

#[tokio::test]
async fn fallback_cannot_replace_a_newer_fill() {
    use sisa_caching_core::CacheStore;

    let cache = Redis::start().await;
    let server = Redis::start().await;
    let store = LockedCache::new("app", cache.connection().await).unwrap();
    let locks = RedisLocks::new("app", server.connection().await).unwrap();
    server.pause().await;
    let result = store
        .get_or_compute_locked("key", TTL, &locks, || async {
            server.unpause().await;
            store.store().set("key", 2, None).await.unwrap();
            Ok::<_, ()>(1)
        })
        .await;
    assert_eq!(result, Ok(1));
    assert_eq!(store.store().get::<i32>("key").await.unwrap(), Some(2));
}

#[tokio::test]
async fn delayed_publication_preserves_an_intervening_fill() {
    use sisa_caching_core::CacheStore;

    let server = Redis::start().await;
    let cache = LockedCache::new("app", server.connection().await).unwrap();
    let locks = RedisLocks::new("locks", server.connection().await).unwrap();
    let loaded = cache
        .get_or_compute_locked("key", TTL, &locks, || async {
            cache.store().set("key", 2, None).await.unwrap();
            Ok::<_, ()>(1)
        })
        .await;
    assert_eq!(loaded, Ok(1));
    assert_eq!(cache.store().get::<i32>("key").await.unwrap(), Some(2));
}
