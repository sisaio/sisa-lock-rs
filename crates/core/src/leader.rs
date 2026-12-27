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
        () = &mut work => return,
    }
    tokio::select! {
        biased;
        () = &mut work => {},
        () = std::future::ready(()) => {
            tracing::warn!(lock = %guard.name(), fence = guard.fence(), "leader task ignored cancellation and was dropped");
        }
    }
}
