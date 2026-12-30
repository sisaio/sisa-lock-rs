# ADR-0007 Dependencies for PostgreSQL and service helpers

- Status: **Accepted**; its sqlx version and minimum Rust are superseded by
  [ADR-0008](0008-sqlx-0-9-and-one-minimum-rust.md)
- Date is 2026-12-27

## Context

The PostgreSQL provider must share application pools and interoperate with advisory locks
taken from other languages. Cache fills and readiness must integrate with existing Sisa
contracts. Consumers should pay for the integrations they enable.

## Decision

Keep the PostgreSQL provider in its own crate behind the facade's `postgres` feature.
Use sqlx 0.8 for its existing pool, transaction and migration APIs. Use `cron-parser` for
five-field schedules and `jiff` for UTC timestamps. Both support the workspace compiler.
Use `siphasher` for explicit SipHash-2-4 keys and rounds in PostgreSQL and cache lock names.

Gate the facade's direct Tokio dependency on `cache` or `health` for deadlines and polling.
The cache wrapper uses `sisa-caching-core` for the existing local key lock and
`serde_json` for the Redis store's value encoding during conditional writes.
The `cache` feature enables workspace `tracing` to report publication failures without values.
Use `sisa-healthz-core` for the health registry contract.

## Consequences

The health feature requires Rust 1.94. CI builds the remaining features on Rust 1.89.
The digest test pins the advisory mapping. The cleanup worker owns its timer until dropped.

## Alternatives considered

A custom cron parser would require maintaining calendar edge cases. Rust's default hasher
does not promise a stable cross-language format. Adding the integrations to the core crate
would make their dependencies mandatory for users who only need Redis locks.
