//! The metrics the providers record, through the [OpenTelemetry](https://opentelemetry.io)
//! metrics API under the meter `sisa-lock`. Nothing is recorded until the application installs an
//! OpenTelemetry SDK meter provider. Install it before building the first provider: each provider
//! creates its instruments when it is built, from the provider installed then.
//!
//! | Metric | Type | What it counts |
//! | --- | --- | --- |
//! | `sisa.lock.acquired` | counter | Acquires that took the lock, by `try_acquire` or `acquire` |
//! | `sisa.lock.not_acquired` | counter | `try_acquire` calls that found the lock held, and `acquire` calls that waited it out without taking it |
//! | `sisa.lock.wait.duration` | histogram, seconds | How long each `acquire` waited, with `outcome` `acquired`, `not_acquired` or `error` |
//! | `sisa.lock.lost` | counter | Leases reported lost before their release, with `reason`: `refused` when the backend no longer had the holder, `timeout` when it didn't answer before a tenth of the TTL was left, or `expired` for a lease without renewal |
//! | `sisa.lock.leader.handovers` | counter | Leadership terms ended, including caller cancellation |
//! | `sisa.lock.leader.duration` | histogram, seconds | Time spent leading per term |
//! | `sisa.lock.errors` | counter | Backend calls that failed, with `operation` `acquire`, `renew` or `release` |
//!
//! Every metric has a `provider` attribute, such as `redis`, and a `namespace` attribute with
//! the provider's namespace. Lock names aren't attributes: a name per tenant or per job would make
//! a series for each. The spans carry them instead.

use std::time::Duration;

use opentelemetry::{
    KeyValue, global,
    metrics::{Counter, Histogram, Meter},
};

/// Why a lease was reported lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LostReason {
    /// The backend no longer had the holder.
    Refused,
    /// The backend didn't answer a renewal before the margin.
    Timeout,
    /// A lease without renewal reached its margin.
    Expired,
}

impl LostReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::Refused => "refused",
            Self::Timeout => "timeout",
            Self::Expired => "expired",
        }
    }
}

/// How an `acquire` that waited ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WaitOutcome {
    Acquired,
    NotAcquired,
    Error,
}

impl WaitOutcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Acquired => "acquired",
            Self::NotAcquired => "not_acquired",
            Self::Error => "error",
        }
    }
}

/// A backend call that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operation {
    Acquire,
    Renew,
    Release,
}

impl Operation {
    fn as_str(self) -> &'static str {
        match self {
            Self::Acquire => "acquire",
            Self::Renew => "renew",
            Self::Release => "release",
        }
    }
}

/// One provider's instruments, with its `provider` and `namespace` attributes.
#[derive(Debug)]
pub(crate) struct Metrics {
    attributes: [KeyValue; 2],
    acquired: Counter<u64>,
    not_acquired: Counter<u64>,
    wait: Histogram<f64>,
    lost: Counter<u64>,
    errors: Counter<u64>,
    handovers: Counter<u64>,
    leadership: Histogram<f64>,
}

impl Metrics {
    /// The instruments of the global meter provider installed now.
    pub(crate) fn global(provider: &'static str, namespace: &str) -> Self {
        Self::new(&global::meter("sisa-lock"), provider, namespace)
    }

    pub(crate) fn new(meter: &Meter, provider: &'static str, namespace: &str) -> Self {
        Self {
            attributes: [
                KeyValue::new("provider", provider),
                KeyValue::new("namespace", namespace.to_owned()),
            ],
            handovers: meter
                .u64_counter("sisa.lock.leader.handovers")
                .with_description("Terms as the leader that ended")
                .build(),
            leadership: meter
                .f64_histogram("sisa.lock.leader.duration")
                .with_unit("s")
                .with_description("How long each term as the leader lasted")
                .build(),
            acquired: meter
                .u64_counter("sisa.lock.acquired")
                .with_description("Acquires that took the lock")
                .build(),
            not_acquired: meter
                .u64_counter("sisa.lock.not_acquired")
                .with_description(
                    "Acquires that found the lock held, or waited it out without taking it",
                )
                .build(),
            wait: meter
                .f64_histogram("sisa.lock.wait.duration")
                .with_unit("s")
                .with_description("How long each acquire waited for the lock")
                .build(),
            lost: meter
                .u64_counter("sisa.lock.lost")
                .with_description("Leases reported lost before their release")
                .build(),
            errors: meter
                .u64_counter("sisa.lock.errors")
                .with_description("Backend calls that failed")
                .build(),
        }
    }

