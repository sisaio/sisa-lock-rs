# sisa-lock

Distributed locks for Rust services: one holder at a time for a named piece of work, across every
instance of a service. Each lock is a lease that its guard renews while the work runs, and each
holder gets a fencing token, higher than every holder's before it.

## Backends

No backend is on by default; turn on the one you use.

| Feature | Backend | For |
| --- | --- | --- |
| `redis` | Redis, Valkey, Dragonfly or Garnet, on one server, Cluster or Sentinel | Not doing the same work twice: a nightly job, a cache refill, a report per tenant |
| `tls-rustls` | `rediss://` URLs through rustls; turns on `redis` | |
| `tls-native-tls` | `rediss://` URLs through the system's TLS library; turns on `redis` | |

The `postgres` feature exposes `PgLeaseLocks` and the `postgres` module. Install the migration
on a direct connection before starting workers. With existing sqlx migrations, copy the lease
SQL into that history. For an empty database, run `postgres::MIGRATOR.run(&pool).await?`.
Use `PgLeaseLocks::new("billing", pool.clone())?` to reuse a pool, or set
`provider = "postgres"` and pass a database URL to `connect`. For TLS, enable the appropriate
sqlx 0.8 TLS feature in the service. A failover preserves fences only if the promoted replica
has the committed sequence and data.

## Switching providers for an existing workload

Redis and PostgreSQL grant leases independently. The schema migration creates an empty
table and a fresh sequence. It transfers neither live leases nor fence history.
A rolling switch or partial rollback can give two workers the same logical lock.

1. Stop new acquisitions on the source, drain all workers and outstanding writes, and
   prevent old workers from restarting. Wait out leases after the last possible renewal.
2. With all destination issuers also stopped, determine the highest fence issued or
   accepted for every affected resource. For PostgreSQL, advance the shared sequence so
   its next value exceeds all those fences and its existing high-water mark. Never reset
   it backwards. For a return to Redis, preserve that ordering for each fence key.
3. Verify the destination fences against the protected resource before resuming workers
   on that provider alone. Repeat the procedure for rollback. If the history is uncertain,
   use a new epoch enforced by the resource that rejects all prior writers, or keep the
   existing provider.

## Efficiency or correctness

A lock with a TTL alone is safe for efficiency only. A holder can be paused past its lease, by a
long GC, a blocked thread or a network split, while another holder takes over; on Redis, a
failover can also lose a lock that hadn't reached the replica. Two holders then do the same work
for a while, which costs time but breaks nothing.

When correctness depends on the lock, pass the guard's fence to every write it protects, and have
the resource reject a fence lower than the highest it has seen. On Redis, the fence itself can go
backwards after a failover, so use a backend whose fence survives failover for those locks.

When upgrading Redis locks, allow `GET` on the fence key as well as the lease key.
The acquire script uses it to return exact fence values from 2^53 onward.

Run Redis locks on a server with `maxmemory-policy noeviction`: any other policy, as caches often
have, can delete a held lock when the server is full.

## Usage

Read the `[lock]` settings from the service's config and build the provider they name:

```rust,no_run
use sisa_lock::{LockError, LockProvider, LockSettings, ProviderKind};

async fn nightly_invoices() -> Result<(), LockError> {
    // Usually read from the service's config: `[lock]` with `provider = "redis"`.
    let mut settings = LockSettings::default();
    settings.provider = Some(ProviderKind::Redis);
    settings.namespace = Some("billing".to_owned());

    let locks = sisa_lock::connect(&settings, "redis://127.0.0.1:6379").await?;
    // The settings' TTL, wait and renewal. `LockOptions::lease(ttl)` sets its own instead.
    let options = locks.options();

    let Some(guard) = locks.try_acquire("tenant-7:invoice-run", &options).await? else {
        return Ok(()); // another instance runs it
    };
    tokio::select! {
        () = run_invoices(guard.fence()) => {}
        // Another instance may hold it now: stop.
        () = guard.lost() => return Ok(()),
    }
    guard.release().await
}

async fn run_invoices(fence: u64) {
    // ... each write passes `fence` on ...
}
```

Code that takes locks is written against `LockProvider`, so the backend stays a setting. For
Cluster, Sentinel or a connection the service already has, build the provider with
`RedisLocks::new` and `with_settings` instead.

## Service helpers

- Await `run_as_leader(&locks, "worker", &locks.options(), |fence, stop| async move { ... })`.
  Drop the election future to stop. Use the fence on every protected write. Check the cancellation
  token before starting work and keep tasks inside the future so cancellation can drop them.
- With `health` and Rust 1.94, register `LockReadiness(Arc::new(locks))` through
  `HealthRegistry::builder().check("locks", check).tags([READY])`. A backend outage should drain
  lock-dependent traffic. Restarting healthy processes cannot restore the database, so leave
  this check off the liveness probe.
- With `cache`, construct `LockedCache::new("billing", cache_connection)?` and call
  `cache.get_or_compute_locked(key, ttl, &redis_locks, load).await`. Use `cache.store()`
  for ordinary reads and invalidation. The cache server must support atomic Lua scripts.
  Failed lookups bypass publication. A late fill preserves an existing entry. Share the wrapper locally
  and use the same cache and lock namespace across instances. The renewable lease lasts three
  seconds. Each Redis operation has a 250 ms budget. A failed lookup or lock call allows duplicate
  loads. Use a bounded set of hot keys because each lock leaves a persistent fence.
- For PostgreSQL, run `postgres::CleanupSettings::default().run(&pool)` as a supervised future.
  Deserialize the `[cleanup]` section into this type to change `cron` (default `0 * * * *` UTC).
  Use `postgres::xact_lock` for writes in one transaction. Use
  `AdvisorySettings::try_session_lock` only on a dedicated direct connection and call
  `session_unlock` once per acquisition. Set `pgbouncer = true` on `AdvisorySettings` with
  transaction pooling to reject session locks.
