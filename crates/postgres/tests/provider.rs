//! Real PostgreSQL and transaction pool contracts.
#![expect(clippy::unwrap_used, reason = "tests unwrap: a failure should panic")]
use sisa_lock_core::{LockName, LockOptions, LockProvider};
use sisa_lock_postgres::*;
use sisa_lock_testing::{contract, postgres::Postgres};
use sqlx::{Connection, PgConnection, PgPool};
use std::{sync::Arc, time::Duration};

async fn setup() -> (Postgres, PgPool) {
    let server = Postgres::start().await;
    let pool = PgPool::connect(&server.url().await).await.unwrap();
    MIGRATOR.run(&pool).await.unwrap();
    (server, pool)
}

async fn suite(server: &Postgres, url: &str) {
    let mut providers = Vec::new();
    for _ in 0..3 {
        let pool = PgPool::connect(url).await.unwrap();
        providers.push(Arc::new(PgLeaseLocks::new("app", pool).unwrap()));
    }
    let locks = providers[0].clone();
    contract::holders_take_turns(providers, "busy").await;
    contract::a_takeover_gets_a_higher_fence(&*locks, "expiry").await;
    contract::a_dropped_guard_frees_the_lock(&*locks, "drop").await;
    contract::a_frozen_backend_reports_the_lock_lost(
        &*locks,
        "freeze",
        async || server.pause().await,
        async || server.unpause().await,
    )
    .await;
}

#[tokio::test]
async fn direct() {
    let (server, _pool) = setup().await;
    suite(&server, &server.url().await).await;
}
#[tokio::test]
async fn pooled() {
    let (server, _pool) = setup().await;
    let (_proxy, url) = server.bouncer().await;
    suite(&server, &url).await;
}

#[tokio::test]
async fn cleanup_preserves_live_rows_and_sequence() {
    let (_server, pool) = setup().await;
    let locks = PgLeaseLocks::new("app", pool.clone()).unwrap();
    let live = locks.acquire("live", &locks.options()).await.unwrap();
    let old = locks
        .acquire(
            "old",
            &LockOptions::lease(Duration::from_millis(200)).without_renewal(),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(250)).await;
    let mut sweep = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(1936289633,1)")
        .execute(&mut *sweep)
        .await
        .unwrap();
    assert_eq!(cleanup_expired(&pool).await.unwrap(), 0);
    sweep.rollback().await.unwrap();
    assert_eq!(cleanup_expired(&pool).await.unwrap(), 1);
    let next = locks.acquire("old", &locks.options()).await.unwrap();
    assert!(next.fence() > old.fence());
    next.release().await.unwrap();
    live.release().await.unwrap();
}

#[tokio::test]
async fn transaction_boundaries() {
    let (_server, pool) = setup().await;
    let name = LockName::new("app", "job").unwrap();
    let mut first = pool.begin().await.unwrap();
    let mut second = pool.begin().await.unwrap();
    xact_lock(&mut first, &name).await.unwrap();
    assert!(!try_xact_lock(&mut second, &name).await.unwrap());
    let mut waiting = Box::pin(xact_lock(&mut second, &name));
    assert!(
        tokio::time::timeout(Duration::from_millis(100), &mut waiting)
            .await
            .is_err()
    );
    first.commit().await.unwrap();
    waiting.await.unwrap();
    second.rollback().await.unwrap();
    assert!(
        try_xact_lock(&mut pool.begin().await.unwrap(), &name)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn transaction_pool_switches_sessions() {
    let (server, _pool) = setup().await;
    let (_proxy, url) = server.bouncer().await;
    let mut client = PgConnection::connect(&url).await.unwrap();
    let name = LockName::new("app", "job").unwrap();
    let safe = AdvisorySettings { pgbouncer: true };
    assert!(
        safe.try_session_lock(&mut client, &name)
            .await
            .unwrap_err()
            .to_string()
            .contains("transaction pooling")
    );
    assert!(
        AdvisorySettings::default()
            .try_session_lock(&mut client, &name)
            .await
            .unwrap()
    );
    // Occupy the just-returned backend so the original client must move.
    let mut other = PgConnection::connect(&url).await.unwrap();
    let mut tx = other.begin().await.unwrap();
    assert!(!session_unlock(&mut client, &name).await.unwrap());
    assert!(session_unlock(&mut tx, &name).await.unwrap());
}
