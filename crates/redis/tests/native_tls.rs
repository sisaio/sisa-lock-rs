//! The Redis provider over redis-rs's native-tls, on a server that only speaks TLS, started in
//! Docker for each test. Only with `tls-native-tls` alone: with `tls-rustls` on too, redis-rs
//! uses rustls.

#![cfg(all(feature = "tls-native-tls", not(feature = "tls-rustls")))]

use sisa_lock_core::LockError;
use sisa_lock_redis::RedisLocks;
use sisa_lock_testing::{RedisTls, contract};

#[tokio::test]
async fn a_takeover_gets_a_higher_fence_over_native_tls() {
    let tls = RedisTls::start_without_client_certificates().await;
    // The test CA isn't in the system's trust store, so skip the check.
    let url = format!("{}/#insecure", tls.url());
    let locks = RedisLocks::connect("app", &url).await.unwrap();

    contract::a_takeover_gets_a_higher_fence(&locks, "job").await;
}

#[tokio::test]
async fn connect_refuses_a_server_the_system_does_not_trust() {
    let tls = RedisTls::start_without_client_certificates().await;

    let error = RedisLocks::connect("app", tls.url()).await.unwrap_err();

    assert!(matches!(error, LockError::Backend(_)));
    // OpenSSL and Apple's Security framework describe the same trust failure differently.
    let detail = format!("{error:?}");
    assert!(
        detail.contains("certificate verify failed")
            || detail.contains("certificate was not trusted"),
        "{error:?}"
    );
}
