# ADR-0004: The Redis provider uses the connections of sisa-caching-redis

- Status: **Proposed**
- Date: 2026-11-28
- Deciders: Sang Au

## Context

A service using sisa-caching already has a Redis connection, set up for one server, Cluster or
Sentinel, with TLS and a reconnect policy. sisa-caching-redis 0.4.0 exports that connection
through its `RedisConnection` trait, with `ConnectionManager`, `ClusterConnection` and its own
`SentinelConnection`.

## Decision

`RedisLocks<C>` takes any `C: RedisConnection` from sisa-caching-redis, and `connect` builds a
`ConnectionManager` with its `connection_config`. The crate re-exports `redis` and
`sisa_caching_redis` and follows their versions.

## Consequences

- One Redis client per service for its cache and its locks, with one set of connection rules,
  including Sentinel failover handling.
- sisa-lock-redis depends on sisa-caching-redis, and a release of either that breaks its
  connection API means a release of both.
- Cluster, Sentinel and TLS support come with no connection code here.

## Alternatives considered

- **Connections of its own:** a second client per service, and the Sentinel handling written twice.
- **Any redis-rs `ConnectionLike`:** loses sisa-caching-redis's Sentinel connection, which moves
  to a new primary on `READONLY`.
