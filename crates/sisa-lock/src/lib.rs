#![doc = include_str!("../README.md")]
#![cfg_attr(docsrs, feature(doc_cfg))]

pub use sisa_lock_core::{
    AcquireSettings, CancellationToken, LockError, LockFuture, LockGuard, LockName, LockOptions,
    LockProvider, LockSettings, MAX_DURATION, MAX_NAME_LEN, ProviderKind,
    WaitForCancellationFuture, metrics, run_as_leader,
};
#[cfg(feature = "postgres")]
pub use sisa_lock_postgres::{self as postgres, PgLeaseLocks};
#[cfg(feature = "redis")]
pub use sisa_lock_redis::{RedisLocks, redis, sisa_caching_redis};

/// The provider `settings.provider` names, in `settings.namespace`, with the rest of `settings`,
/// on the server at `url`. Fails when either isn't set, or when the backend's feature is off.
///
/// For Redis, `url` is one server's, as `RedisLocks::connect` takes it. For Cluster or Sentinel,
/// build a `RedisLocks` on the connection and call its `with_settings`.
pub async fn connect(
    settings: &LockSettings,
    url: &str,
) -> Result<Box<dyn LockProvider>, LockError> {
    settings.check()?;
    let Some(namespace) = settings.namespace.as_deref() else {
        return Err(LockError::InvalidSettings {
            field: "namespace",
            reason: "is not set; set it to the service's name".to_owned(),
        });
    };

    match settings.provider {
        None => Err(LockError::InvalidSettings {
            field: "provider",
            reason: "is not set; set it to `redis` or `postgres`".to_owned(),
        }),
        #[cfg(feature = "postgres")]
        Some(ProviderKind::Postgres) => {
            let pool = postgres::sqlx::PgPool::connect(url)
                .await
                .map_err(LockError::backend)?;
            Ok(Box::new(
                PgLeaseLocks::new(namespace, pool)?.with_settings(settings.clone())?,
            ))
        }
        #[cfg(not(feature = "postgres"))]
        Some(ProviderKind::Postgres) => Err(LockError::InvalidSettings {
            field: "provider",
            reason: "enable the postgres feature".into(),
        }),
        Some(ProviderKind::Redis) => connect_redis(namespace, settings, url).await,
        Some(_) => Err(LockError::InvalidSettings {
            field: "provider",
            reason: "names a backend this release of sisa-lock doesn't have".to_owned(),
        }),
    }
}

#[cfg(feature = "redis")]
async fn connect_redis(
    namespace: &str,
    settings: &LockSettings,
    url: &str,
) -> Result<Box<dyn LockProvider>, LockError> {
    let locks = RedisLocks::connect(namespace, url)
        .await?
        .with_settings(settings.clone())?;

    Ok(Box::new(locks))
}

#[cfg(not(feature = "redis"))]
async fn connect_redis(
    _namespace: &str,
    _settings: &LockSettings,
    _url: &str,
) -> Result<Box<dyn LockProvider>, LockError> {
    Err(LockError::InvalidSettings {
        field: "provider",
        reason: "is `redis`, but the `redis` feature of sisa-lock is off".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(json: &str) -> LockSettings {
        serde_json::from_str(json).unwrap()
    }

    async fn error(settings: &LockSettings) -> LockError {
        connect(settings, "redis://127.0.0.1:1")
            .await
            .err()
            .unwrap()
    }

    #[tokio::test]
    async fn settings_without_a_provider_are_refused() {
        let error = error(&settings(r#"{ "namespace": "billing" }"#)).await;

        assert!(
            matches!(
                error,
                LockError::InvalidSettings {
                    field: "provider",
                    ..
                }
            ),
            "{error}"
        );
    }

    #[tokio::test]
    async fn settings_without_a_namespace_are_refused() {
        let error = error(&settings(r#"{ "provider": "redis" }"#)).await;

        assert!(
            matches!(
                error,
                LockError::InvalidSettings {
                    field: "namespace",
                    ..
                }
            ),
            "{error}"
        );
    }

    #[cfg(not(feature = "redis"))]
    #[tokio::test]
    async fn a_backend_whose_feature_is_off_names_the_feature() {
        let error = error(&settings(
            r#"{ "provider": "redis", "namespace": "billing" }"#,
        ))
        .await;

        assert!(
            error
                .to_string()
                .contains("the `redis` feature of sisa-lock is off"),
            "{error}"
        );
    }

    #[cfg(feature = "redis")]
    #[tokio::test]
    async fn redis_settings_reach_a_server_or_fail_as_the_backend() {
        // Nothing listens on port 1, so the connection fails: the provider was the Redis one.
        let error = error(&settings(
            r#"{ "provider": "redis", "namespace": "billing" }"#,
        ))
        .await;

        assert!(matches!(error, LockError::Backend(_)), "{error}");
    }

    #[tokio::test]
    async fn settings_that_cant_work_are_refused_before_connecting() {
        let error = error(&settings(
            r#"{ "provider": "redis", "namespace": "billing", "default_ttl_ms": 0 }"#,
        ))
        .await;

        assert!(
            matches!(
                error,
                LockError::InvalidSettings {
                    field: "default_ttl_ms",
                    ..
                }
            ),
            "{error}"
        );
    }
}

#[cfg(feature = "health")]
pub use sisa_health_checks_core as health;
/// Backend connectivity check. Register with the READY tag only.
#[cfg(feature = "health")]
#[derive(Debug)]
pub struct LockReadiness(pub std::sync::Arc<dyn LockProvider>);

#[cfg(feature = "health")]
impl health::HealthCheck for LockReadiness {
    async fn check(&self, context: &health::CheckContext) -> health::HealthResult {
        match tokio::time::timeout(context.timeout(), self.0.ping()).await {
            Ok(Ok(())) => health::HealthResult::healthy(),
            _ => health::HealthResult::unhealthy("lock backend unavailable"),
        }
    }
}

#[cfg(feature = "cache")]
mod cache;
#[cfg(feature = "cache")]
pub use cache::LockedCache;
