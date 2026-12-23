//! Mutual exclusion across processes: this test binary runs itself three times.

use std::{process::Command, time::Duration};

use redis::AsyncCommands;
use sisa_lock_core::{LockOptions, LockProvider, backend::Owner};
use sisa_lock_redis::RedisLocks;
use sisa_lock_testing::Redis;

const PROCESSES: usize = 3;
const HOLDERS: usize = 7;
const ROUNDS: usize = 3;

/// Tells a child process the server and the namespace to use.
const URL: &str = "SISA_LOCK_TEST_URL";
const NAMESPACE: &str = "SISA_LOCK_TEST_NAMESPACE";

#[tokio::test]
async fn holders_in_three_processes_take_turns() {
    let redis = Redis::start().await;
    let namespace = format!("test-{}", Owner::new().as_str());
    let children: Vec<_> = (0..PROCESSES)
        .map(|_| {
            Command::new(std::env::current_exe().unwrap())
                .args(["processes::hold_in_turns", "--exact", "--ignored"])
                .env(URL, redis.url())
                .env(NAMESPACE, &namespace)
                .spawn()
                .unwrap()
        })
        .collect();

    for mut child in children {
        let status = tokio::task::spawn_blocking(move || child.wait())
            .await
            .unwrap()
            .unwrap();
        assert!(status.success(), "a process saw two holders at once");
    }

    // Each holder added its fence while it held the lock, so they stand in the order it was held.
    let fences: Vec<u64> = redis
        .connection()
        .await
        .lrange(format!("{namespace}-fences"), 0, -1)
        .await
        .unwrap();
    assert_eq!(fences.len(), PROCESSES * HOLDERS * ROUNDS);
    assert!(fences.is_sorted_by(|one, next| one < next), "{fences:?}");
}

/// What each process runs: holders that count on the server how many hold the lock.
#[tokio::test]
#[ignore = "run by holders_in_three_processes_take_turns"]
async fn hold_in_turns() {
    let (Ok(url), Ok(namespace)) = (std::env::var(URL), std::env::var(NAMESPACE)) else {
        return;
    };
    let mut tasks = tokio::task::JoinSet::new();

    for _ in 0..HOLDERS {
        let (url, namespace) = (url.clone(), namespace.clone());
        tasks.spawn(async move {
            let locks = RedisLocks::connect(&namespace, &url).await.unwrap();
            let mut connection = locks.backend().connection();
            let holding = format!("{namespace}-holding");
            let options =
                LockOptions::lease(Duration::from_secs(10)).with_wait(Duration::from_secs(60));

            for _ in 0..ROUNDS {
                let guard = locks.acquire("job", &options).await.unwrap();

                let holders: u64 = connection.incr(&holding, 1).await.unwrap();
                assert_eq!(holders, 1, "two holders at once");
                let _: () = connection
                    .rpush(format!("{namespace}-fences"), guard.fence())
                    .await
                    .unwrap();
                let _: () = connection.decr(&holding, 1).await.unwrap();

                guard.release().await.unwrap();
            }
        });
    }

    while let Some(task) = tasks.join_next().await {
        task.unwrap();
    }
}
