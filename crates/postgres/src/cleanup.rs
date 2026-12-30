//! Deleting the rows of leases that ran out.

use std::sync::LazyLock;

use cron_parser::Schedule;
use jiff::{Timestamp, tz::TimeZone};
use opentelemetry::metrics::Counter;
use sisa_lock_core::LockError;
use sqlx::PgPool;

/// The rows deleted, from the meter provider installed at the first sweep.
static ROWS: LazyLock<Counter<u64>> = LazyLock::new(|| {
    opentelemetry::global::meter("sisa-lock")
        .u64_counter("sisa.lock.cleanup.rows")
        .with_description("Expired rows deleted")
        .build()
});

/// When the cleanup worker sweeps.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CleanupSettings {
    /// Five cron fields in UTC, starting with the minutes. Every hour by default.
    pub cron: String,
}

// Every hour, on the hour.
impl Default for CleanupSettings {
    fn default() -> Self {
        Self {
            cron: "0 * * * *".into(),
        }
    }
}

impl CleanupSettings {
    /// Sweeps on the schedule until dropped. A sweep that fails is tried again at the next time.
    pub async fn run(&self, pool: &PgPool) -> Result<(), LockError> {
        let invalid = || LockError::InvalidSettings {
            field: "cleanup.cron",
            reason: "expected five cron fields with a future UTC occurrence".into(),
        };
        let schedule: Schedule = self.cron.parse().map_err(|_| invalid())?;

        loop {
            let now = Timestamp::now().to_zoned_datetime(TimeZone::UTC);
            let next = schedule.next_after(&now).ok_or_else(invalid)?;
            let wait = next
                .duration_since(&now)
                .try_into()
                .map_err(|_| invalid())?;
            tokio::time::sleep(wait).await;

            if let Err(error) = cleanup_expired(pool).await {
                tracing::warn!(%error, "the cleanup of expired leases failed");
            }
        }
    }
}

/// Deletes the expired leases once, and returns how many. While another sweep runs, it returns
/// zero without waiting.
pub async fn cleanup_expired(pool: &PgPool) -> Result<u64, LockError> {
    // An advisory lock of two integers can't meet one of a lock's name, which is one bigint.
    let count = sqlx::raw_sql(
        "WITH sweep AS MATERIALIZED (SELECT pg_try_advisory_xact_lock(1936289633, 1) AS elected)
         DELETE FROM sisa_locks WHERE expires_at <= now() AND (SELECT elected FROM sweep)",
    )
    .execute(pool)
    .await
    .map_err(LockError::backend)?
    .rows_affected();
    ROWS.add(count, &[]);

    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_worker_waits_for_its_time_and_refuses_a_bad_schedule_before_it_connects() {
        let pool = PgPool::connect_lazy("postgres://localhost/test").unwrap();
        let invalid = CleanupSettings {
            cron: "bad schedule".into(),
        };

        assert!(matches!(
            invalid.run(&pool).await,
            Err(LockError::InvalidSettings {
                field: "cleanup.cron",
                ..
            })
        ));

        let worker = tokio::spawn(async move { CleanupSettings::default().run(&pool).await });
        tokio::task::yield_now().await;
        assert!(!worker.is_finished());
        worker.abort();
    }
}
