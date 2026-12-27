//! Readiness and leader handover with real backends.
#![cfg(all(feature = "health", feature = "postgres", feature = "redis"))]
#![expect(clippy::unwrap_used, reason = "tests unwrap: a failure should panic")]
use sisa_lock::{
    LockOptions, LockProvider, LockReadiness, PgLeaseLocks, RedisLocks,
    health::{HealthRegistry, Probe, READY},
    postgres::{MIGRATOR, sqlx::PgPool},
    run_as_leader,
};
use sisa_lock_testing::{Redis, postgres::Postgres};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::time::timeout;

async fn readiness(
    provider: Arc<dyn LockProvider>,
    pause: impl AsyncFnOnce(),
    resume: impl AsyncFnOnce(),
) {
    let registry = HealthRegistry::builder()
        .check("locks", LockReadiness(provider))
        .tags([READY])
        .timeout(Duration::from_millis(200))
        .build()
        .unwrap();
    registry.run().await;
    assert!(registry.probe(Probe::Ready).passed());
    pause().await;
    let result = timeout(Duration::from_millis(500), registry.run()).await;
    resume().await;
    result.unwrap();
    assert!(!registry.probe(Probe::Ready).passed());
    assert!(registry.probe(Probe::Live).passed());
    registry.run().await;
    assert!(registry.probe(Probe::Ready).passed());
}

#[tokio::test]
async fn redis_readiness() {
    let server = Redis::start().await;
    let locks = RedisLocks::new("app", server.connection().await).unwrap();
    readiness(
        Arc::new(locks),
        async || server.pause().await,
        async || server.unpause().await,
    )
    .await;
}

struct Active(Arc<AtomicUsize>);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn election(providers: Vec<Arc<dyn LockProvider>>) {
    let ttl = Duration::from_secs(2);
    let (sender, mut events) = tokio::sync::mpsc::unbounded_channel();
    let active = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for (index, provider) in providers.into_iter().enumerate() {
        let (sender, active) = (sender.clone(), active.clone());
        handles.push(tokio::spawn(async move {
            run_as_leader(
                &*provider,
                "leader",
                &LockOptions::lease(ttl),
                |fence, stop| {
                    let (sender, active) = (sender.clone(), active.clone());
                    async move {
                        let count = active.fetch_add(1, Ordering::SeqCst);
                        let _active = Active(active);
                        sender.send((index, fence, count)).unwrap();
                        stop.cancelled().await;
                    }
                },
            )
            .await
            .unwrap();
        }));
    }
    let (first, fence, initial) = timeout(ttl, events.recv()).await.unwrap().unwrap();
    assert_eq!(initial, 0);
    assert!(
        timeout(Duration::from_millis(350), events.recv())
            .await
            .is_err()
    );
    handles[first].abort();
    let (second, next, count) = timeout(ttl, events.recv()).await.unwrap().unwrap();
    for handle in handles {
        handle.abort();
    }
    assert_ne!(first, second);
    assert_eq!(count, 0);
    assert!(next > fence);
}

#[tokio::test]
async fn postgres_helpers() {
    let server = Postgres::start().await;
    let mut providers: Vec<Arc<dyn LockProvider>> = Vec::new();
    for _ in 0..3 {
        let pool = PgPool::connect(&server.url().await).await.unwrap();
        if providers.is_empty() {
            MIGRATOR.run(&pool).await.unwrap();
        }
        providers.push(Arc::new(PgLeaseLocks::new("app", pool).unwrap()));
    }
    readiness(
        providers[0].clone(),
        async || server.pause().await,
        async || server.unpause().await,
    )
    .await;
    election(providers).await;
}

#[tokio::test]
async fn redis_election() {
    let server = Redis::start().await;
    let mut providers: Vec<Arc<dyn LockProvider>> = Vec::new();
    for _ in 0..3 {
        providers.push(Arc::new(
            RedisLocks::new("app", server.connection().await).unwrap(),
        ));
    }
    election(providers).await;
}
