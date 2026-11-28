//! The guarantees of every provider behind Sentinel, and what a holder sees through a failover.
//! Each test starts a primary, a replica and a Sentinel in Docker.

use std::{sync::Arc, time::Duration};

use sisa_caching_redis::SentinelConnection;
use sisa_lock_core::{LockOptions, LockProvider, backend::Owner};
use sisa_lock_redis::RedisLocks;
use sisa_lock_testing::{RedisSentinel, contract};
use tokio::time::{Instant, sleep};

async fn locks(sentinel: &RedisSentinel, namespace: &str) -> RedisLocks<SentinelConnection> {
    let connection = SentinelConnection::connect(sentinel.sentinel_client())
        .await
        .unwrap();

    RedisLocks::new(namespace, connection).unwrap()
}

fn namespace() -> String {
    format!("test-{}", Owner::new().as_str())
}

#[tokio::test]
async fn holders_on_three_connections_take_turns() {
    let Some(sentinel) = RedisSentinel::start().await else {
        return;
    };
    let namespace = namespace();
    let mut providers = Vec::new();
    for _ in 0..3 {
        providers.push(Arc::new(locks(&sentinel, &namespace).await));
    }

    contract::holders_take_turns(providers, "job").await;
}

#[tokio::test]
async fn a_takeover_gets_a_higher_fence() {
    let Some(sentinel) = RedisSentinel::start().await else {
        return;
    };

    contract::a_takeover_gets_a_higher_fence(&locks(&sentinel, &namespace()).await, "job").await;
}

#[tokio::test]
async fn a_dropped_guard_frees_the_lock() {
    let Some(sentinel) = RedisSentinel::start().await else {
        return;
    };

    contract::a_dropped_guard_frees_the_lock(&locks(&sentinel, &namespace()).await, "job").await;
}

#[tokio::test]
async fn a_frozen_primary_reports_the_lock_lost() {
    let Some(sentinel) = RedisSentinel::start().await else {
        return;
    };
    let locks = locks(&sentinel, &namespace()).await;

    contract::a_frozen_backend_reports_the_lock_lost(
        &locks,
        "job",
        async || sentinel.pause_primary().await,
        async || sentinel.unpause_primary().await,
    )
    .await;
}

/// Through a failover, the holder either keeps its lock, and a rival is refused, or is told it
/// lost it before the rival's lease could overlap its own: never two holders while the first
/// still thinks it holds the lock.
#[tokio::test]
async fn a_failover_keeps_the_lock_or_reports_it_lost() {
    let Some(sentinel) = RedisSentinel::start().await else {
        return;
    };
    let namespace = namespace();
    let holder = locks(&sentinel, &namespace).await;
    let rival = locks(&sentinel, &namespace).await;
    let ttl = Duration::from_secs(3);
    let options = LockOptions::lease(ttl);
    let guard = holder.try_acquire("job", &options).await.unwrap().unwrap();

    sentinel.failover().await;
    sentinel.demote_old_primary().await;

    // Two TTLs, so a lease the new primary never saw has run out, and the holder has renewed on
    // the new primary several times.
    let deadline = Instant::now() + ttl * 2;
    while Instant::now() < deadline {
        // A call that meets the failover fails; the next one reaches the new primary.
        if let Ok(Some(second)) = rival.try_acquire("job", &options).await {
            contract::lost_within(&guard, ttl).await;
            second.release().await.unwrap();
            return;
        }
        sleep(Duration::from_millis(200)).await;
    }

    if guard.is_lost() {
        return;
    }
    let refused = rival.try_acquire("job", &options).await.unwrap();
    assert!(
        refused.is_none(),
        "the rival got a lock the holder still has"
    );
    guard.release().await.unwrap();
}
