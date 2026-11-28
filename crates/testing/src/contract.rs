//! The guarantees every provider gives, as checks a backend's tests run on its own setups: one
//! server, a cluster, Sentinel, TLS.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use sisa_lock_core::{LockError, LockOptions, LockProvider};
use tokio::time::{Instant, sleep, timeout};

/// Holders that take the lock at once, and how many times each takes it.
const HOLDERS: usize = 20;
const ROUNDS: usize = 3;

/// Waits for `guard` to report its lock lost, and fails the test after `limit`.
pub async fn lost_within(guard: &sisa_lock_core::LockGuard, limit: Duration) {
    timeout(limit, guard.lost())
        .await
        .expect("the lock was never reported lost");
}

/// Twenty holders spread over `providers`, each with its own connection as separate processes
/// would have, take the lock `name` three times each. Never two hold it at once, and each holder
/// sees a fence higher than every holder before it.
pub async fn holders_take_turns<P: LockProvider>(providers: Vec<Arc<P>>, name: &str) {
    let holding = Arc::new(AtomicUsize::new(0));
    let last_fence = Arc::new(AtomicU64::new(0));
    let options = LockOptions::lease(Duration::from_secs(10)).with_wait(Duration::from_secs(60));
    let mut tasks = Vec::new();

    for holder in 0..HOLDERS {
        let provider = Arc::clone(&providers[holder % providers.len()]);
        let (holding, last_fence) = (Arc::clone(&holding), Arc::clone(&last_fence));
        let (name, options) = (name.to_owned(), options.clone());

        tasks.push(tokio::spawn(async move {
            for _ in 0..ROUNDS {
                let guard = provider.acquire(&name, &options).await.unwrap();

                assert_eq!(
                    holding.fetch_add(1, Ordering::SeqCst),
                    0,
                    "two holders at once"
                );
                let previous = last_fence.swap(guard.fence(), Ordering::SeqCst);
                assert!(
                    guard.fence() > previous,
                    "fence {} after {previous}",
                    guard.fence()
                );
                sleep(Duration::from_millis(2)).await;
                holding.fetch_sub(1, Ordering::SeqCst);

                guard.release().await.unwrap();
            }
        }));
    }

    for task in tasks {
        task.await.unwrap();
    }
    let turns = u64::try_from(HOLDERS * ROUNDS).unwrap();
    assert!(last_fence.load(Ordering::SeqCst) >= turns);
}

/// A lease that isn't renewed runs out on the server, the next holder takes over with a higher
/// fence, and the old holder's release says it lost the lock.
pub async fn a_takeover_gets_a_higher_fence(provider: &impl LockProvider, name: &str) {
    let expiring = LockOptions::lease(Duration::from_millis(300)).without_renewal();
    let first = provider
        .try_acquire(name, &expiring)
        .await
        .unwrap()
        .unwrap();

    lost_within(&first, Duration::from_secs(5)).await;
    let options = LockOptions::lease(Duration::from_secs(10)).with_wait(Duration::from_secs(5));
    let second = provider.acquire(name, &options).await.unwrap();

    assert!(second.fence() > first.fence());
    assert!(matches!(first.release().await, Err(LockError::Lost { .. })));
    second.release().await.unwrap();
}

/// A dropped guard frees its lock within a renewal period, without `release`.
pub async fn a_dropped_guard_frees_the_lock(provider: &impl LockProvider, name: &str) {
    let options = LockOptions::lease(Duration::from_secs(3));
    drop(provider.try_acquire(name, &options).await.unwrap().unwrap());

    let waiting = options.clone().with_wait(Duration::from_secs(1));
    let started = Instant::now();
    let next = provider.acquire(name, &waiting).await.unwrap();

    assert!(started.elapsed() < Duration::from_secs(1));
    next.release().await.unwrap();
}

/// A holder whose backend stops answering, through `freeze`, is told before its lease ends, and
/// once `thaw` brings the backend back, another holder gets a higher fence.
pub async fn a_frozen_backend_reports_the_lock_lost<P: LockProvider>(
    provider: &P,
    name: &str,
    freeze: impl AsyncFnOnce(),
    thaw: impl AsyncFnOnce(),
) {
    let ttl = Duration::from_millis(1_500);
    let started = Instant::now();
    let guard = provider
        .try_acquire(name, &LockOptions::lease(ttl))
        .await
        .unwrap()
        .unwrap();

    freeze().await;
    lost_within(&guard, Duration::from_secs(5)).await;
    let lost_after = started.elapsed();
    thaw().await;

    assert!(lost_after < ttl, "lost after {lost_after:?}");
    let options = LockOptions::lease(Duration::from_secs(10)).with_wait(Duration::from_secs(10));
    let next = provider.acquire(name, &options).await.unwrap();
    assert!(next.fence() > guard.fence());
    next.release().await.unwrap();
}
