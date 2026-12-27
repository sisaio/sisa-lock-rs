# ADR-0006 Shared cache fills in the lock facade

- Status is **Proposed**
- Date is 2026-12-27

## Context

Issue #18 needs one expensive load for a cold key shared across processes. The Redis lock
provider already uses the connections from sisa-caching-redis.

## Decision

Expose `LockedCache` as a wrapper around `RedisCacheStore` through the optional
`cache` feature. Construct both the store and conditional writer from one cache
connection. The lock service can use a separate connection or database. Read the cache before taking the local per-key lock. While contended,
check the cache between lease attempts and recheck after acquiring. Keep the lease through
the cache write. Release on errors and cancellation by dropping the guard.
Only a successful miss permits publication. A single-key Lua script checks absence
and creates the entry atomically, preserving a newer fill after a lease handoff.
If the newer entry has already expired or been invalidated, this check cannot detect it.

## Consequences

A hit costs one read. Each waiting store polls every 50 ms. Reserve the `cache` lock prefix.
The lock suffix is the 16-digit hexadecimal SipHash-2-4 of the store's formatted key with zero
keys. A hash collision serializes unrelated misses, but each read uses the original cache key.
Fence keys persist. Limit this helper to a bounded set of expensive hot keys. Avoid recursive
loads of the same key. A caller that cannot obtain a lease because of an outage returns
its result directly and leaves shared cache contents unchanged. An outage can cause duplicate loads, so loaders must tolerate retries.

## Alternatives considered

The generic `CacheStore::set` replaces entries. A separate read before that write leaves
a race with a newer fill. Revisit the wrapper if the store adds a conditional insert.

Placing this in sisa-caching-redis would introduce a dependency cycle. A separate integration
crate would require consumers to coordinate an additional package for one extension method.
