# ADR-0006 Shared cache fills in the lock facade

- Status is **Proposed**
- Date is 2026-12-27

## Context

Issue #18 needs one expensive load for a cold key shared across processes. The Redis lock
provider already uses the connections from sisa-caching-redis.

## Decision

Expose the `LockedCache` extension trait on `CacheStore` through the facade's optional
`cache` feature. Read the cache before taking the local per-key lock. While contended,
check the cache between lease attempts and recheck after acquiring. Keep the lease through
the cache write. Release on errors and cancellation by dropping the guard.

## Consequences

A hit costs one read. Each waiting store polls every 50 ms. Reserve the `cache` lock prefix.
The lock suffix is the 16-digit hexadecimal SipHash-2-4 of the store's formatted key with zero
keys. A hash collision serializes unrelated misses, but each read uses the original cache key.
Fence keys persist. Limit this helper to a bounded set of expensive hot keys. Avoid recursive
loads of the same key. A caller that cannot obtain a lease because of an outage returns
its result directly and leaves shared cache contents unchanged. An outage can cause duplicate loads, so loaders must tolerate retries.

## Alternatives considered

Placing this in sisa-caching-redis would introduce a dependency cycle. A separate integration
crate would require consumers to coordinate an additional package for one extension method.
