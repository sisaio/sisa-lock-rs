# Lock review against main at 3594c23

The main correctness risk was disagreement between the backend clock, Tokio timers and the
moment a holder observes a result. The changes keep lease decisions in the shared core and
leave atomic ownership checks to the backend.

## Correctness findings

| Severity | Finding | Change and evidence |
| --- | --- | --- |
| High | A ready acquisition reply could win against a timeout after a runtime stall. | [The provider](../crates/core/src/provider.rs) checks the clock again before publishing a guard. A paused-clock test resumes with both futures ready. |
| High | The biased release branch could run after the safety margin and report success while the server still held the lease. | [The guard](../crates/core/src/guard.rs) now checks validity before sending a release. The regression test advances to the margin and checks that owner-checked cleanup frees the lease while the caller receives `Lost`. |
| High | Redis rounded fractional milliseconds down. A 1.9 ms lease could expire after 1 ms while the guard trusted it for 1.71 ms. | [Redis TTL conversion](../crates/redis/src/backend.rs) rounds up. Scheduling jitter still makes very short leases unsuitable for networked work. |
| High | Lua can round the result of INCR above 2^53 and repeat a fence. | The acquire script reads the exact decimal string at that threshold. A [real Redis test](../crates/redis/tests/it/locks.rs) starts at 2^53 and requires the next integer. |
| High | Concurrent inserts can allocate PostgreSQL sequence values in a different order from ownership. | [The PostgreSQL backend](../crates/postgres/src/lib.rs) serializes allocation by name. Twenty contenders across three pools take 60 turns and check every fence. |
| High | PgBouncer could move an unnamed statement between prepare and bind. This produced SQLSTATE 26000 during release. | Renew and release each use an explicit transaction. The [same contracts](../crates/postgres/tests/provider.rs) run with and without transaction pooling. |

## Complexity and cost

- Name validation and Redis key construction take linear time in the full name, bounded at
  512 bytes. Joining valid parts requires one length check. Redis now builds the tagged key
  once and derives the fence key from it.
- The cancellation handler borrows the owner, name and backend on the normal acquire path.
  Only an abandoned request copies them for asynchronous cleanup. Failed requests can still
  trigger up to three release attempts. During an outage, bound caller concurrency.
- Each live guard has a Tokio task and one renewal per third of the TTL by default. With
  1,000 continuously held 30-second leases that implies roughly 100 renewals per second,
  before retries. PostgreSQL also pays for transaction boundaries. Leave pool capacity for
  renewals when the protected work uses the same pool.
- A cache hit uses one read. The cold-key test ran a 150 ms loader once across three stores
  with 20 callers each. Contention polling costs up to about 20 lock attempts per second per
  waiting store and key. Healthy contention has no overall timeout. Set a request deadline
  if the loader can hang. Cache locks retain a fence per distinct hashed key.
- Cleanup indexes expiry to find stale rows. Sweeping a large backlog still writes one delete
  per row in a single statement. Monitor deleted rows and database write volume.
- These are operation counts and functional stress checks. Production throughput and tail
  latency depend on network delay, pool sizing, contention and the loader.

## Issue coverage and limits

| Issues | Implementation | Operational limit |
| --- | --- | --- |
| #13–16 | [PostgreSQL leases, advisory helpers and cleanup](../crates/postgres/src/lib.rs), [schema](formats.md#postgresql), direct and pooled tests | Apply the migration separately. Session locks need a dedicated connection. Configure PgBouncer mode explicitly. |
| #17 | [Leader loop](../crates/core/src/leader.rs) and [handover tests](../crates/sisa-lock/tests/helpers.rs) | Stopping the future drops cooperative work. Detached tasks and blocking calls need their own shutdown. Protected writes must check the fence. |
| #18 | [Shared fills](../crates/sisa-lock/src/cache.rs) and [placement decision](adr/0006-locked-cache.md) | Redis outages allow duplicate loads. |
| #19 | [Readiness](../crates/sisa-lock/src/lib.rs) checks PING or SELECT 1 with the probe timeout | Connectivity alone cannot prove write privileges or migration state. |

The macOS test host could reach published ports but timed out on the container bridge IP even
when Redis answered PING inside the container. The ten Cluster and Sentinel cases require
verification on a host with bridge routing. The full Linux CI suite still includes them.
