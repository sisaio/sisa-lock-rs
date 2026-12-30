# Crate: sisa-lock-core

Status: **Implemented** in 0.1.0 · Published: yes · Label: `area:core` · Commit scope: `core`

## Purpose

Everything about a lock that doesn't depend on where it lives: names, options and settings, the
`LockProvider` contract, the guard and the task that renews its lease, waiting, loss detection,
metrics and spans. A backend crate implements three owner-checked calls on its server and wraps
`Locks` in its provider. This crate talks to no server.

## Public contract

| Item | For |
| --- | --- |
| `LockProvider` | `try_acquire(name, &options)` and `acquire(name, &options)`, and `options()`, what the settings give; object-safe and sealed; code takes `&dyn LockProvider` |
| `LockProvider::ping()` | Check backend connectivity without taking a lease |
| `run_as_leader`, `CancellationToken` | Run work with a fence and cancellation token for each term |
| `LockGuard` | A held lock: `name()`, `fence()`, `lost()`, `is_lost()`, `release()`; dropping it releases in the background |
| `LockOptions` | One acquire: `ttl`, `wait`, `renew`, `renew_every`; `lease(ttl)`, `with_wait`, `without_renewal` |
| `LockSettings`, `AcquireSettings`, `ProviderKind` | The `[lock]` config section, with serde and `deny_unknown_fields` |
| `LockName`, `MAX_NAME_LEN` | A checked `{namespace}:{name}` |
| `LockError` | Every error a provider returns |
| `Locks<B>` | The provider on a `LockBackend`, which the backend crates wrap |
| `metrics` | The docs of the metrics; the instruments are internal |

Hidden, for the backend crates only: `backend::{LockBackend, Owner}` and `sealed::Sealed`.

```rust
pub trait LockBackend: Send + Sync + 'static {
    const PROVIDER: &'static str;
    fn ping(&self) -> impl Future<Output = Result<(), LockError>> + Send;
    fn acquire(&self, name: &LockName, owner: &Owner, ttl: Duration) -> impl Future<Output = Result<Option<u64>, LockError>> + Send;
    fn renew(&self, name: &LockName, owner: &Owner, ttl: Duration) -> impl Future<Output = Result<bool, LockError>> + Send;
    fn release(&self, name: &LockName, owner: &Owner) -> impl Future<Output = Result<bool, LockError>> + Send;
}
```

## Behaviour

The caller sets the timeout for `ping`. A backend that inherits the default implementation
returns a backend error indicating that readiness is unsupported.

`run_as_leader` retries on contention, backend failures and task completion. Before polling
work it checks the lease deadline. On loss it cancels the term token, gives work one poll
to observe cancellation, then drops pending work. Dropping the election future stops retries
and drops the current task and guard. Fence every protected write, including work that may
outlive its task.

**Settings.** `default_ttl_ms` 30 000, `renew_every_ms` none (a third of the TTL),
`acquire.wait_ms` 0 (try once), `acquire.poll_ms` 200. `check` refuses a zero TTL or poll, any
duration over a day (`MAX_DURATION`), and a renewal period that doesn't leave the margin.

**Acquire.** `try_acquire` makes a new `Owner` and calls the backend once. `acquire` tries, then
sleeps between half and one and a half polls, at random, until it gets the lock or its wait runs
out, with one last try at the deadline; then `NotAcquired`. A backend error ends the wait at once,
so a caller can go on without the lock. One try waits at most 5 seconds for its answer, or until its
lease would be reported lost if that is sooner. A try whose caller gave up, or that failed, may
still have taken the lock, so its owner is released in the background, up to three times over four
seconds.

**Renewal.** Each guard has a task. Every period (a third of the TTL by default) it renews; each
renewal's deadline is the lease's end minus the margin, a tenth of the TTL, counted from when the
last successful call was sent. On `Ok(true)` the lease is extended; on `Ok(false)` it is lost; on an
error it retries every third of the period; past the deadline it is lost, also when the answer comes
after it. A lease without renewal is reported lost at its margin.

**Loss.** The guard shares the deadline with its task, and `lost()` and `is_lost()` compare it with
the clock, so they don't depend on the task having run. A task that ends any other way, by a panic
or its runtime's shutdown, reports the lock lost too. The task cancels the guard's token, so
`lost()` completes, logs a warning and counts `sisa.lock.lost` with its reason. It sends nothing
more to the backend: another holder may have the lock by then. `release` then returns `Lost`.

**Release.** `release` asks the task to release and waits up to 5 seconds for the backend's answer.
When a queued release wins the race with the deadline timer after a stall, the task still
attempts owner-checked cleanup. A reply reports `Lost` even when the lease was deleted.
A backend error or timeout returns `Backend` because cleanup could not be confirmed.
It doesn't wait for a renewal in flight. Dropping the guard does the same without waiting, and logs
a failure. Lease timers run on Tokio's clock.

**Telemetry.** The metrics and spans are in [Observability](../observability.md).

## Guarantees and limits

See [Architecture](../architecture.md#guarantees-and-limits). Fences are only as monotonic as the
backend's state; this crate checks nothing about them.

## Errors

| Variant | When |
| --- | --- |
| `InvalidName` | A name or namespace that is empty, too long, or holds whitespace, a control character, `{` or `}` |
| `InvalidSettings` | A setting or option that can't work, naming the field |
| `NotAcquired` | `acquire` waited its whole wait |
| `Lost` | `release` of a lease that was lost first |
| `Backend` | The backend failed or couldn't be reached |

No variant holds an owner token.

## Formats

[Lock names](../formats.md#lock-names).
