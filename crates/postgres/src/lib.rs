//! PostgreSQL leases on an application pool. Run [`MIGRATOR`] before acquiring locks.
mod advisory;
mod cleanup;

pub use advisory::*;
pub use cleanup::*;
use sisa_lock_core::{
    LockError, LockFuture, LockGuard, LockName, LockOptions, LockProvider, LockSettings, Locks,
    backend::{LockBackend, Owner},
    sealed::Sealed,
};
pub use sqlx;
use sqlx::PgPool;
use std::time::Duration;

/// Embedded schema. Services with their own migration history can copy the SQL instead.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();

/// Renewable leases using the service's own database pool.
#[derive(Debug)]
pub struct PgLeaseLocks(Locks<Backend>);

impl PgLeaseLocks {
    /// Use an existing pool. Lease queries disable statement caching for transaction pools.
    pub fn new(namespace: &str, pool: PgPool) -> Result<Self, LockError> {
        Locks::new(namespace, Backend(pool)).map(Self)
    }
    /// Apply validated lease and retry defaults.
    pub fn with_settings(self, settings: LockSettings) -> Result<Self, LockError> {
        self.0.with_settings(settings).map(Self)
    }
    /// The prefix shared by all locks.
    pub fn namespace(&self) -> &str {
        self.0.namespace()
    }
    /// Current defaults.
    pub fn settings(&self) -> &LockSettings {
        self.0.settings()
    }
    /// Options for one acquire.
    pub fn options(&self) -> LockOptions {
        self.0.options()
    }
}

impl Sealed for PgLeaseLocks {}
impl LockProvider for PgLeaseLocks {
    fn try_acquire<'a>(
        &'a self,
        name: &'a str,
        options: &'a LockOptions,
    ) -> LockFuture<'a, Option<LockGuard>> {
        self.0.try_acquire(name, options)
    }
    fn acquire<'a>(&'a self, name: &'a str, options: &'a LockOptions) -> LockFuture<'a, LockGuard> {
        self.0.acquire(name, options)
    }
    fn options(&self) -> LockOptions {
        self.0.options()
    }
    fn ping(&self) -> LockFuture<'_, ()> {
        self.0.ping()
    }
}

struct Backend(PgPool);

fn micros(ttl: Duration) -> i64 {
    // Core caps TTL at one day. Round up so the server never shortens it.
    ttl.as_nanos().div_ceil(1000) as i64
}

impl LockBackend for Backend {
    const PROVIDER: &'static str = "postgres";
    async fn ping(&self) -> Result<(), LockError> {
        sqlx::raw_sql("SELECT 1")
            .execute(&self.0)
            .await
            .map_err(LockError::backend)?;
        Ok(())
    }
    async fn acquire(
        &self,
        name: &LockName,
        owner: &Owner,
        ttl: Duration,
    ) -> Result<Option<u64>, LockError> {
        // Serialize before nextval, even across a DELETE. Otherwise an earlier sequence
        // value can sit behind a row lock and become visible after a higher fence.
        let mut tx = self.0.begin().await.map_err(LockError::backend)?;
        if !try_xact_lock(&mut tx, name).await? {
            tx.rollback().await.map_err(LockError::backend)?;
            return Ok(None);
        }
        let fence: Option<i64> = sqlx::query_scalar(
            "INSERT INTO sisa_locks AS held (name, owner, expires_at)
             VALUES ($1,$2,clock_timestamp() + $3::bigint * interval '1 microsecond')
             ON CONFLICT (name) DO UPDATE SET owner=excluded.owner, fence=excluded.fence,
                 expires_at=excluded.expires_at
             WHERE held.expires_at <= clock_timestamp() OR held.owner=excluded.owner
             RETURNING fence",
        )
        .persistent(false)
        .bind(&**name)
        .bind(owner.as_str())
        .bind(micros(ttl))
        .fetch_optional(&mut *tx)
        .await
        .map_err(LockError::backend)?;
        tx.commit().await.map_err(LockError::backend)?;
        Ok(fence.map(|value| value as u64))
    }
    async fn renew(
        &self,
        name: &LockName,
        owner: &Owner,
        ttl: Duration,
    ) -> Result<bool, LockError> {
        let mut tx = self.0.begin().await.map_err(LockError::backend)?;
        // PgBouncer must keep the same backend through Parse and Bind, even for
        // an unnamed statement. Release has the same requirement.
        let result = sqlx::query(
            "UPDATE sisa_locks SET expires_at=clock_timestamp()+$3::bigint * interval '1 microsecond'
             WHERE name=$1 AND owner=$2 AND expires_at>clock_timestamp()",
        )
        .persistent(false)
        .bind(&**name)
        .bind(owner.as_str())
        .bind(micros(ttl))
        .execute(&mut *tx)
        .await
        .map_err(LockError::backend)?;
        tx.commit().await.map_err(LockError::backend)?;
        Ok(result.rows_affected() == 1)
    }
    async fn release(&self, name: &LockName, owner: &Owner) -> Result<bool, LockError> {
        let mut tx = self.0.begin().await.map_err(LockError::backend)?;
        let result = sqlx::query(
            "DELETE FROM sisa_locks WHERE name=$1 AND owner=$2 AND expires_at>clock_timestamp()",
        )
        .persistent(false)
        .bind(&**name)
        .bind(owner.as_str())
        .execute(&mut *tx)
        .await
        .map_err(LockError::backend)?;
        tx.commit().await.map_err(LockError::backend)?;
        Ok(result.rows_affected() == 1)
    }
}
