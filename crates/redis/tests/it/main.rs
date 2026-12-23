//! The Redis provider on real servers, which each test starts in Docker through
//! sisa-lock-testing: one server, a cluster, Sentinel and TLS. The native-tls tests have a binary
//! of their own.

#![expect(clippy::unwrap_used, reason = "tests unwrap: a failure should panic")]

mod cluster;
mod contract;
mod locks;
mod processes;
mod sentinel;
mod tls;
