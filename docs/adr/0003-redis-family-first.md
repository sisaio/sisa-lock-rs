# ADR-0003: Redis-family backends ship first and are made to work well; PostgreSQL follows

- Status: **Accepted**
- Date: 2026-11-28
- Deciders: Sang Au

## Context

The services that will use these locks already run a Redis-family server for sisa-caching, and
their first needs are efficiency locks: one instance per job, one refill per cold key. PostgreSQL
is the backend for correctness, with more to build: a table, a migration, PgBouncer pitfalls and
advisory locks.

## Decision

Releases go in this order:

- 0.1.0: Redis locks, on one server, Cluster, Sentinel and TLS, tested on Redis, Valkey,
  Dragonfly and Garnet.
- 0.2.0: Redis-family helpers: leader election, cold-key single-flight and a readiness check.
- 0.3.0: PostgreSQL.

`core` is designed for both from the start, so PostgreSQL needs no breaking change there.

The work went in this order, and all three were ready by the first release: 0.1.0 has them all.

## Consequences

- Services get efficiency locks early, on infrastructure they already have.
- Correctness locks came last.
- The contract suite is built on Redis first, and PostgreSQL must pass the same one.

## Alternatives considered

- **Both backends in 0.1.0:** delays the backend that's needed now.
- **PostgreSQL first:** the safer backend, but not the one services need first.
