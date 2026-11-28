# ADR-0001: Every guard carries a fencing token, strictly increasing per lock name

- Status: **Proposed**
- Date: 2026-11-28
- Deciders: Sang Au

## Context

A lease-based lock can't stop a holder that was paused past its TTL from acting after another
holder took over. Only the resource the lock protects can refuse the late write, and it needs
something to compare.

## Decision

Every acquire on every backend returns a fence: an unsigned 64-bit integer higher than every fence
an earlier acquire of the same name returned. `LockGuard::fence` exposes it, and the docs tell
correctness users to pass it to each write and have the resource reject a lower one.

## Consequences

- Correctness locks are possible on any backend whose fence survives its failures.
- Each backend keeps per-name state that never expires: on Redis a fence key per name, so a
  service with unbounded lock names keeps one small key per name.
- The fence is only as monotonic as the backend's state; on Redis a failover can roll it back
  ([ADR-0002](0002-redis-locks-are-for-efficiency.md)).

## Alternatives considered

- **No fence, TTL only:** leaves no way to make a lock safe for correctness.
- **A fence on request:** an option users forget to turn on exactly when they need it, and two
  code paths in every backend.
- **A timestamp as the fence:** clocks on different hosts don't order holders.
