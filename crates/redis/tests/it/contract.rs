//! The guarantees of every provider, on one server.

use std::sync::Arc;

use sisa_lock_redis::RedisLocks;
use sisa_lock_testing::{Redis, contract};

use crate::locks::locks;

#[tokio::test]
async fn holders_on_three_connections_take_turns() {
    let redis = Redis::start().await;
    let first = locks(&redis).await;
    let namespace = first.namespace().to_owned();
    let mut providers = vec![Arc::new(first)];

    for _ in 0..2 {
        let provider = RedisLocks::connect(&namespace, redis.url()).await.unwrap();
        providers.push(Arc::new(provider));
    }

    contract::holders_take_turns(providers, "job").await;
}

#[tokio::test]
async fn a_takeover_gets_a_higher_fence() {
    let redis = Redis::start().await;

    contract::a_takeover_gets_a_higher_fence(&locks(&redis).await, "job").await;
}

#[tokio::test]
async fn a_dropped_guard_frees_the_lock() {
    let redis = Redis::start().await;

    contract::a_dropped_guard_frees_the_lock(&locks(&redis).await, "job").await;
}

#[tokio::test]
async fn a_frozen_server_reports_the_lock_lost() {
    let redis = Redis::start().await;
    let locks = locks(&redis).await;

    contract::a_frozen_backend_reports_the_lock_lost(
        &locks,
        "job",
        async || redis.pause().await,
        async || redis.unpause().await,
    )
    .await;
}