    pub(crate) fn end_term(&self, duration: Duration) {
        self.handovers.add(1, &self.attributes);
        self.leadership
            .record(duration.as_secs_f64(), &self.attributes);
    }

    pub(crate) fn acquired(&self) {
        self.acquired.add(1, &self.attributes);
    }

    pub(crate) fn not_acquired(&self) {
        self.not_acquired.add(1, &self.attributes);
    }

    pub(crate) fn waited(&self, waited: Duration, outcome: WaitOutcome) {
        self.wait.record(
            waited.as_secs_f64(),
            &self.with("outcome", outcome.as_str()),
        );
    }

    pub(crate) fn lost(&self, reason: LostReason) {
        self.lost.add(1, &self.with("reason", reason.as_str()));
    }

    pub(crate) fn error(&self, operation: Operation) {
        self.errors
            .add(1, &self.with("operation", operation.as_str()));
    }

    fn with(&self, key: &'static str, value: &'static str) -> [KeyValue; 3] {
        let [provider, namespace] = self.attributes.clone();

        [provider, namespace, KeyValue::new(key, value)]
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io,
        sync::{Mutex, PoisonError, atomic::Ordering},
    };

    use opentelemetry::metrics::MeterProvider;
    use opentelemetry_sdk::metrics::{
        InMemoryMetricExporter, PeriodicReader, SdkMeterProvider,
        data::{AggregatedMetrics, MetricData},
    };
    use tokio::time::sleep;

    use super::*;
    use crate::{LockError, LockOptions, LockProvider, Locks, testing::MemoryBackend};

    const TTL: Duration = Duration::from_secs(30);

    /// A meter provider of the test's own, and what it recorded.
    struct Recorded {
        exporter: InMemoryMetricExporter,
        provider: SdkMeterProvider,
    }

    impl Recorded {
        fn new() -> Self {
            let exporter = InMemoryMetricExporter::default();
            let provider = SdkMeterProvider::builder()
                .with_reader(PeriodicReader::builder(exporter.clone()).build())
                .build();

            Self { exporter, provider }
        }

        fn locks(&self) -> (Locks<MemoryBackend>, MemoryBackend) {
            let backend = MemoryBackend::default();
            let locks = Locks::new("app", backend.clone())
                .unwrap()
                .with_meter(&self.provider.meter("sisa-lock"));

            (locks, backend)
        }

        /// The value of the counter `name`, or the count of the histogram `name`, with the
        /// attributes `provider=memory`, `namespace=app` and `attributes`, and no others.
        fn value(&self, name: &str, attributes: &[KeyValue]) -> u64 {
            self.provider.force_flush().unwrap();

            let wanted = [
                &[
                    KeyValue::new("provider", "memory"),
                    KeyValue::new("namespace", "app"),
                ],
                attributes,
            ]
            .concat();
            let matches = |found: Vec<&KeyValue>| {
                found.len() == wanted.len() && wanted.iter().all(|kv| found.contains(&kv))
            };

            self.exporter
                .get_finished_metrics()
                .unwrap()
                .iter()
                .flat_map(|resource| resource.scope_metrics())
                .flat_map(|scope| scope.metrics())
                .filter(|metric| metric.name() == name)
                .flat_map(|metric| -> Vec<u64> {
                    match metric.data() {
                        AggregatedMetrics::U64(MetricData::Sum(sum)) => sum
                            .data_points()
                            .filter(|point| matches(point.attributes().collect()))
                            .map(|point| point.value())
                            .collect(),
                        AggregatedMetrics::F64(MetricData::Histogram(histogram)) => histogram
                            .data_points()
                            .filter(|point| matches(point.attributes().collect()))
                            .map(|point| point.count())
                            .collect(),
                        _ => Vec::new(),
                    }
                })
                .last()
                .unwrap_or_default()
        }
    }

