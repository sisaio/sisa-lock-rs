# Crate: sisa-lock-postgres

Status: **Implemented** in 0.1.0 · Published: yes · Label: `area:postgres` · Commit scope: `postgres`

## Purpose

Locks safe for correctness when the resource they protect lives in PostgreSQL: leases in a table of
the service's own database, with a fence from a sequence, and helpers for PostgreSQL's own advisory
locks.

## Public contract

| Item | For |
| --- | --- |
| `PgLeaseLocks` | The provider, on the service's own sqlx `PgPool`; works through PgBouncer in transaction pooling |
| `MIGRATOR` | The migration of the `sisa_locks` table and the `sisa_lock_fence` sequence, which the service runs, or copies into its own history |
| `CleanupSettings` | The `[cleanup]` config section: `cron`, five fields in UTC, `0 * * * *` by default. `run(&pool)` sweeps on it until dropped |
| `cleanup_expired(&pool)` | One sweep, and how many rows it deleted |
| `xact_lock(&mut tx, name)`, `try_xact_lock` | `pg_advisory_xact_lock`: released at commit or rollback, no lease, no fence |
| `AdvisorySettings` | `pgbouncer`: whether PgBouncer pools transactions in between, `false` by default. Set it to `true` when it does: session locks are refused then. `try_session_lock(&mut conn, name)` takes `pg_try_advisory_lock` on a direct connection, and each call that returned `true` needs one `session_unlock` |
| `advisory_id(name)` | The advisory lock's number for a name |
| `sqlx` | The crate it is built on, 0.8, re-exported |

## Behaviour

- Each acquire, renew or release is one short transaction, and no statement stays prepared on the
  connection: PgBouncer may move the next statement to another one.
- Acquire first tries `pg_try_advisory_xact_lock` on the name's number, and gives up when another
  acquire of that name has it. Then it inserts the row, or takes it over when it has run out or is
  the same owner's, with the next fence from the sequence.
- The advisory lock keeps the fences in order. `nextval` runs before the insert waits for another
  transaction's row, so without it a slow waiter can take the lock with a lower fence than the
  holder before it: 217 of 2,860 acquires did in a test with 16 clients whose release deletes the
  row, and none of 9,668 with it.
- Renew and release filter on the owner and on a lease that hasn't run out. Every time is the
  database's clock, never the client's.
- The cleanup deletes rows past `expires_at`, one instance at a time: a sweep that finds another one
  running returns at once. One that fails logs a warning and is tried again at the next time. The
  sequence never goes back, so deleting rows never lowers a later fence.
- A name's advisory number is SipHash-2-4 of the full name, so other languages can take the same
  lock; the debug logs show the plain name.
- With `pgbouncer = true`, `try_session_lock` refuses: transaction pooling would land the session
  lock on a connection the caller doesn't keep.

## Guarantees and limits

Those of [core](core.md), and:

- The fence survives a failover to a replica that had the row and the sequence, as a synchronous one
  has.
- Advisory locks have no fence and protect only writes in the same transaction or session.
- A session lock needs a connection of its own. Close it when the call was cancelled or its error
  leaves the outcome open.
- The pool is sqlx 0.8's: a service on another sqlx minor opens a second pool for its locks.

## Errors

| Error | When |
| --- | --- |
| `LockError::Backend` | sqlx's error, for every database or connection failure |
| `LockError::InvalidSettings { field: "pgbouncer" }` | A session lock behind transaction pooling |
| `LockError::InvalidSettings { field: "cleanup.cron" }` | A schedule that isn't five cron fields, or never comes |

## Formats

The table, the sequence and the name hash are in [Formats](../formats.md#postgresql).
