//! The guarantees of every provider on a three-primary cluster, started in Docker for each test.

use std::sync::Arc;

use redis::cluster_async::ClusterConnection;
use sisa_lock_core::{LockOptions, LockProvider, backend::Owner};
use sisa_lock_redis::RedisLocks;
use sisa_lock_testing::{RedisCluster, contract};

async fn locks(cluster: &RedisCluster, namespace: &str) -> RedisLocks<ClusterConnection> {
    RedisLocks::new(namespace, cluster.connection().await).unwrap()
}

fn namespace() -> String {
    format!("test-{}", Owner::new().as_str())
}

/// How many keys `node` holds.
async fn key_count(node: &redis::Client) -> usize {
    redis::cmd("DBSIZE")
        .query_async(&mut node.get_multiplexed_async_connection().await.unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn holders_on_three_connections_take_turns() {
    let cluster = RedisCluster::start().await;
    let namespace = namespace();
    let mut providers = Vec::new();
    for _ in 0..3 {
        providers.push(Arc::new(locks(&cluster, &namespace).await));
    }

    contract::holders_take_turns(providers, "job").await;
}

#[tokio::test]
async fn a_takeover_gets_a_higher_fence() {
    let cluster = RedisCluster::start().await;

    contract::a_takeover_gets_a_higher_fence(&locks(&cluster, &namespace()).await, "job").await;
}

#[tokio::test]
async fn a_dropped_guard_frees_the_lock() {
    let cluster = RedisCluster::start().await;

    contract::a_dropped_guard_frees_the_lock(&locks(&cluster, &namespace()).await, "job").await;
}

#[tokio::test]
async fn a_lock_whose_slot_moved_is_taken_on_its_new_primary() {
    let cluster = RedisCluster::start().await;
    let locks = locks(&cluster, &namespace()).await;

    // The connection still has the old slot map, so its first script meets a `MOVED`.
    let owner = cluster.move_slot("{job}").await;

    contract::a_takeover_gets_a_higher_fence(&locks, "job").await;
    assert_eq!(
        key_count(&owner).await,
        1,
        "the fence is on the new primary"
    );
}

#[tokio::test]
async fn locks_spread_over_every_primary_with_both_keys_on_one() {
    let cluster = RedisCluster::start().await;
    let locks = locks(&cluster, &namespace()).await;
    let options = LockOptions::lease(std::time::Duration::from_secs(30));
    let mut guards = Vec::new();

    for job in 0..30 {
        let guard = locks
            .try_acquire(&format!("job-{job}"), &options)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(guard.fence(), 1);
        guards.push(guard);
    }

    // Each lock is a lock key and a fence key, in one slot: the script would fail with CROSSSLOT
    // otherwise.
    let mut total = 0;
    for node in cluster.nodes() {
        let count = key_count(&node).await;
        assert!(count > 0, "every primary holds some locks");
        assert_eq!(count % 2, 0, "each lock's two keys share a node");
        total += count;
    }
    assert_eq!(total, 60);

    for guard in guards {
        guard.release().await.unwrap();
    }
}
