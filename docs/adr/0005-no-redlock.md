# ADR-0005: No Redlock in the first releases

- Status: **Proposed**
- Date: 2026-11-28
- Deciders: Sang Au

## Context

Redlock takes a lock on a majority of independent Redis primaries to survive the loss of one. It
gives no fencing token, depends on bounded clock drift and process pauses, and needs several
independent servers that services don't run.

## Decision

No Redlock provider in 0.1.0 to 0.3.0. Efficiency locks use one Redis-family deployment;
correctness locks use PostgreSQL.

## Consequences

- One backend call per step, and one deployment to run.
- A service that loses its Redis primary loses its locks until failover, which efficiency locks
  tolerate.
- Revisit only with a need that one deployment can't meet and PostgreSQL doesn't cover.

## Alternatives considered

- **Redlock:** more servers and calls for a lock that is still not safe for correctness without a
  fence.
