# Crate: sisa-lock-postgres

Status: **Draft** · Published: not yet · Label: `area:postgres` · Commit scope: `postgres`

Planned for 0.3.0 ([ADR-0003](../adr/0003-redis-family-first.md)); issues #13 to #16.

## Purpose

Locks safe for correctness when the resource they protect lives in PostgreSQL: leases in a table
with a fence from a sequence, which a failover of a synchronous replica keeps, and helpers for
PostgreSQL's own advisory locks.

## Public contract

| Item | For |
| --- | --- |
| `PgLeaseLocks` | The provider, on the service's own sqlx `PgPool`; works through PgBouncer in transaction pooling |
| A sqlx migration | The `sisa_locks` table and the `sisa_lock_fence` sequence, which the service runs |
| `xact_lock(&mut tx, name)`, `try_xact_lock` | `pg_advisory_xact_lock`: released at commit or rollback, no lease, no fence |
| `try_session_lock(&mut conn, name)` | `pg_try_advisory_lock`, for a singleton on a direct connection |
| `postgres` feature of `sisa-lock` | The provider through the facade |

## Behaviour

- Acquire is one transaction of two statements. The first takes `pg_advisory_xact_lock` on the
  name's hash. The second is `INSERT ... ON CONFLICT (name) DO UPDATE ... WHERE expires_at <
  clock_timestamp() OR owner = $owner RETURNING fence`, with the fence from
  `nextval('sisa_lock_fence')`.
- The advisory lock keeps the fences in order. `nextval` runs before the insert waits for another
  transaction's row, so without it a slow waiter can take the lock with a lower fence than the
  holder before it: 217 of 2,860 acquires did in a test with 16 clients whose release deletes the
  row, and none of 9,668 with it.
- Renew and release filter on the owner. Every time is the database's clock, never the client's.
- A cleanup task deletes rows past `expires_at` on `cleanup.cron` (`0 * * * *`), one instance at
  a time. The sequence never goes back, and with acquires of a name in order, deleting rows never
  lowers a later fence.
- A lock name is hashed to an `i64` advisory-lock id with SipHash under a fixed key, so other
  languages can take the same lock; logs show the plain name.
- With `pgbouncer = true`, `try_session_lock` refuses: transaction pooling would land the session
  lock on a backend the caller doesn't keep.

## Guarantees and limits

Those of [core](core.md). The fence survives a failover to a replica that had the row. Advisory
locks have no fence and protect only writes in the same transaction or session.

## Errors

`LockError::Backend` with the sqlx error; an error for a session lock refused behind PgBouncer,
saying why.

## Formats

The table, the sequence and the name hash will be in [Formats](../formats.md#postgresql).

## Open questions

- The sqlx version, and whether to also offer the migration as plain SQL.
- Whether cleanup runs through sisa-scheduler once this repository uses it.
