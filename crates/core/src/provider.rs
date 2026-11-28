//! The provider contract, and [`Locks`], the one implementation every backend builds on.

use std::{fmt, pin::Pin, sync::Arc, time::Duration};

use tokio::time::{Instant, sleep};
use tracing::{Instrument, field};

use crate::{
    backend::{LockBackend, Owner, random_below},
    error::LockError,
    guard::{Lease, LockGuard},
    metrics::{Metrics, Operation, WaitOutcome},
    name::{LockName, check_namespace},
    sealed::Sealed,
    settings::{LockOptions, LockSettings},
};

/// The future a [`LockProvider`] call returns.
pub type LockFuture<'call, T> = Pin<Box<dyn Future<Output = Result<T, LockError>> + Send + 'call>>;

/// Takes distributed locks. Every backend's provider implements it, so code that takes a
/// `&dyn LockProvider` or an `Arc<dyn LockProvider>` runs on any of them, and the backend is
/// picked in the service's settings.
///
/// The trait is sealed: the providers in this workspace are its only implementations, so it can
/// gain methods without a breaking release.
pub trait LockProvider: Sealed + fmt::Debug + Send + Sync + 'static {
    /// Takes the lock `name`, in the provider's namespace, if nobody holds it. `None` when
    /// another holder has it. Never waits for one.
    fn try_acquire<'call>(
        &'call self,
        name: &'call str,
        options: &'call LockOptions,
    ) -> LockFuture<'call, Option<LockGuard>>;

    /// Takes the lock `name`, waiting up to `options.wait` for another holder to let go.
    /// [`LockError::NotAcquired`] when it didn't.
    fn acquire<'call>(
        &'call self,
        name: &'call str,
        options: &'call LockOptions,
    ) -> LockFuture<'call, LockGuard>;
}

/// A provider on a [`LockBackend`]: it names locks in its namespace, waits and retries, gives
/// each guard the task that renews its lease, and records the metrics and spans. The backend
/// crates wrap it in their own provider.
pub struct Locks<B> {
    backend: Arc<B>,
    namespace: Arc<str>,
    settings: LockSettings,
    metrics: Arc<Metrics>,
}

impl<B: LockBackend> Locks<B> {
    /// Locks named `{namespace}:{name}` on `backend`, with the default settings. The metrics go
    /// to the global meter provider installed now.
    pub fn new(namespace: &str, backend: B) -> Result<Self, LockError> {
        check_namespace(namespace)?;

        Ok(Self {
            backend: Arc::new(backend),
            namespace: namespace.into(),
            settings: LockSettings::default(),
            metrics: Arc::new(Metrics::global(B::PROVIDER, namespace)),
        })
    }

    /// The same locks, recording on `meter` instead of the global meter provider's.
    #[cfg(test)]
    pub(crate) fn with_meter(mut self, meter: &opentelemetry::metrics::Meter) -> Self {
        self.metrics = Arc::new(Metrics::new(meter, B::PROVIDER, &self.namespace));
        self
    }

    /// The same locks with `settings`, which set the defaults of [`options`](Self::options) and
    /// how often `acquire` retries. Their `provider` and `namespace` aren't read here.
    pub fn with_settings(mut self, settings: LockSettings) -> Result<Self, LockError> {
        settings.check()?;
        self.settings = settings;

        Ok(self)
    }

    /// The namespace in front of every lock name.
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    /// The settings.
    pub fn settings(&self) -> &LockSettings {
        &self.settings
    }

    /// The options the settings give: their TTL, wait and renewal.
    pub fn options(&self) -> LockOptions {
        self.settings.options()
    }

    /// The backend, for the backend crate's own calls.
    pub fn backend(&self) -> &B {
        &self.backend
    }

    /// One try, with the name and options already checked, in a `lock try` span that records
    /// the fence it got.
    async fn try_once(
        &self,
        name: &LockName,
        options: &LockOptions,
        renew_every: Option<Duration>,
    ) -> Result<Option<LockGuard>, LockError> {
        let owner = Owner::new();
        let acquired_at = Instant::now();
        let span = tracing::debug_span!("lock try", lock = %name, fence = field::Empty);
        let acquired = self
            .backend
            .acquire(name, &owner, options.ttl)
            .instrument(span.clone())
            .await;
        let fence = match acquired {
            Ok(Some(fence)) => fence,
            Ok(None) => return Ok(None),
            Err(error) => {
                self.metrics.error(Operation::Acquire);
                return Err(error);
            }
        };
        span.record("fence", fence);
        self.metrics.acquired();

        let lease = Lease {
            backend: Arc::clone(&self.backend),
            metrics: Arc::clone(&self.metrics),
            name: name.clone(),
            fence,
            owner,
            ttl: options.ttl,
            renew_every,
            margin: options.margin(),
            acquired_at,
        };

        Ok(Some(LockGuard::hold(lease)))
    }

