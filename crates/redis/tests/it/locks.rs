//! Acquire, renew and release on one server, and the keys they leave.

use std::time::Duration;

use redis::AsyncCommands;
use sisa_lock_core::{
    LockError, LockName, LockOptions, LockProvider,
    backend::{LockBackend, Owner},
};
use sisa_lock_redis::RedisLocks;
use sisa_lock_testing::Redis;

/// Locks in a namespace no other test uses, so tests can share a server under `REDIS_URL`.
async fn locks(redis: &Redis) -> RedisLocks {
    let namespace = format!("test-{}", Owner::new().as_str());

    RedisLocks::connect(&namespace, redis.url()).await.unwrap()
}

/// Waits for `guard` to report its lock lost, and fails the test after five seconds.
async fn lost(guard: &sisa_lock_core::LockGuard) {
    tokio::time::timeout(Duration::from_secs(5), guard.lost())
        .await
        .expect("the lock was never reported lost");
}

fn lease(ttl_ms: u64) -> LockOptions {
    LockOptions::lease(Duration::from_millis(ttl_ms))
}

#[tokio::test]
async fn a_held_lock_is_not_given_to_another_holder() {
    let redis = Redis::start().await;
    let locks = locks(&redis).await;

    let guard = locks
        .try_acquire("job", &lease(30_000))
        .await
        .unwrap()
        .unwrap();

    assert!(
        locks
            .try_acquire("job", &lease(30_000))
            .await
            .unwrap()
            .is_none()
    );
    guard.release().await.unwrap();
    assert!(
        locks
            .try_acquire("job", &lease(30_000))
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn the_fence_increases_across_releases_and_takeovers() {
    let redis = Redis::start().await;
    let locks = locks(&redis).await;

    let first = locks
        .try_acquire("job", &lease(30_000))
        .await
        .unwrap()
        .unwrap();
    let first_fence = first.fence();
    first.release().await.unwrap();

    // A lease that isn't renewed runs out on the server, and the next holder takes over.
    let expiring = lease(200).without_renewal();
    let second = locks.try_acquire("job", &expiring).await.unwrap().unwrap();
    lost(&second).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let third = locks
        .try_acquire("job", &lease(30_000))
        .await
        .unwrap()
        .unwrap();

    assert!(
        first_fence < second.fence(),
        "{first_fence} < {}",
        second.fence()
    );
    assert!(
        second.fence() < third.fence(),
        "{} < {}",
        second.fence(),
        third.fence()
    );
    assert!(matches!(
        second.release().await,
        Err(LockError::Lost { .. })
    ));
    third.release().await.unwrap();
}

#[tokio::test]
async fn a_renewed_lease_outlives_its_ttl() {
    let redis = Redis::start().await;
    let locks = locks(&redis).await;

    let guard = locks
        .try_acquire("job", &lease(300))
        .await
        .unwrap()
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1_000)).await;

    assert!(!guard.is_lost());
    assert!(
        locks
            .try_acquire("job", &lease(300))
            .await
            .unwrap()
            .is_none()
    );
    guard.release().await.unwrap();
}

#[tokio::test]
async fn renew_and_release_by_another_owner_change_nothing() {
    let redis = Redis::start().await;
    let locks = locks(&redis).await;
    let backend = locks.backend();
    let name = LockName::new(locks.namespace(), "job").unwrap();
    let holder = Owner::new();
    let stranger = Owner::new();
    let ttl = Duration::from_secs(30);

    assert!(
        backend
            .acquire(&name, &holder, ttl)
            .await
            .unwrap()
            .is_some()
    );

    assert!(!backend.renew(&name, &stranger, ttl).await.unwrap());
    assert!(!backend.release(&name, &stranger).await.unwrap());
    assert!(backend.renew(&name, &holder, ttl).await.unwrap());
    assert!(backend.release(&name, &holder).await.unwrap());
}

#[tokio::test]
async fn a_lock_whose_key_is_deleted_is_reported_lost() {
    let redis = Redis::start().await;
    let locks = locks(&redis).await;
    let guard = locks
        .try_acquire("job", &lease(300))
        .await
        .unwrap()
        .unwrap();
    let mut connection = redis.connection().await;

    let _: () = connection
        .del(format!("sisa-lock:{{{}}}", guard.name()))
        .await
        .unwrap();

    let started = tokio::time::Instant::now();
    lost(&guard).await;

    assert!(
        started.elapsed() <= Duration::from_millis(150),
        "lost within one renewal period"
    );
}

#[tokio::test]
async fn a_dropped_guard_frees_the_lock() {
    let redis = Redis::start().await;
    let locks = locks(&redis).await;

    drop(
        locks
            .try_acquire("job", &lease(30_000))
            .await
            .unwrap()
            .unwrap(),
    );

    sisa_lock_testing::eventually("the dropped lock is free", async || {
        let guard = locks.try_acquire("job", &lease(30_000)).await.unwrap();
        guard.is_some()
    })
    .await;
}

#[tokio::test]
async fn a_lock_is_stored_as_the_documented_keys() {
    let redis = Redis::start().await;
    let locks = locks(&redis).await;
    let guard = locks
        .try_acquire("job", &lease(30_000))
        .await
        .unwrap()
        .unwrap();
    let mut connection = redis.connection().await;
    let name = guard.name().to_string();

    let owner: String = connection
        .get(format!("sisa-lock:{{{name}}}"))
        .await
        .unwrap();
    let ttl_ms: i64 = connection
        .pttl(format!("sisa-lock:{{{name}}}"))
        .await
        .unwrap();
    let fence: u64 = connection
        .get(format!("sisa-lock:{{{name}}}:fence"))
        .await
        .unwrap();
    let fence_ttl: i64 = connection
        .pttl(format!("sisa-lock:{{{name}}}:fence"))
        .await
        .unwrap();

    assert_eq!(owner.len(), 32);
    assert!(ttl_ms > 25_000 && ttl_ms <= 30_000, "{ttl_ms}");
    assert_eq!(fence, guard.fence());
    assert_eq!(fence_ttl, -1, "the fence key never expires");
    guard.release().await.unwrap();
}

#[tokio::test]
async fn acquire_waits_for_the_holder_to_let_go() {
    let redis = Redis::start().await;
    let locks = locks(&redis).await;
    let guard = locks
        .try_acquire("job", &lease(30_000))
        .await
        .unwrap()
        .unwrap();
    let releaser = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        guard.release().await.unwrap();
    });

    let options = lease(30_000).with_wait(Duration::from_secs(5));
    let next = locks.acquire("job", &options).await.unwrap();

    releaser.await.unwrap();
    assert!(next.fence() > 1);
    next.release().await.unwrap();
}

#[tokio::test]
async fn a_frozen_server_reports_the_lock_lost_before_the_lease_ends() {
    let redis = Redis::start().await;
    let locks = locks(&redis).await;
    let started = tokio::time::Instant::now();
    let guard = locks
        .try_acquire("job", &lease(1_500))
        .await
        .unwrap()
        .unwrap();

    redis.pause().await;
    lost(&guard).await;
    let lost_after = started.elapsed();
    redis.unpause().await;

    assert!(lost_after < Duration::from_millis(1_500), "{lost_after:?}");
}
