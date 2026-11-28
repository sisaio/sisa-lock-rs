//! The Redis provider on a real server, which each test starts in Docker through
//! sisa-lock-testing.

#![expect(clippy::unwrap_used, reason = "tests unwrap: a failure should panic")]

mod contract;
mod locks;
