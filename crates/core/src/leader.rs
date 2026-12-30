//! Leader election: one instance at a time runs a task, for as long as it holds a lock.

use std::{
    future::{poll_fn, ready},
    pin::pin,
    task::Poll,
    time::Duration,
};

use tokio::time::{Instant, sleep};
use tokio_util::sync::CancellationToken;

use crate::{LockError, LockGuard, LockOptions, LockProvider};

/// A term as the leader. Records its end when dropped, so also when the caller drops the
/// election's future.
struct Term<'a> {
    guard: &'a LockGuard,
    started: Instant,
}

// Counts the handover and how long the term lasted.
impl Drop for Term<'_> {
    fn drop(&mut self) {
        self.guard.metrics.end_term(self.started.elapsed());
    }
}

/// Campaigns for the lock until dropped, and runs `task` each time this instance holds it. It
/// tries again after contention, after the task ends and when the backend fails.
///
/// The task gets its term's fence and a cancellation token. When the lease is lost, the token is
/// cancelled and the task is polled once more to see it, then dropped. Keep the work inside the
/// future, and pass the fence to the writes it protects: dropping a future doesn't stop blocking
/// code or a detached task.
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
    // Whether the backend's failures going on have logged their warning. A backend that is down
    // fails several tries a second.
    let mut failing = false;

    loop {
        match provider.acquire(name, options).await {
            Ok(guard) => {
                failing = false;
                run_term(&guard, &mut task).await;

                if let Err(error) = guard.release().await {
                    tracing::warn!(lock = name, %error, "the leader's lock wasn't released");
                }
            }
            Err(LockError::NotAcquired { .. }) => failing = false,
            Err(error @ LockError::Backend(_)) => {
                if !failing {
                    tracing::warn!(lock = name, %error, "the leader election failed; it keeps trying");
                }

                failing = true;
            }
            Err(error) => return Err(error),
        }

        sleep(pause).await;
    }
}

/// Runs the task until it ends or the lease is lost.
async fn run_term<F, Fut>(guard: &LockGuard, task: &mut F)
where
    F: FnMut(u64, CancellationToken) -> Fut,
    Fut: Future<Output = ()>,
{
    if guard.is_lost() {
        return;
    }

    let _term = Term {
        guard,
        started: Instant::now(),
    };
    let stop = CancellationToken::new();
    let _cancel = stop.clone().drop_guard();
    let mut work = pin!(task(guard.fence(), stop.clone()));

    tokio::select! {
        biased;
        () = guard.lost() => stop.cancel(),
        // After a stall of the runtime, the task may be polled before the renewal task has seen
        // that the lease ran out, so each poll checks it.
        completed = poll_fn(|context| {
            if guard.is_lost() {
                return Poll::Ready(false);
            }

            work.as_mut().poll(context).map(|()| true)
        }) => {
            if completed {
                return;
            }

            stop.cancel();
        }
    }

    tokio::select! {
        biased;
        () = &mut work => {},
        () = ready(()) => {
            tracing::warn!(lock = %guard.name(), fence = guard.fence(), "the leader's task ignored its cancellation and was dropped");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::task::{Context, Waker};

    use super::*;
    use crate::{Locks, testing::MemoryBackend};

    #[tokio::test(start_paused = true)]
    async fn a_stalled_election_checks_the_lease_before_it_resumes_the_task() {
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
        let mut term = pin!(run_term(&guard, &mut task));
        let mut context = Context::from_waker(Waker::noop());
        assert!(term.as_mut().poll(&mut context).is_pending());

        // Moves time without letting the renewal task run first.
        let _ = pin!(tokio::time::advance(ttl)).as_mut().poll(&mut context);

        assert!(term.as_mut().poll(&mut context).is_ready());
    }
}
