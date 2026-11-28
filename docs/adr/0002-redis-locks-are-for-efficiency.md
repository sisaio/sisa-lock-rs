# ADR-0002: Locks on a Redis-family server are for efficiency only

- Status: **Proposed**
- Date: 2026-11-28
- Deciders: Sang Au

## Context

Redis, Valkey, Dragonfly and Garnet replicate asynchronously. A primary that fails over before a
lock key, or its fence key, reached the replica gives the next acquire the lock again, possibly
with a fence no higher than the first holder's.

## Decision

The Redis provider is documented, in its crate docs, the facade README and the architecture page,
as safe for efficiency: avoiding duplicate work. When correctness depends on the lock, the docs
say to use a backend whose fence survives failover, and the protected resource must check the
fence.

## Consequences

- The Redis provider stays simple: one key, one fence, one script per step.
- Users who need correctness wait for PostgreSQL (0.3.0) or check fences against a resource that
  has its own ordering.
- `WAIT` before an acquire counts would narrow the window without closing it; it stays on the
  roadmap.

## Alternatives considered

- **Calling Redis locks safe:** true only without failover, which is when people stop checking.
- **Redlock:** see [ADR-0005](0005-no-redlock.md).
- **`WAIT` on every acquire:** narrows the window, doesn't close it, and adds a round trip.
