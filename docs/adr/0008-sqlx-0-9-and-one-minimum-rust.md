# ADR-0008: Build on sqlx 0.9, and on Rust 1.94 in every crate

- Status: **Accepted**
- Date: 2026-12-30
- Deciders: Sang Au

## Context

[ADR-0007](0007-provider-dependencies.md) chose sqlx 0.8 for the PostgreSQL provider. Its lock file
names `rsa` 0.9 (RUSTSEC-2023-0071), which has no fixed version, and an SQLite with an advisory
(RUSTSEC-2026-0459). No build compiles either, but security scanners read the lock file and report
both. sqlx 0.9 drops `rsa` and allows an SQLite with the fix. Its latest release is 0.9.1, of
2026-11-17, and fixes to the PostgreSQL driver go there.

sqlx 0.9 needs Rust 1.94, as the `health` feature does. With it, only the Redis locks and the cache
would still build on 1.89.

## Decision

The PostgreSQL provider builds on sqlx 0.9. Every crate of the workspace needs Rust 1.94, and CI
builds them all on it. The rest of ADR-0007 stands.

## Consequences

- The scanners report neither advisory.
- A service on sqlx 0.8 moves to 0.9 with this release, or opens a second pool for its locks. The
  table, the sequence and the migration stay as they are.
- A service that only uses the Redis locks needs Rust 1.94 too.
- One minimum version to state and to check, for every feature.

## Alternatives considered

- **Stay on sqlx 0.8 and dismiss the advisories:** each scanner needs its own exception, and fixes
  to the driver stop reaching us.
- **Keep 1.89 for the Redis locks:** two minimum versions to explain and two builds in CI, for
  compilers that are over a year old.
