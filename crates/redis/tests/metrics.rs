//! What the Redis locks record, through a global meter provider this binary installs before it
//! builds any locks: a test binary of its own, since the provider is global.

#![expect(clippy::unwrap_used, reason = "tests unwrap: a failure should panic")]

use std::time::Duration;

use opentelemetry::{KeyValue, global};
use opentelemetry_sdk::metrics::{
    InMemoryMetricExporter, PeriodicReader, SdkMeterProvider,
    data::{AggregatedMetrics, MetricData},
};
use sisa_lock_core::{LockOptions, LockProvider, backend::Owner};
use sisa_lock_redis::RedisLocks;
use sisa_lock_testing::Redis;

/// The sum of the counter `name` over every series with `attributes` among its own.
fn counted(exporter: &InMemoryMetricExporter, name: &str, attributes: &[KeyValue]) -> u64 {
    exporter
        .get_finished_metrics()
        .unwrap()
        .iter()
        .flat_map(|resource| resource.scope_metrics())
        .flat_map(|scope| scope.metrics())
        .filter(|metric| metric.name() == name)
        .filter_map(|metric| match metric.data() {
            AggregatedMetrics::U64(MetricData::Sum(sum)) => Some(
                sum.data_points()
                    .filter(|point| {
                        let found: Vec<_> = point.attributes().collect();
                        attributes.iter().all(|kv| found.contains(&kv))
                    })
                    .map(|point| point.value())
                    .sum::<u64>(),
            ),
            _ => None,
        })
        .last()
        .unwrap_or_default()
}

#[tokio::test]
async fn the_redis_locks_record_under_their_provider_and_namespace() {
    let exporter = InMemoryMetricExporter::default();
    let provider = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(exporter.clone()).build())
        .build();
    global::set_meter_provider(provider.clone());

    let redis = Redis::start().await;
    let namespace = format!("test-{}", Owner::new().as_str());
    let locks = RedisLocks::connect(&namespace, redis.url()).await.unwrap();
    let options = LockOptions::lease(Duration::from_secs(10));

    let guard = locks.try_acquire("job", &options).await.unwrap().unwrap();
    assert!(locks.try_acquire("job", &options).await.unwrap().is_none());
    guard.release().await.unwrap();
    provider.force_flush().unwrap();

    let attributes = [
        KeyValue::new("provider", "redis"),
        KeyValue::new("namespace", namespace),
    ];
    assert_eq!(counted(&exporter, "sisa.lock.acquired", &attributes), 1);
    assert_eq!(counted(&exporter, "sisa.lock.not_acquired", &attributes), 1);
}
