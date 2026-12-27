//! The guard an acquire returns, and the task that renews its lease while it is held.

use std::{
    fmt,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use tokio::{
    sync::oneshot,
    time::{Instant, sleep_until, timeout, timeout_at},
};
use tokio_util::sync::{CancellationToken, WaitForCancellationFuture};
use tracing::Instrument;

use crate::{
    backend::{CALL_TIMEOUT, LockBackend, Owner},
    error::LockError,
    metrics::{LostReason, Metrics, Operation},
    name::LockName,
};

/// What `release` sends the renewal task: where to send the outcome.
type ReleaseRequest = oneshot::Sender<Result<(), LockError>>;

/// Until when the holder may trust its lease, shared by the guard and its renewal task. The guard
/// compares it with the clock itself, so a holder that was paused past it finds out even when the
/// task hasn't run yet.
#[derive(Clone)]
struct Validity {
    /// Cancelled once the lease may have ended, and never renewed after that.
    lost: CancellationToken,
    until: Arc<Mutex<Instant>>,
}

impl Validity {
    fn new(until: Instant) -> Self {
        Self {
            lost: CancellationToken::new(),
            until: Arc::new(Mutex::new(until)),
        }
    }

    /// Whether the lease may have ended. Reports it lost when the clock says so first.
    fn is_over(&self) -> bool {
        // Held until the token is cancelled, so `extend` can't renew a lease reported lost.
        let until = self.until.lock().unwrap_or_else(PoisonError::into_inner);
        if Instant::now() >= *until {
            self.lost.cancel();
        }

        self.lost.is_cancelled()
    }

    /// Moves the end to `until`. `false` when the lease was over already.
    fn extend(&self, until: Instant) -> bool {
        let mut current = self.until.lock().unwrap_or_else(PoisonError::into_inner);
        if self.lost.is_cancelled() || Instant::now() >= *current {
            return false;
        }

        *current = until;
        true
    }
}

/// One held lease, as the renewal task keeps it.
pub(crate) struct Lease<B> {
    pub(crate) backend: Arc<B>,
    pub(crate) metrics: Arc<Metrics>,
    pub(crate) name: LockName,
    pub(crate) fence: u64,
    pub(crate) owner: Owner,
    pub(crate) ttl: Duration,
    /// How often to renew; `None` lets the lease run out.
    pub(crate) renew_every: Option<Duration>,
    /// How long before the lease ends on the server to report it lost.
    pub(crate) margin: Duration,
    /// When the acquire that took the lease was sent: the server's TTL started after it.
    pub(crate) acquired_at: Instant,
}

impl<B: LockBackend> Lease<B> {
    /// Renews the lease until the guard is released or dropped, and cancels `lost` when the
    /// backend refuses a renewal or can't renew it before the margin. Then waits for the guard to
    /// go, and releases the lease unless it was lost.
    async fn hold(self, validity: Validity, mut stop: oneshot::Receiver<ReleaseRequest>) {
        // Counted from when each successful call was sent, so the guard never thinks it holds the
        // lease longer than the server does.
        let mut lost_at = self.lost_at(self.acquired_at);
        let mut next_renewal = self.renew_every.map(|every| self.acquired_at + every);

        loop {
            let wake = next_renewal.map_or(lost_at, |renewal| renewal.min(lost_at));

            tokio::select! {
                biased;
                request = &mut stop => return self.release(&validity, request.ok()).await,
                () = sleep_until(wake) => {}
            }

            if validity.is_over() {
                let reason = self.ran_out();
                tracing::warn!(lock = %self.name, fence = self.fence, "lock lost: its lease ran out before a renewal");
                return self.lose(&validity, stop, reason).await;
            }

            let Some(every) = self.renew_every else {
                continue;
            };
            let sent = Instant::now();

            let renewal = timeout_at(
                lost_at,
                self.backend
                    .renew(&self.name, &self.owner, self.ttl)
                    .instrument(
                        tracing::debug_span!("lock renew", lock = %self.name, fence = self.fence),
                    ),
            );
            let renewed = tokio::select! {
                biased;
                // The release doesn't wait for a renewal that hangs. If that renewal still runs
                // on the server, it finds the owner gone and changes nothing.
                request = &mut stop => return self.release(&validity, request.ok()).await,
                renewed = renewal => renewed,
            };

            match renewed {
                Ok(Ok(true)) if validity.extend(self.lost_at(sent)) => {
                    lost_at = self.lost_at(sent);
                    next_renewal = Some(sent + every);
                }
                Ok(Ok(false)) => {
                    tracing::warn!(lock = %self.name, fence = self.fence, "lock lost: the backend refused a renewal");
                    return self.lose(&validity, stop, LostReason::Refused).await;
                }
                // Tried again soon, until the margin: the lease still holds on the server.
                Ok(Err(error)) => {
                    self.metrics.error(Operation::Renew);
                    tracing::warn!(lock = %self.name, fence = self.fence, error = %error, "a lock renewal failed");
                    next_renewal = Some(Instant::now() + every / 3);
                }
                // No answer, or one that came too late.
                Ok(Ok(true)) | Err(_) => {
                    tracing::warn!(lock = %self.name, fence = self.fence, "lock lost: the backend didn't renew it in time");
                    return self.lose(&validity, stop, LostReason::Timeout).await;
                }
            }
        }
    }

    /// When to report a lease lost that was taken or renewed by a call sent at `sent`.
    fn lost_at(&self, sent: Instant) -> Instant {
        sent + self.ttl - self.margin
    }

    /// Reports the lease lost, then answers `release` with [`LockError::Lost`]. Nothing is sent
    /// to the backend: another holder may have the lock by now.
    async fn lose(
        self,
        validity: &Validity,
        stop: oneshot::Receiver<ReleaseRequest>,
        reason: LostReason,
    ) {
        self.metrics.lost(reason);
        validity.lost.cancel();

        if let Ok(reply) = stop.await {
            let _ = reply.send(Err(self.lost_error()));
        }
    }

    /// Releases the lease. `reply` is where `release` waits for the outcome; without it the guard
    /// was dropped, so a failure is only logged.
    async fn release(self, validity: &Validity, reply: Option<ReleaseRequest>) {
        // A queued release can win the biased select after a runtime stall.
        // Check the clock even if the holder never polled lost().
        let overdue = validity.is_over();
        let released = timeout(
            CALL_TIMEOUT,
            self.backend.release(&self.name, &self.owner).instrument(
                tracing::debug_span!("lock release", lock = %self.name, fence = self.fence),
            ),
        )
        .await
        .unwrap_or_else(|_elapsed| Err(LockError::no_answer("release")));
        let outcome = match released {
            // A matching token lets us clean up safely, even when the
            // holder can no longer rely on the lease. Always report loss.
            result if overdue => {
                self.metrics.lost(self.ran_out());
                if let Err(error) = result {
                    self.metrics.error(Operation::Release);
                    tracing::warn!(lock = %self.name, fence = self.fence, %error, "late lease cleanup failed");
                }
                Err(self.lost_error())
            }
            Ok(true) => Ok(()),
            // The lease ran out on the server before the task noticed: lost, though no renewal
            // said so.
            Ok(false) => {
                self.metrics.lost(LostReason::Refused);
                Err(self.lost_error())
            }
            Err(error) => {
                self.metrics.error(Operation::Release);
                Err(error)
            }
        };

        match reply {
            Some(reply) => {
                let _ = reply.send(outcome);
            }
            None => match outcome {
                Ok(()) => {}
                Err(LockError::Lost { .. }) => {
                    tracing::warn!(lock = %self.name, fence = self.fence, "lock lost: a dropped lock's lease was over before its release");
                }
                Err(error) => {
                    tracing::warn!(lock = %self.name, fence = self.fence, error = %error, "a dropped lock's release failed; its lease runs out instead");
                }
            },
        }
    }

    /// Why a lease that reached its margin was lost.
    fn ran_out(&self) -> LostReason {
        if self.renew_every.is_some() {
            LostReason::Timeout
        } else {
            LostReason::Expired
        }
    }

    fn lost_error(&self) -> LockError {
        LockError::Lost {
            name: self.name.to_string(),
        }
    }
}

/// A held lock. While it lives, a task renews the lease; [`lost`](Self::lost) completes when the
/// lease may have ended, and the holder must then stop. [`release`](Self::release) ends the lease
/// and says whether it was still held; dropping the guard releases it in the background.
///
/// Pass [`fence`](Self::fence) to every write the lock protects, and have the resource reject a
/// fence lower than the highest it has seen: a holder paused past its lease then can't overwrite
/// the next holder's work.
///
/// ```no_run
/// # async fn example(locks: &impl sisa_lock_core::LockProvider) -> Result<(), sisa_lock_core::LockError> {
/// # async fn reindex(_fence: u64) {}
/// use std::time::Duration;
/// use sisa_lock_core::LockOptions;
///
/// let guard = locks.acquire("search-reindex", &LockOptions::lease(Duration::from_secs(30))).await?;
/// tokio::select! {
///     () = reindex(guard.fence()) => {}
///     () = guard.lost() => tracing::warn!("lost the lock, stopping the reindex"),
/// }
/// guard.release().await?;
/// # Ok(())
/// # }
/// ```
#[must_use = "dropping the guard releases the lock at once"]
pub struct LockGuard {
    pub(crate) metrics: Arc<Metrics>,
    name: LockName,
    fence: u64,
    validity: Validity,
    /// Taken by `release`; dropped with the guard otherwise, which tells the task to release.
    stop: Option<oneshot::Sender<ReleaseRequest>>,
}

impl LockGuard {
    /// Starts the renewal task for `lease` and returns its guard.
    pub(crate) fn hold<B: LockBackend>(lease: Lease<B>) -> Self {
        let metrics = lease.metrics.clone();
        let name = lease.name.clone();
        let fence = lease.fence;
        let validity = Validity::new(lease.lost_at(lease.acquired_at));
        let (stop, stopped) = oneshot::channel();

        // Reports the lock lost however the task ends, a panic or the runtime's shutdown included:
        // nothing renews the lease after it. Made here, so it works for a task that never ran.
        let task_ended = validity.lost.clone().drop_guard();
        let held = lease.hold(validity.clone(), stopped);
        tokio::spawn(async move {
            let _task_ended = task_ended;
            held.await;
        });
        Self {
            metrics,
            name,
            fence,
            validity,
            stop: Some(stop),
        }
    }

    /// The lock's full name, with its namespace.
    pub fn name(&self) -> &LockName {
        &self.name
    }

    /// The fencing token: higher than the fence of every earlier holder of this lock.
    pub fn fence(&self) -> u64 {
        self.fence
    }

    /// Completes when the lease may have ended: a renewal was refused, or the backend didn't
    /// renew it before a tenth of the TTL was left. Already complete once that happened, also
    /// when the holder was paused past that point. Also completes when nothing can renew the lease
    /// any more, because the runtime that acquired it shut down.
    pub fn lost(&self) -> WaitForCancellationFuture<'_> {
        self.validity.is_over();
        self.validity.lost.cancelled()
    }

    /// Whether [`lost`](Self::lost) has completed. It compares the lease with the clock, so it is
    /// right even just after a pause; check it before a step that must not run without the lock.
    pub fn is_lost(&self) -> bool {
        self.validity.is_over()
    }

    /// Stops renewing and ends the lease. [`LockError::Lost`] when it was lost first, so the work
    /// done under it may have overlapped another holder's. [`LockError::Backend`] when the backend
    /// fails or doesn't answer within 5 seconds; the lease then runs out by itself.
    pub async fn release(mut self) -> Result<(), LockError> {
        let lost = || LockError::Lost {
            name: self.name.to_string(),
        };
        let (reply, outcome) = oneshot::channel();

        // The task outlives its guard until it answers, unless the runtime shut down.
        let Some(stop) = self.stop.take() else {
            return Err(lost());
        };
        if stop.send(reply).is_err() {
            return Err(lost());
        }

        outcome.await.unwrap_or_else(|_closed| Err(lost()))
    }
}

// The name, the fence and whether the lease was lost; never the owner token.
impl fmt::Debug for LockGuard {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LockGuard")
            .field("name", &self.name)
            .field("fence", &self.fence)
            .field("lost", &self.is_lost())
            .finish()
    }
}