    async fn try_acquire_checked(
        &self,
        name: &str,
        options: &LockOptions,
    ) -> Result<Option<LockGuard>, LockError> {
        let renew_every = options.renewal()?;
        let name = LockName::new(&self.namespace, name)?;

        let guard = self.try_once(&name, options, renew_every).await?;
        if guard.is_none() {
            self.metrics.not_acquired();
        }

        Ok(guard)
    }

    /// Waits for the lock in a `lock acquire` span, and records how long.
    async fn acquire_checked(
        &self,
        name: &str,
        options: &LockOptions,
    ) -> Result<LockGuard, LockError> {
        let renew_every = options.renewal()?;
        let name = LockName::new(&self.namespace, name)?;
        let span = tracing::debug_span!("lock acquire", lock = %name, fence = field::Empty);
        let started = Instant::now();

        let outcome = self
            .wait_for(&name, options, renew_every, started)
            .instrument(span.clone())
            .await;

        let waited = started.elapsed();
        match &outcome {
            Ok(guard) => {
                span.record("fence", guard.fence());
                self.metrics.waited(waited, WaitOutcome::Acquired);
            }
            Err(LockError::NotAcquired { .. }) => {
                self.metrics.not_acquired();
                self.metrics.waited(waited, WaitOutcome::NotAcquired);
            }
            Err(_) => self.metrics.waited(waited, WaitOutcome::Error),
        }

        outcome
    }

    /// Tries until one try takes the lock or the wait from `started` runs out.
    async fn wait_for(
        &self,
        name: &LockName,
        options: &LockOptions,
        renew_every: Option<Duration>,
        started: Instant,
    ) -> Result<LockGuard, LockError> {
        let deadline = started + options.wait;
        let poll = self.settings.poll();

        loop {
            if let Some(guard) = self.try_once(name, options, renew_every).await? {
                return Ok(guard);
            }

            let now = Instant::now();
            if now >= deadline {
                return Err(LockError::NotAcquired {
                    name: name.to_string(),
                    waited: now - started,
                });
            }

            // Between half and one and a half polls, so waiters spread out, and one last try at
            // the deadline.
            let jitter = Duration::from_nanos(random_below(
                poll.as_nanos().try_into().unwrap_or(u64::MAX).max(1),
            ));
            sleep((poll / 2 + jitter).min(deadline - now)).await;
        }
    }
}

// Only the namespace and settings: the backend holds connections.
impl<B> fmt::Debug for Locks<B> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Locks")
            .field("namespace", &self.namespace)
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

// The one implementation of the sealed trait outside the backend crates' wrappers.
impl<B: LockBackend> Sealed for Locks<B> {}

