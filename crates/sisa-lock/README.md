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

PostgreSQL, for locks whose fence must survive a failover, comes in a later release.

## Efficiency or correctness

A lock with a TTL alone is safe for efficiency only. A holder can be paused past its lease, by a
long GC, a blocked thread or a network split, while another holder takes over; on Redis, a
failover can also lose a lock that hadn't reached the replica. Two holders then do the same work
for a while, which costs time but breaks nothing.

When correctness depends on the lock, pass the guard's fence to every write it protects, and have
the resource reject a fence lower than the highest it has seen. On Redis, the fence itself can go
backwards after a failover, so use a backend whose fence survives failover for those locks.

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

Each part is also its own crate, `sisa-lock-core` and `sisa-lock-redis`, whose docs cover the
details: the lease and its renewal, the Redis keys, and the metrics.
