use cron_parser::Schedule;
use jiff::{Timestamp, tz::TimeZone};
use sisa_lock_core::LockError;
use sqlx::PgPool;

/// Configuration for the optional cleanup worker.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CleanupSettings {
    /// Five-field UTC schedule, beginning with minutes.
    pub cron: String,
}

impl Default for CleanupSettings {
    fn default() -> Self {
        Self {
            cron: "0 * * * *".into(),
        }
    }
}

impl CleanupSettings {
    /// Run until the future is dropped. A failed sweep is retried at the next tick.
    pub async fn run(&self, pool: &PgPool) -> Result<(), LockError> {
        let invalid = || LockError::InvalidSettings {
            field: "cleanup.cron",
            reason: "expected five cron fields with a future UTC occurrence".into(),
        };
        let schedule: Schedule = self.cron.parse().map_err(|_| invalid())?;
        loop {
            let now = Timestamp::now().to_zoned_datetime(TimeZone::UTC);
            let next = schedule.next_after(&now).ok_or_else(invalid)?;
            tokio::time::sleep(
                next.duration_since(&now)
                    .try_into()
                    .map_err(|_| invalid())?,
            )
            .await;
            if let Err(error) = cleanup_expired(pool).await {
                tracing::warn!(%error,"lease cleanup failed");
            }
        }
    }
}

/// Delete expired leases once. A concurrent sweep returns zero without waiting.
pub async fn cleanup_expired(pool: &PgPool) -> Result<u64, LockError> {
    // Two integers use a separate advisory namespace from the bigint name hashes.
    let count = sqlx::raw_sql(
        "WITH sweep AS MATERIALIZED (SELECT pg_try_advisory_xact_lock(1936289633,1) AS elected)
        DELETE FROM sisa_locks WHERE expires_at <= now() AND (SELECT elected FROM sweep)",
    )
    .execute(pool)
    .await
    .map_err(LockError::backend)?
    .rows_affected();
    opentelemetry::global::meter("sisa-lock")
        .u64_counter("sisa.lock.cleanup.rows")
        .build()
        .add(count, &[]);
    Ok(count)
}

#[tokio::test]
async fn hourly_worker_sleeps_and_invalid_schedules_fail_before_connecting() {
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