// Takes locks on the backend, renewing each lease from its guard's task.
impl<B: LockBackend> LockProvider for Locks<B> {
    fn try_acquire<'call>(
        &'call self,
        name: &'call str,
        options: &'call LockOptions,
    ) -> LockFuture<'call, Option<LockGuard>> {
        Box::pin(self.try_acquire_checked(name, options))
    }

    fn acquire<'call>(
        &'call self,
        name: &'call str,
        options: &'call LockOptions,
    ) -> LockFuture<'call, LockGuard> {
        Box::pin(self.acquire_checked(name, options))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use tokio::time::sleep;

    use super::*;
    use crate::testing::MemoryBackend;

    const TTL: Duration = Duration::from_secs(30);

    fn locks() -> (Locks<MemoryBackend>, MemoryBackend) {
        let backend = MemoryBackend::default();

        (Locks::new("app", backend.clone()).unwrap(), backend)
    }

    fn options() -> LockOptions {
        LockOptions::lease(TTL)
    }

    /// Lets the renewal tasks run up to `duration` of paused time.
    async fn pass(duration: Duration) {
        sleep(duration).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_held_lock_is_not_given_to_another_holder() {
        let (locks, _) = locks();
        let guard = locks.try_acquire("job", &options()).await.unwrap().unwrap();

        assert_eq!(&**guard.name(), "app:job");
        assert!(
            locks
                .try_acquire("job", &options())
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn each_new_holder_gets_a_higher_fence() {
        let (locks, _) = locks();
        let mut fences = Vec::new();

        for _ in 0..3 {
            let guard = locks.try_acquire("job", &options()).await.unwrap().unwrap();
            fences.push(guard.fence());
            guard.release().await.unwrap();
        }

        assert_eq!(fences, [1, 2, 3]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_renewed_lease_outlives_its_ttl() {
        let (locks, backend) = locks();
        let guard = locks.try_acquire("job", &options()).await.unwrap().unwrap();

        pass(TTL * 3).await;

        assert!(!guard.is_lost());
        assert!(backend.is_held("app:job"));
        assert!(backend.switches.renewals.load(Ordering::Relaxed) >= 8);
        guard.release().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_renewal_reports_the_lock_lost_within_one_period() {
        let (locks, backend) = locks();
        let guard = locks.try_acquire("job", &options()).await.unwrap().unwrap();

        backend.steal("app:job");
        pass(TTL / 3 + Duration::from_millis(1)).await;

        assert!(guard.is_lost());
        assert!(matches!(guard.release().await, Err(LockError::Lost { .. })));
        assert_eq!(backend.switches.releases.load(Ordering::Relaxed), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_backend_that_fails_reports_the_lock_lost_before_the_lease_ends() {
        let (locks, backend) = locks();
        let started = Instant::now();
        let guard = locks.try_acquire("job", &options()).await.unwrap().unwrap();

        backend.switches.renew_fails.store(true, Ordering::Relaxed);
        guard.lost().await;

        let lost_after = started.elapsed();
        assert!(lost_after < TTL, "lost after {lost_after:?}");
        assert!(lost_after >= TTL - TTL / 10 - Duration::from_millis(1));
        assert!(
            backend.switches.renewals.load(Ordering::Relaxed) > 1,
            "failed renewals retry"
        );
        assert!(
            backend.is_held("app:job"),
            "the server's lease is still running"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_backend_that_hangs_reports_the_lock_lost_before_the_lease_ends() {
        let (locks, backend) = locks();
        let started = Instant::now();
        let guard = locks.try_acquire("job", &options()).await.unwrap().unwrap();

        backend.switches.renew_hangs.store(true, Ordering::Relaxed);
        guard.lost().await;

        assert!(started.elapsed() < TTL);
    }

    #[tokio::test(start_paused = true)]
    async fn a_lease_without_renewal_is_reported_lost_before_it_ends() {
        let (locks, backend) = locks();
        let options = options().without_renewal();
        let started = Instant::now();
        let guard = locks.try_acquire("job", &options).await.unwrap().unwrap();

        guard.lost().await;

        assert!(started.elapsed() < TTL);
        assert_eq!(backend.switches.renewals.load(Ordering::Relaxed), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_dropped_guard_frees_the_lock() {
        let (locks, backend) = locks();
        let guard = locks.try_acquire("job", &options()).await.unwrap().unwrap();

        drop(guard);
        pass(Duration::from_millis(1)).await;

        assert!(!backend.is_held("app:job"));
        assert!(
            locks
                .try_acquire("job", &options())
                .await
                .unwrap()
                .is_some()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn acquire_waits_for_the_holder_to_let_go() {
        let (locks, _) = locks();
        let locks = Arc::new(locks);
        let guard = locks.try_acquire("job", &options()).await.unwrap().unwrap();
        let waiter = tokio::spawn({
            let locks = Arc::clone(&locks);
            async move {
                let options = options().with_wait(Duration::from_secs(5));
                locks.acquire("job", &options).await
            }
        });

        pass(Duration::from_secs(1)).await;
        guard.release().await.unwrap();

        let next = waiter.await.unwrap().unwrap();
        assert_eq!(next.fence(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn acquire_gives_up_when_the_wait_runs_out() {
        let (locks, _) = locks();
        let _guard = locks.try_acquire("job", &options()).await.unwrap().unwrap();
        let options = options().with_wait(Duration::from_secs(2));
        let started = Instant::now();

        let error = locks.acquire("job", &options).await.unwrap_err();

        assert!(matches!(error, LockError::NotAcquired { .. }), "{error}");
        assert_eq!(started.elapsed(), Duration::from_secs(2));
    }

    #[tokio::test(start_paused = true)]
    async fn acquire_without_a_wait_tries_once() {
        let (locks, _) = locks();
        let _guard = locks.try_acquire("job", &options()).await.unwrap().unwrap();
        let started = Instant::now();

        assert!(locks.acquire("job", &options()).await.is_err());
        assert_eq!(started.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_name_that_isnt_allowed_fails_before_the_backend() {
        let (locks, _) = locks();

        let error = locks
            .try_acquire("has space", &options())
            .await
            .unwrap_err();

        assert!(matches!(error, LockError::InvalidName { .. }));
    }

    #[tokio::test(start_paused = true)]
    async fn a_guard_never_shows_its_owner() {
        let (locks, _) = locks();
        let guard = locks.try_acquire("job", &options()).await.unwrap().unwrap();

        assert_eq!(
            format!("{guard:?}"),
            r#"LockGuard { name: "app:job", fence: 1, lost: false }"#
        );
    }

    #[test]
    fn settings_that_cant_work_are_refused() {
        let (locks, _) = locks();
        let settings = LockSettings {
            default_ttl_ms: 0,
            ..LockSettings::default()
        };

        assert!(locks.with_settings(settings).is_err());
    }

    #[test]
    fn the_settings_set_the_default_options() {
        let (locks, _) = locks();
        let settings = LockSettings {
            default_ttl_ms: 1_000,
            ..LockSettings::default()
        };
        let locks = locks.with_settings(settings).unwrap();

        assert_eq!(locks.options().ttl, Duration::from_secs(1));
    }
}
