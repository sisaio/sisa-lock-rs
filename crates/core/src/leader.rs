use crate::{CancellationToken, LockError, LockGuard, LockOptions, LockProvider};
use std::time::Duration;
use tokio::time::{Instant, sleep};

// Records aborted terms too, including when the caller drops the election future.
struct Term<'a>(&'a LockGuard, Instant);
impl Drop for Term<'_> {
    fn drop(&mut self) {
        self.0.metrics.end_term(self.1.elapsed());
    }
}

/// Campaign until dropped, retrying after contention, task completion or backend loss.
/// Each task gets its term's fence and cancellation token. On loss it gets one poll to
/// observe cancellation before being dropped. Keep work inside the future and fence writes.
/// Blocking code and detached tasks cannot be stopped by dropping a Rust future.
pub async fn run_as_leader<F, Fut>(
    provider: &dyn LockProvider,
    name: &str,
    options: &LockOptions,
    mut task: F,
) -> Result<(), LockError>
where
    F: FnMut(u64, CancellationToken) -> Fut,
    Fut: Future<Output = ()>,
{
    options.renewal()?;
    let pause = (options.ttl / 10).clamp(Duration::from_millis(1), Duration::from_millis(200));
    loop {
        match provider.acquire(name, options).await {
            Ok(guard) => {
                run_term(&guard, &mut task).await;
                if let Err(error) = guard.release().await {
                    tracing::warn!(lock=name,%error,"leader release failed");
                }
            }
            Err(LockError::NotAcquired { .. }) => {}
            Err(error @ LockError::Backend(_)) => {
                tracing::warn!(lock=name,%error,"leader election failed")
            }
            Err(error) => return Err(error),
        }
        sleep(pause).await;
    }
}

async fn run_term<F, Fut>(guard: &LockGuard, task: &mut F)
where
    F: FnMut(u64, CancellationToken) -> Fut,
    Fut: Future<Output = ()>,
{
    if guard.is_lost() {
        return;
    }
    let _term = Term(guard, Instant::now());
    let stop = CancellationToken::new();
    let _cancel = stop.clone().drop_guard();
    let mut work = std::pin::pin!(task(guard.fence(), stop.clone()));
    tokio::select! {
        biased;
        () = guard.lost() => stop.cancel(),
        // The election may resume before the renewal task after a runtime stall.
        completed = std::future::poll_fn(|cx| {
            if guard.is_lost() {
                return std::task::Poll::Ready(false);
            }
            work.as_mut().poll(cx).map(|()| true)
        }) => {
            if completed { return; }
            stop.cancel();
        }
    }
    tokio::select! {
        biased;
        () = &mut work => {},
        () = std::future::ready(()) => {
            tracing::warn!(lock = %guard.name(), fence = guard.fence(), "leader task ignored cancellation and was dropped");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn stalled_election_checks_expiry_before_resuming_work() {
    use crate::{Locks, testing::MemoryBackend};
    use std::task::{Context, Waker};

    let locks = Locks::new("app", MemoryBackend::default()).unwrap();
    let ttl = Duration::from_secs(10);
    let guard = locks
        .acquire("job", &LockOptions::lease(ttl))
        .await
        .unwrap();
    let mut task = |_, stop: CancellationToken| async move {
        tokio::task::yield_now().await;
        assert!(stop.is_cancelled());
    };
    let mut term = std::pin::pin!(run_term(&guard, &mut task));
    let mut context = Context::from_waker(Waker::noop());
    assert!(term.as_mut().poll(&mut context).is_pending());
    // Move time without allowing the renewal task to run first.
    let _ = std::pin::pin!(tokio::time::advance(ttl))
        .as_mut()
        .poll(&mut context);
    assert!(term.as_mut().poll(&mut context).is_ready());
}
