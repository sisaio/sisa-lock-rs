//! The backend as a health check.

use std::sync::Arc;

use crate::{
    LockProvider,
    health::{CheckContext, HealthCheck, HealthResult},
};

/// Whether the lock backend answers. Register it with the ready tag only: a restart doesn't bring
/// a backend back.
#[derive(Debug)]
pub struct LockReadiness(pub Arc<dyn LockProvider>);

// Pings the backend, within the check's timeout.
impl HealthCheck for LockReadiness {
    async fn check(&self, context: &CheckContext) -> HealthResult {
        match tokio::time::timeout(context.timeout(), self.0.ping()).await {
            Ok(Ok(())) => HealthResult::healthy(),
            _ => HealthResult::unhealthy("lock backend unavailable"),
        }
    }
}