    fn options() -> LockOptions {
        LockOptions::lease(TTL)
    }

    #[tokio::test(start_paused = true)]
    async fn acquires_count_whether_they_took_the_lock() {
        let recorded = Recorded::new();
        let (locks, _) = recorded.locks();

        let guard = locks.try_acquire("job", &options()).await.unwrap().unwrap();
        assert!(
            locks
                .try_acquire("job", &options())
                .await
                .unwrap()
                .is_none()
        );

        assert_eq!(recorded.value("sisa.lock.acquired", &[]), 1);
        assert_eq!(recorded.value("sisa.lock.not_acquired", &[]), 1);
        assert_eq!(
            recorded.value("sisa.lock.wait.duration", &[]),
            0,
            "try_acquire doesn't wait"
        );
        guard.release().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn each_wait_is_recorded_with_how_it_ended() {
        let recorded = Recorded::new();
        let (locks, _) = recorded.locks();
        let waiting = options().with_wait(Duration::from_secs(1));

        let guard = locks.acquire("job", &waiting).await.unwrap();
        let error = locks.acquire("job", &waiting).await.unwrap_err();
        assert!(matches!(error, LockError::NotAcquired { .. }));

        let outcome = |outcome| [KeyValue::new("outcome", outcome)];
        assert_eq!(
            recorded.value("sisa.lock.wait.duration", &outcome("acquired")),
            1
        );
        assert_eq!(
            recorded.value("sisa.lock.wait.duration", &outcome("not_acquired")),
            1
        );
        assert_eq!(recorded.value("sisa.lock.acquired", &[]), 1);
        assert_eq!(recorded.value("sisa.lock.not_acquired", &[]), 1);
        guard.release().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_lost_lease_is_counted_with_its_reason() {
        let recorded = Recorded::new();
        let (locks, backend) = recorded.locks();
        let reason = |reason| [KeyValue::new("reason", reason)];

        let stolen = locks
            .try_acquire("stolen", &options())
            .await
            .unwrap()
            .unwrap();
        backend.steal("app:stolen");
        stolen.lost().await;
        assert_eq!(recorded.value("sisa.lock.lost", &reason("refused")), 1);

        let expiring = options().without_renewal();
        let expired = locks
            .try_acquire("expired", &expiring)
            .await
            .unwrap()
            .unwrap();
        expired.lost().await;
        assert_eq!(recorded.value("sisa.lock.lost", &reason("expired")), 1);

        let failing = locks
            .try_acquire("failing", &options())
            .await
            .unwrap()
            .unwrap();
        backend.switches.renew_fails.store(true, Ordering::Relaxed);
        failing.lost().await;
        assert_eq!(recorded.value("sisa.lock.lost", &reason("timeout")), 1);
        assert!(
            recorded.value("sisa.lock.errors", &[KeyValue::new("operation", "renew")]) > 1,
            "each failed renewal counts"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_released_lock_counts_no_loss() {
        let recorded = Recorded::new();
        let (locks, _) = recorded.locks();

        let guard = locks.try_acquire("job", &options()).await.unwrap().unwrap();
        sleep(TTL * 2).await;
        guard.release().await.unwrap();

        for reason in ["refused", "timeout", "expired"] {
            assert_eq!(
                recorded.value("sisa.lock.lost", &[KeyValue::new("reason", reason)]),
                0
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn ignored_cancellation_ends_the_term_and_records_the_handover() {
        let written = Written::install();
        let recorded = Recorded::new();
        let (locks, _backend) = recorded.locks();
        let options = options().without_renewal();
        let (sender, mut events) = tokio::sync::mpsc::unbounded_channel();
        let leader = tokio::spawn(async move {
            crate::run_as_leader(&locks, "singleton", &options, |fence, _stop| {
                sender.send(fence).unwrap();
                std::future::pending()
            })
            .await
        });

        let first = events.recv().await.unwrap();
        assert!(events.recv().await.unwrap() > first);
        assert!(
            written
                .text()
                .contains("the leader's task ignored its cancellation")
        );
        assert_eq!(recorded.value("sisa.lock.leader.handovers", &[]), 1);
        assert_eq!(recorded.value("sisa.lock.leader.duration", &[]), 1);
        leader.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn an_election_warns_once_while_the_backend_is_down() {
        let written = Written::install();
        let recorded = Recorded::new();
        let (locks, backend) = recorded.locks();
        backend
            .switches
            .acquire_fails
            .store(true, Ordering::Relaxed);

        let options = options();
        let election = crate::run_as_leader(&locks, "outage", &options, async |_, _| {});
        let ended = tokio::time::timeout(Duration::from_secs(10), election).await;
        assert!(ended.is_err(), "it keeps trying");

        let tries = recorded.value("sisa.lock.errors", &[KeyValue::new("operation", "acquire")]);
        assert!(tries > 10, "only {tries} tries");
        let warnings = written.text().matches("the leader election failed").count();
        assert_eq!(warnings, 1);
    }

    /// Everything the global subscriber writes, spans and their fields included, from every test
    /// in this binary.
    #[derive(Clone, Copy)]
    struct Written;

    static WRITTEN: Mutex<Vec<u8>> = Mutex::new(Vec::new());

    impl Written {
        /// Installs the global subscriber once. A global one rather than one per test: a
        /// subscriber set for one thread misses the spans other tests' threads registered first.
        fn install() -> Self {
            static INSTALLED: std::sync::Once = std::sync::Once::new();

            INSTALLED.call_once(|| {
                let subscriber = tracing_subscriber::fmt()
                    .with_max_level(tracing::Level::DEBUG)
                    .with_span_events(tracing_subscriber::fmt::format::FmtSpan::CLOSE)
                    .with_ansi(false)
                    .with_writer(|| Written)
                    .finish();
                tracing::subscriber::set_global_default(subscriber).unwrap();
            });
            Self
        }

        fn text(self) -> String {
            let bytes = WRITTEN.lock().unwrap_or_else(PoisonError::into_inner);

            String::from_utf8_lossy(&bytes).into_owned()
        }
    }

    impl io::Write for Written {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            WRITTEN
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn spans_and_logs_carry_the_name_and_fence_but_never_the_owner() {
        let written = Written::install();
        let recorded = Recorded::new();
        let (locks, backend) = recorded.locks();

        let guard = locks.try_acquire("job", &options()).await.unwrap().unwrap();
        let owner = backend.owner_of("app:job").unwrap();
        sleep(TTL / 3 + Duration::from_millis(1)).await;
        backend.steal("app:job");
        sleep(TTL / 3 + Duration::from_millis(1)).await;
        assert!(guard.is_lost());
        let waiting = options().with_wait(Duration::from_secs(1));
        locks
            .acquire("job", &waiting)
            .await
            .unwrap()
            .release()
            .await
            .unwrap();

        let text = written.text();
        for span in ["lock try", "lock renew", "lock acquire", "lock release"] {
            assert!(text.contains(span), "no `{span}` span in:\n{text}");
        }
        assert!(text.contains("lock=app:job"), "{text}");
        assert!(text.contains("fence=1"), "{text}");
        assert!(text.contains("lock lost"), "{text}");
        assert!(
            !text.contains(&owner),
            "the owner token was written:\n{text}"
        );
    }
}
