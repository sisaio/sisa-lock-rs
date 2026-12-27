# sisa-lock-rs
Distributed locks for Rust services on Redis or PostgreSQL, with leases and fencing tokens.

| Crate | What it is |
| --- | --- |
| [`sisa-lock`](crates/sisa-lock) | The one a service adds: the backend behind a feature, and `connect`, which builds the provider the `[lock]` settings name |
| [`sisa-lock-core`](crates/core) | Lock names, options, settings, guards, and the `LockProvider` contract |
| [`sisa-lock-redis`](crates/redis) | Locks on Redis, Valkey, Dragonfly or Garnet |
| [`sisa-lock-postgres`](crates/postgres) | PostgreSQL leases, cleanup and advisory locks |

See the [usage guide](crates/sisa-lock/README.md) for leader election, cache fills and readiness.

What comes next is in the [roadmap](ROADMAP.md); how to work on it is in
[CONTRIBUTING.md](CONTRIBUTING.md).
