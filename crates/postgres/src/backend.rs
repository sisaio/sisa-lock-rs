//! The statements a lock runs on the `sisa_locks` table.
//!
//! None is a prepared statement kept on the connection, and each runs in a transaction, since
//! PgBouncer's transaction pooling may move the next statement to another connection, even
//! between the parse and the bind of an unnamed one.

use std::time::Duration;

use sisa_lock_core::{
    LockError, LockName,
    backend::{LockBackend, Owner},
};
use sqlx::PgPool;

use crate::try_xact_lock;

/// Takes the row when it is new, has run out, or is this owner's already, with the next fence.
const ACQUIRE: &str = r"
    INSERT INTO sisa_locks AS held (name, owner, expires_at)
    VALUES ($1, $2, clock_timestamp() + $3::bigint * interval '1 microsecond')
    ON CONFLICT (name) DO UPDATE
        SET owner = excluded.owner, fence = excluded.fence, expires_at = excluded.expires_at
        WHERE held.expires_at <= clock_timestamp() OR held.owner = excluded.owner
    RETURNING fence";

/// Moves the expiry while the row is still this owner's and hasn't run out.
const RENEW: &str = r"
    UPDATE sisa_locks SET expires_at = clock_timestamp() + $3::bigint * interval '1 microsecond'
    WHERE name = $1 AND owner = $2 AND expires_at > clock_timestamp()";

/// Deletes the row while it is still this owner's and hasn't run out.
const RELEASE: &str = r"
    DELETE FROM sisa_locks WHERE name = $1 AND owner = $2 AND expires_at > clock_timestamp()";

/// The lock table, on the service's own pool.
pub(crate) struct Backend {
    pool: PgPool,
}

impl Backend {
    pub(crate) fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// A TTL in microseconds, rounded up so the server never shortens it. The core keeps a TTL within
/// a day, so it fits.
fn micros(ttl: Duration) -> i64 {
    ttl.as_nanos().div_ceil(1000) as i64
}

// Acquire, renew and release as one short transaction each.
impl LockBackend for Backend {
    const PROVIDER: &'static str = "postgres";

    async fn ping(&self) -> Result<(), LockError> {
        sqlx::raw_sql("SELECT 1")
            .execute(&self.pool)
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
        let mut tx = self.pool.begin().await.map_err(LockError::backend)?;

        // One acquire of a name at a time takes a number from the sequence, also while its row
        // is deleted. Otherwise an earlier number could wait behind the row's lock and become
        // visible after a higher fence.
        if !try_xact_lock(&mut tx, name).await? {
            tx.rollback().await.map_err(LockError::backend)?;

            return Ok(None);
        }

        let fence: Option<i64> = sqlx::query_scalar(ACQUIRE)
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
        let mut tx = self.pool.begin().await.map_err(LockError::backend)?;
        let result = sqlx::query(RENEW)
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
        let mut tx = self.pool.begin().await.map_err(LockError::backend)?;
        let result = sqlx::query(RELEASE)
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
