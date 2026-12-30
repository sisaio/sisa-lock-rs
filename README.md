# sisa-lock-rs

[![CI](https://github.com/sisaio/sisa-lock-rs/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/sisaio/sisa-lock-rs/actions/workflows/ci.yml)
[![OpenSSF Scorecard](https://api.scorecard.dev/projects/github.com/sisaio/sisa-lock-rs/badge)](https://scorecard.dev/viewer/?uri=github.com/sisaio/sisa-lock-rs)
[![codecov](https://codecov.io/gh/sisaio/sisa-lock-rs/graph/badge.svg)](https://codecov.io/gh/sisaio/sisa-lock-rs)
[![crates.io](https://img.shields.io/crates/v/sisa-lock.svg)](https://crates.io/crates/sisa-lock)
[![docs.rs](https://img.shields.io/docsrs/sisa-lock)](https://docs.rs/sisa-lock)
[![MSRV](https://img.shields.io/crates/msrv/sisa-lock)](https://github.com/sisaio/sisa-lock-rs/blob/main/Cargo.toml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](https://github.com/sisaio/sisa-lock-rs/blob/main/LICENSE)

<!-- own: readme -->
Distributed locks for Rust services on Redis or PostgreSQL: one holder at a time for a named piece of
work, across every instance. Each lock is a lease that its guard renews while the work runs, and each
holder gets a fencing token, higher than every holder's before it.

A Redis server that fails over can lose a lock and its fence, so use one to save work. When two
holders would corrupt data, use PostgreSQL and have the resource check the fence
([Guarantees and limits](https://github.com/sisaio/sisa-lock-rs/blob/main/docs/architecture.md#guarantees-and-limits)).

## Crates

| Crate | What it is |
| --- | --- |
| [`sisa-lock`](https://github.com/sisaio/sisa-lock-rs/tree/main/crates/sisa-lock) | The one a service adds: the backend behind a feature, `connect`, which builds the provider the `[lock]` settings name, and the cache and health helpers |
| [`sisa-lock-core`](https://github.com/sisaio/sisa-lock-rs/tree/main/crates/core) | Lock names, options, settings, guards, leader election, and the `LockProvider` contract |
| [`sisa-lock-redis`](https://github.com/sisaio/sisa-lock-rs/tree/main/crates/redis) | Locks on Redis, Valkey, Dragonfly or Garnet |
| [`sisa-lock-postgres`](https://github.com/sisaio/sisa-lock-rs/tree/main/crates/postgres) | Locks in PostgreSQL: leases in a table, their cleanup, and advisory locks |

## Quick start

```toml
[dependencies]
sisa-lock = { version = "0.1", features = ["redis"] }
```

```rust,ignore
let locks = sisa_lock::connect(&settings, "redis://127.0.0.1:6379").await?;

let Some(guard) = locks.try_acquire("tenant-7:invoice-run", &locks.options()).await? else {
    return Ok(()); // another instance runs it
};
tokio::select! {
    () = run_invoices(guard.fence()) => {}
    // Another instance may hold it now: stop.
    () = guard.lost() => return Ok(()),
}
guard.release().await?;
```

The [usage guide](https://github.com/sisaio/sisa-lock-rs/blob/main/crates/sisa-lock/README.md) has
the settings, which backend to pick, how to switch between them, and leader election, cache fills
and readiness.
<!-- end own -->

## More

- [Docs](https://github.com/sisaio/sisa-lock-rs/blob/main/docs/README.md): how the crates fit and what
  they guarantee, each crate's spec, and the decisions.
- [Roadmap](https://github.com/sisaio/sisa-lock-rs/blob/main/ROADMAP.md) and
  [changelog](https://github.com/sisaio/sisa-lock-rs/blob/main/CHANGELOG.md).
- [Contributing](https://github.com/sisaio/sisa-lock-rs/blob/main/CONTRIBUTING.md): building, testing
  and conventions.
- [Security](https://github.com/sisaio/sisa-lock-rs/blob/main/SECURITY.md): reporting a vulnerability.

MIT licensed.
