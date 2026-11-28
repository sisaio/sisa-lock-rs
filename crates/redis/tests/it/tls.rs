//! The guarantees of every provider on a server that only speaks TLS, through rustls with a
//! private CA and a client certificate. Only with `tls-rustls`.

#![cfg(feature = "tls-rustls")]

use redis::aio::ConnectionManager;
use sisa_caching_redis::connection_config;
use sisa_lock_core::{LockError, backend::Owner};
use sisa_lock_redis::RedisLocks;
use sisa_lock_testing::{RedisTls, contract};

async fn locks(tls: &RedisTls) -> RedisLocks {
    let connection = ConnectionManager::new_with_config(tls.client(), connection_config())
        .await
        .unwrap();

    RedisLocks::new(&format!("test-{}", Owner::new().as_str()), connection).unwrap()
}

#[tokio::test]
async fn a_takeover_gets_a_higher_fence() {
    let tls = RedisTls::start().await;

    contract::a_takeover_gets_a_higher_fence(&locks(&tls).await, "job").await;
}

#[tokio::test]
async fn a_dropped_guard_frees_the_lock() {
    let tls = RedisTls::start().await;

    contract::a_dropped_guard_frees_the_lock(&locks(&tls).await, "job").await;
}

#[tokio::test]
async fn connect_refuses_a_server_the_system_roots_do_not_trust() {
    let tls = RedisTls::start().await;

    let error = RedisLocks::connect("app", tls.url()).await.unwrap_err();

    assert!(matches!(error, LockError::Backend(_)));
    assert!(format!("{error:?}").contains("UnknownIssuer"), "{error:?}");
}
