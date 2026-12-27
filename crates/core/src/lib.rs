//! The shared parts of Sisa Lock: lock names, options, settings, guards, and the
//! [`LockProvider`] contract every backend implements.
//!
//! Applications depend on `sisa-lock`, which re-exports this crate's types, or on this crate and
//! the one backend crate they use. Code that takes locks is written against [`LockProvider`], so
//! the backend is a setting:
//!
//! ```no_run
//! use std::time::Duration;
//! use sisa_lock_core::{LockOptions, LockProvider};
//!
//! async fn run_report(locks: &dyn LockProvider) -> Result<(), sisa_lock_core::LockError> {
//!     let options = LockOptions::lease(Duration::from_secs(30));
//!     let Some(guard) = locks.try_acquire("tenant-7:nightly-report", &options).await? else {
//!         return Ok(()); // another instance runs it
//!     };
//!
//!     // ... the work, passing guard.fence() to the writes it protects ...
//!     guard.release().await
//! }
//! ```
//!
//! Every acquire returns a [`LockGuard`] with a fencing token, higher for each new holder of a
//! lock. While the guard lives, a task renews its lease every third of the TTL; when a renewal
//! is refused, or the backend doesn't answer before a tenth of the TTL is left,
//! [`LockGuard::lost`] completes and the holder must stop. Dropping the guard releases the lock in
//! the background; [`LockGuard::release`] does it and waits.
//!
//! A lock with a TTL alone is safe for efficiency only, such as not doing the same work twice: a
//! holder can be paused past its lease while another takes over. When correctness depends on the
//! lock, the protected resource must check the fence.
//!
//! Lease timers run on Tokio's clock, so tests can pause and move time.

mod error;
mod guard;
mod leader;
pub use leader::run_as_leader;
pub use tokio_util::sync::CancellationToken;
pub mod metrics;
mod name;
mod provider;
mod settings;

// What a backend implements: public for the backend crates, not part of the API.
#[doc(hidden)]
pub mod backend;

// Seals `LockProvider`, so it can gain methods without a breaking release: public for the backend
// crates, not part of the API.
#[doc(hidden)]
pub mod sealed {
    /// Implemented by each provider this workspace ships.
    pub trait Sealed {}
}

pub use error::LockError;
pub use guard::LockGuard;
pub use name::{LockName, MAX_NAME_LEN};
pub use provider::{LockFuture, LockProvider, Locks};
pub use settings::{AcquireSettings, LockOptions, LockSettings, MAX_DURATION, ProviderKind};
pub use tokio_util::sync::WaitForCancellationFuture;

#[cfg(test)]
mod testing;
