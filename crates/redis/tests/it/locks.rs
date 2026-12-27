//! Acquire, renew and release on one server, and the keys they leave.

use std::time::Duration;

use redis::AsyncCommands;
use sisa_lock_core::{
    LockError, LockName, LockOptions, LockProvider,
    backend::{LockBackend, Owner},
};
use sisa_lock_redis::RedisLocks;
use sisa_lock_testing::Redis;

/// The documented lock key: the full name with its last level as the hash tag.
fn lock_key(name: &str) -> String {
    let (parent, last) = name.rsplit_once(':').unwrap();
    format!("{parent}:{{{last}}}")
}

/// The documented fence key: the lock key and `:fence`.
fn fence_key(name: &str) -> String {
    format!("{}:fence", lock_key(name))
}

/// Locks in a namespace no other test uses, so tests can share a server under `REDIS_URL`.
pub(crate) async fn locks(redis: &Redis) -> RedisLocks {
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
async fn the_same_owner_takes_its_lock_again() {
    let redis = Redis::start().await;
    let locks = locks(&redis).await;
    let backend = locks.backend();
    let name = LockName::new(locks.namespace(), "job").unwrap();
    let holder = Owner::new();
    let ttl = Duration::from_secs(30);

    // As when a cluster connection loses the reply and sends the script again.
    let first = backend.acquire(&name, &holder, ttl).await.unwrap();
    let again = backend.acquire(&name, &holder, ttl).await.unwrap();

    assert!(first.is_some());
    assert!(again > first, "{again:?} > {first:?}");
    let stranger = backend.acquire(&name, &Owner::new(), ttl).await.unwrap();
    assert_eq!(stranger, None);
}

#[tokio::test]
async fn a_fence_that_cant_increase_leaves_no_lock_behind() {
    let redis = Redis::start().await;
    let locks = locks(&redis).await;
    let name = format!("{}:job", locks.namespace());
    let mut connection = redis.connection().await;
    let _: () = connection
        .set(fence_key(&name), "not a number")
        .await
        .unwrap();

    let error = locks.try_acquire("job", &lease(30_000)).await.unwrap_err();

    assert!(matches!(error, LockError::Backend(_)), "{error}");
    let held: bool = connection.exists(lock_key(&name)).await.unwrap();
    assert!(!held);
}

#[tokio::test]
async fn an_acquire_that_timed_out_leaves_no_lock_behind() {
    let redis = Redis::start().await;
    let locks = locks(&redis).await;

    // The frozen server gets the script, and runs it once it is back.
    redis.pause().await;
    locks.try_acquire("job", &lease(30_000)).await.unwrap_err();
    redis.unpause().await;

    let options = lease(30_000).with_wait(Duration::from_secs(10));
    let guard = locks.acquire("job", &options).await.unwrap();
    guard.release().await.unwrap();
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

    let _: () = connection.del(lock_key(guard.name())).await.unwrap();

    let started = tokio::time::Instant::now();
    lost(&guard).await;

    assert!(
        started.elapsed() <= Duration::from_millis(150),
        "lost within one renewal period"
    );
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

    let owner: String = connection.get(lock_key(&name)).await.unwrap();
    let ttl_ms: i64 = connection.pttl(lock_key(&name)).await.unwrap();
    let fence: u64 = connection.get(fence_key(&name)).await.unwrap();
    let fence_ttl: i64 = connection.pttl(fence_key(&name)).await.unwrap();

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
async fn fences_remain_exact_above_lua_integer_precision() {
    let redis = Redis::start().await;
    let locks = locks(&redis).await;
    let mut conn = locks.backend().connection();
    let key = fence_key(&format!("{}:job", locks.namespace()));
    let start = 1_u64 << 53;
    let (): () = conn.set(key, start).await.unwrap();
    let guard = locks.acquire("job", &locks.options()).await.unwrap();
    assert_eq!(guard.fence(), start + 1);
    guard.release().await.unwrap();
}

#[tokio::test]
async fn denied_large_fence_read_removes_the_lease_in_the_script() {
    // Restrict only the disposable Redis container created for this test.
    if std::env::var_os("REDIS_URL").is_some()
        || std::env::var("REDIS_IMAGE").is_ok_and(|image| !image.starts_with("redis:"))
    {
        return;
    }
    let server = Redis::start().await;
    let locks = locks(&server).await;
    let name = LockName::new(locks.namespace(), "job").unwrap();
    let mut conn = locks.backend().connection();
    let (): () = conn.set(fence_key(&name), 1_u64 << 53).await.unwrap();
    redis::cmd("ACL")
        .arg("SETUSER")
        .arg("default")
        .arg("-get")
        .query_async::<()>(&mut conn)
        .await
        .unwrap();

    // Call the backend directly so background cleanup cannot hide a leaked lease.
    let result = locks
        .backend()
        .acquire(&name, &Owner::new(), Duration::from_secs(30))
        .await;
    assert!(matches!(result, Err(LockError::Backend(_))));
    assert!(!conn.exists::<_, bool>(lock_key(&name)).await.unwrap());
}
