# Architecture

## When to use a lock

A distributed lock makes instances of a service take turns at a named piece of work. Reach for
one only when nothing simpler covers it:

| You want | Use instead of a lock |
| --- | --- |
| A row written once, or a value that only goes up | A unique constraint, or a conditional write (`UPDATE ... WHERE version = $1`) |
| Each job done once, by whoever is free | A queue with acknowledgements |
| A cache refilled once when a key goes cold | sisa-caching's `get_or_set`, which already single-flights per key in one process; `LockedCache` does across instances, for a few expensive keys |
| One instance doing a recurring job | A lock, or leader election (`run_as_leader`) |
| A critical section around writes to one database | A transaction, or that database's own lock (`postgres::xact_lock`) |

### Efficiency or correctness

Every lock with a lease has the same gap: a holder can be paused past its TTL, by a long GC, a
blocked runtime thread or a network split, while another holder takes over. For a while both
believe they hold the lock.

- An **efficiency lock** saves work: a second holder repeats a job, which costs time but breaks
  nothing. A Redis-family backend is fine.
- A **correctness lock** protects data that two holders would corrupt. The lock alone can't do
  that: pass the guard's fence to every write and have the resource reject a lower fence than it
  has seen. The fence must survive the backend's failover too, which on Redis it doesn't
  ([ADR-0002](adr/0002-redis-locks-are-for-efficiency.md)).

## Crates

```mermaid
flowchart TD
    facade[sisa-lock] --> redis[sisa-lock-redis]
    facade --> postgres[sisa-lock-postgres]
    redis --> core[sisa-lock-core]
    postgres --> core
```

| Crate | What it holds | Spec |
| --- | --- | --- |
| `sisa-lock` | What a service adds: re-exports, features, `connect` from settings | [facade](specs/facade.md) |
| `sisa-lock-core` | Names, options, settings, guards and their renewal, `LockProvider`, metrics | [core](specs/core.md) |
| `sisa-lock-redis` | The scripts on a Redis-family server, on sisa-caching-redis's connections | [redis](specs/redis.md) |
| `sisa-lock-postgres` | Leases in a table, their cleanup, and advisory locks | [postgres](specs/postgres.md) |
| `sisa-lock-testing` | Servers in Docker and the contract suite every provider runs; not published | [testing](specs/testing.md) |

`sisa-lock-core` holds everything that doesn't depend on the backend: a backend implements three
owner-checked calls (acquire, renew, release) and `Locks` does the rest. So waiting, renewal, loss
detection, metrics and spans behave the same on every backend.

## Guarantees and limits

What every provider promises:

- **One holder per lease.** While a lease is live on the backend, no other acquire of that name
  succeeds.
- **Fences increase.** Each acquire of a name gets a fence higher than every fence an earlier
  acquire of that name got from the same backend state. On Redis, a failover can roll that state
  back; see [Failures](#failures).
- **Loss is reported before the lease ends.** The guard reports `lost()` no later than a tenth of
  the TTL before the lease ends on the backend, counted from when the last successful call was
  sent. `lost()` and `is_lost()` also compare the lease with the clock when called, so a holder
  that was paused past that point finds out on its next check.
- **An acquire that fails or is given up leaves no lock behind.** It is released in the
  background. When the backend can't be reached for the few seconds that takes, the lease runs
  out instead.
- **A released or dropped guard frees its lock** within one backend call, unless it was lost first.
  An acquire or a release waits at most 5 seconds for the backend's answer. `release` says which:
  `Err(LockError::Lost)` means the work may have overlapped another holder's.
- **The owner token stays secret.** It is in no log, span, metric, error or `Debug` output.

What no provider promises:

- **That a holder still holds the lock while it works.** Only the fence, checked by the
  resource, makes a late write harmless.
- **A cheap lock.** A held lock costs a Tokio task and a renewal every third of its TTL: 1,000 locks
  of 30 seconds are about 100 renewals a second. On PostgreSQL each one is a transaction on the
  service's pool, so leave connections free for them. A leader election or a cache fill that waits
  polls too.
- **Fairness.** Waiters retry every `acquire.poll_ms` (200 ms), give or take half at random;
  none is first in line.
- **Clock safety beyond the margin.** Leases run on the backend's clock and the guard's timers on
  the client's monotonic clock, which on Linux stops while the machine is suspended: after a
  suspend, a guard can trust an ended lease until its next renewal. A process paused longer than
  the margin can still act after its lease ended, which is why fences exist.

## Failures

| Failure | What happens | What the holder sees | What it must do |
| --- | --- | --- | --- |
| The holder is paused past its TTL (GC, blocked thread, VM pause) | The lease runs out on the backend, and another holder can take the lock with a higher fence | `is_lost()` is true and `lost()` completes at its next check, if the pause covered the margin; a write may already have gone out | Stop. Writes it sends late carry the old fence, which the resource rejects |
| The backend can't be reached during renewal | Each failed renewal is retried every third of the period, until the margin | `lost()` completes a tenth of the TTL before the lease ends; `release` returns `Lost` | Stop before the lease ends; take the lock again once the backend is back |
| The backend answers, but no longer has the holder (deleted key, expired lease, flushed server) | The renewal is refused | `lost()` completes at that renewal | Stop |
| Redis primary fails over before the lock key reached the replica | The new primary has no lease, and a second acquire succeeds; its fence may be no higher than the first's if the fence key hadn't replicated either | The first holder's renewal is refused once it reaches the new primary, and `lost()` completes; until then both hold it | For efficiency locks, nothing more. For correctness, use a backend whose fence survives failover |
| Redis primary fails over after both keys replicated | The new primary has the lease | Renewals carry on there; nothing to see | Nothing |
| The holder's process crashes | Nothing releases the lease | Nothing: the process is gone | Nothing; the lease runs out after its TTL and the next acquire gets a higher fence |
| The runtime that acquired the lock shuts down, or the renewal task panics | Nothing renews the lease | `lost()` completes at once | Stop |
| The server evicts the lock key under memory pressure | A second acquire succeeds; when the fence key went too, its fence starts again at 1 | The renewal is refused, and `lost()` completes; until then both hold it | Run the locks on a server with `maxmemory-policy noeviction` |
| `release` fails on a backend error | The lease stays until its TTL | `release` returns `LockError::Backend`; a dropped guard logs a warning | Nothing; the lease runs out |

## Rules that hold the design together

- Every acquire goes through `Locks`: a backend implements only the three owner-checked calls in
  one atomic step each, and never retries a call that may have run. A connection may send one
  twice, as redis-rs's cluster connection does, so an acquire by the owner that already holds the
  lock succeeds.
- Renew and release act only while the owner still matches, on the server, in the same step as
  the check.
- Lease timers use Tokio's clock (`tokio::time::Instant`), never `SystemTime` or
  `std::time::Instant`, so tests can pause time; `clippy.toml` bans the others.
- The owner token is never logged, put in an error or shown by `Debug`; `Owner` redacts itself.
- Lock names in metrics are a cardinality bug: they go in spans, never in metric attributes.
- A new backend runs the whole contract suite from `sisa-lock-testing` before it ships.
