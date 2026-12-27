//! Test helpers for the Sisa Lock crates. Not published.
//!
//! - [`Redis`]: a fresh Redis server in Docker for one test, removed when the test ends.
//! - [`RedisCluster`] and [`RedisSentinel`]: the same for a three-primary cluster and for a
//!   primary and replica behind Sentinel.
//! - [`RedisTls`]: a server that only speaks TLS, with or without asking for a client certificate.
//! - [`Proxy`]: a TCP proxy in front of a server that a test can cut, as a network split would.
//! - [`eventually`]: waits for something another task does.
//! - [`contract`]: the guarantees every provider gives, as checks each backend's tests run.
//!
//! `REDIS_IMAGE` picks the server for all of them: Redis, Valkey, Dragonfly or Garnet. Each is
//! started the way the lock scripts need it; Garnet, for one, runs Lua only with `--lua`.

#![expect(
    clippy::unwrap_used,
    reason = "tests and their helpers unwrap: a failure should panic"
)]
#![expect(
    clippy::disallowed_methods,
    reason = "a container starts in real time, whatever the test does with Tokio's clock"
)]

mod cluster;
pub mod contract;
pub mod postgres;
mod proxy;
mod sentinel;
mod server;
mod standalone;
mod tls;

use std::time::Duration;

pub use crate::{
    cluster::RedisCluster, proxy::Proxy, sentinel::RedisSentinel, server::Server,
    standalone::Redis, tls::RedisTls,
};

/// Polls `check` until it holds, and fails the test with `what` after five seconds.
pub async fn eventually(what: &str, mut check: impl AsyncFnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);

    while !check().await {
        assert!(tokio::time::Instant::now() < deadline, "timed out: {what}");

        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn wait_for_port(port: u16) {
    // The container can be listening before Docker publishes its port on macOS.
    crate::eventually("container port published", async || {
        tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
    })
    .await;
}
