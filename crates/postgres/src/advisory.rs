use siphasher::sip::SipHasher24;
use sisa_lock_core::{LockError, LockName};
use sqlx::{PgConnection, Postgres, Transaction};
use std::hash::Hasher;

/// SipHash-2-4 with zero keys over the full UTF-8 lock name.
pub fn advisory_id(name: &LockName) -> i64 {
    let mut hash = SipHasher24::new_with_keys(0, 0);
    hash.write(name.as_bytes());
    hash.finish() as i64
}

/// Wait until this transaction holds the advisory lock. Commit or rollback releases it.
pub async fn xact_lock(
    tx: &mut Transaction<'_, Postgres>,
    name: &LockName,
) -> Result<(), LockError> {
    tracing::debug!(lock=%name,"waiting for transaction lock");
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .persistent(false)
        .bind(advisory_id(name))
        .execute(&mut **tx)
        .await
        .map_err(LockError::backend)?;
    Ok(())
}

/// Try once, without waiting for another transaction.
pub async fn try_xact_lock(
    tx: &mut Transaction<'_, Postgres>,
    name: &LockName,
) -> Result<bool, LockError> {
    tracing::debug!(lock=%name,"trying transaction lock");
    sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
        .persistent(false)
        .bind(advisory_id(name))
        .fetch_one(&mut **tx)
        .await
        .map_err(LockError::backend)
}

/// Session lock policy for a connection.
#[derive(Debug, Default, Clone, Copy, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdvisorySettings {
    /// Refuse session locks under transaction pooling.
    pub pgbouncer: bool,
}
impl AdvisorySettings {
    /// Acquire on a dedicated connection. Close it on cancellation or ambiguous errors.
    /// Every successful call requires a matching unlock before reusing the connection.
    pub async fn try_session_lock(
        &self,
        conn: &mut PgConnection,
        name: &LockName,
    ) -> Result<bool, LockError> {
        if self.pgbouncer {
            return Err(LockError::InvalidSettings {
                field: "pgbouncer",
                reason: "PgBouncer transaction pooling can switch backend sessions and leak a session lock".into(),
            });
        }
        tracing::debug!(lock=%name,"trying session lock");
        sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
            .persistent(false)
            .bind(advisory_id(name))
            .fetch_one(conn)
            .await
            .map_err(LockError::backend)
    }
}

/// Release once on the same direct connection that took the lock.
pub async fn session_unlock(conn: &mut PgConnection, name: &LockName) -> Result<bool, LockError> {
    sqlx::query_scalar("SELECT pg_advisory_unlock($1)")
        .persistent(false)
        .bind(advisory_id(name))
        .fetch_one(conn)
        .await
        .map_err(LockError::backend)
}

#[test]
fn stable_id() {
    assert_eq!(
        advisory_id(&LockName::new("app", "job").unwrap()),
        -6661928062730960177
    );
}
