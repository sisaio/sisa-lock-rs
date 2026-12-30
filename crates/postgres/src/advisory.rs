//! PostgreSQL's own advisory locks, for a transaction or a session of the caller, by the same
//! names as the leases.

use std::hash::Hasher;

use siphasher::sip::SipHasher24;
use sisa_lock_core::{LockError, LockName};
use sqlx::{PgConnection, Postgres, Transaction};

/// The advisory lock's number: SipHash-2-4 with zero keys over the full name in UTF-8.
pub fn advisory_id(name: &LockName) -> i64 {
    let mut hash = SipHasher24::new_with_keys(0, 0);
    hash.write(name.as_bytes());

    hash.finish() as i64
}

/// Waits until the transaction holds the lock. Its commit or rollback releases it.
pub async fn xact_lock(
    tx: &mut Transaction<'_, Postgres>,
    name: &LockName,
) -> Result<(), LockError> {
    tracing::debug!(lock = %name, "waiting for a transaction lock");

    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .persistent(false)
        .bind(advisory_id(name))
        .execute(&mut **tx)
        .await
        .map_err(LockError::backend)?;

    Ok(())
}

/// Takes the lock for the transaction if it is free, without waiting.
pub async fn try_xact_lock(
    tx: &mut Transaction<'_, Postgres>,
    name: &LockName,
) -> Result<bool, LockError> {
    tracing::debug!(lock = %name, "trying a transaction lock");

    sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
        .persistent(false)
        .bind(advisory_id(name))
        .fetch_one(&mut **tx)
        .await
        .map_err(LockError::backend)
}

/// How the application reaches PostgreSQL, which decides whether session locks work.
#[derive(Debug, Default, Clone, Copy, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdvisorySettings {
    /// Whether PgBouncer pools transactions in between. Session locks are refused then.
    pub pgbouncer: bool,
}

impl AdvisorySettings {
    /// Takes the lock for the session of `conn` if it is free, without waiting.
    ///
    /// Use a connection of its own, and close it when the call is cancelled or its error leaves
    /// the outcome open. Each call that returned `true` needs one [`session_unlock`] before the
    /// connection is used for anything else.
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

        tracing::debug!(lock = %name, "trying a session lock");

        sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
            .persistent(false)
            .bind(advisory_id(name))
            .fetch_one(conn)
            .await
            .map_err(LockError::backend)
    }
}

/// Releases a session lock once, on the direct connection that took it.
pub async fn session_unlock(conn: &mut PgConnection, name: &LockName) -> Result<bool, LockError> {
    sqlx::query_scalar("SELECT pg_advisory_unlock($1)")
        .persistent(false)
        .bind(advisory_id(name))
        .fetch_one(conn)
        .await
        .map_err(LockError::backend)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Other versions and languages take the same lock, so the number never changes.
    #[test]
    fn a_name_keeps_its_number() {
        assert_eq!(
            advisory_id(&LockName::new("app", "job").unwrap()),
            -6_661_928_062_730_960_177
        );
    }
}
