//! Distributed locks in the service's own PostgreSQL database, as rows with an expiry, for a
//! service that has no Redis or whose locks must survive a failover with the data they protect.
//!
//! Run [`MIGRATOR`] before the first lock. [`PgLeaseLocks`] holds a lock as a renewed lease, which
//! works through PgBouncer's transaction pooling too, and [`CleanupSettings::run`] deletes the
//! rows of leases that ran out. For work inside one transaction, [`xact_lock`] takes PostgreSQL's
//! own advisory lock, which needs no row and no renewal.

mod advisory;
mod backend;
mod cleanup;

pub use advisory::{AdvisorySettings, advisory_id, session_unlock, try_xact_lock, xact_lock};
use backend::Backend;
pub use cleanup::{CleanupSettings, cleanup_expired};
use sisa_lock_core::{
    LockError, LockFuture, LockGuard, LockOptions, LockProvider, LockSettings, Locks,
    sealed::Sealed,
};
/// The sqlx crate this one is built on, for building pools without depending on it.
pub use sqlx;
use sqlx::PgPool;

/// The migrations of the lock table. A service with a migration history of its own can copy their
/// SQL instead.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();

/// Locks in the service's own PostgreSQL database, named `{namespace}:{name}`.
#[derive(Debug)]
pub struct PgLeaseLocks(Locks<Backend>);

impl PgLeaseLocks {
    /// Locks in `namespace` on `pool`, with the default settings.
    pub fn new(namespace: &str, pool: PgPool) -> Result<Self, LockError> {
        Locks::new(namespace, Backend::new(pool)).map(Self)
    }

    /// The same locks with `settings`, which set the defaults of [`options`](Self::options) and
    /// how often `acquire` retries.
    pub fn with_settings(self, settings: LockSettings) -> Result<Self, LockError> {
        self.0.with_settings(settings).map(Self)
    }

    /// The namespace in front of every lock name.
    pub fn namespace(&self) -> &str {
        self.0.namespace()
    }

    /// The settings.
    pub fn settings(&self) -> &LockSettings {
        self.0.settings()
    }

    /// The options the settings give: their TTL, wait and renewal.
    pub fn options(&self) -> LockOptions {
        self.0.options()
    }
}

// One of the providers this workspace ships.
impl Sealed for PgLeaseLocks {}

// The locks of `Locks`, on the lock table.
impl LockProvider for PgLeaseLocks {
    fn ping(&self) -> LockFuture<'_, ()> {
        self.0.ping()
    }

    fn try_acquire<'call>(
        &'call self,
        name: &'call str,
        options: &'call LockOptions,
    ) -> LockFuture<'call, Option<LockGuard>> {
        self.0.try_acquire(name, options)
    }

    fn acquire<'call>(
        &'call self,
        name: &'call str,
        options: &'call LockOptions,
    ) -> LockFuture<'call, LockGuard> {
        self.0.acquire(name, options)
    }

    fn options(&self) -> LockOptions {
        self.0.options()
    }
}
