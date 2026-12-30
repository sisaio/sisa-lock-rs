# Crate: sisa-lock-redis

Status: **Implemented** in 0.1.0 · Published: yes · Label: `area:redis` · Commit scope: `redis`

## Purpose

Locks on a Redis-family server: Redis, Valkey, Dragonfly or Garnet, on one server, a cluster or
behind Sentinel, over TLS or not. It runs the three lock scripts on the connections of
sisa-caching-redis, so a service shares one Redis client between its cache and its locks. These
locks are for efficiency ([ADR-0002](../adr/0002-redis-locks-are-for-efficiency.md)).

## Public contract

| Item | For |
| --- | --- |
| `RedisLocks<C = ConnectionManager>` | The provider; implements `LockProvider` |
| `RedisLocks::connect(namespace, url)` | One server, on a `ConnectionManager` with sisa-caching-redis's `connection_config` |
| `RedisLocks::new(namespace, connection)` | Any `RedisConnection`: `ConnectionManager`, `ClusterConnection`, `SentinelConnection` |
| `with_settings`, `namespace`, `settings`, `options` | As on `Locks` |
| `redis`, `sisa_caching_redis` | The crates it is built on, re-exported |
| `tls-rustls`, `tls-native-tls` | `rediss://` URLs, turning on the same feature of sisa-caching-redis |

## Behaviour

`ping` sends a plain Redis `PING`; the caller sets its timeout.

Each acquire, renew or release is one Lua script through redis-rs's `Script`, which sends `EVALSHA`
and loads the script again on a server that doesn't have it cached, such as a new primary after a
failover. The scripts and keys are in [Formats](../formats.md#redis). On a cluster each script goes to the
primary that owns the lock's slot. A connection error is a `Backend` error; the scripts are never
sent twice by this crate. redis-rs's cluster connection does send one again when its reply is lost,
up to 16 times by default. The acquire script gives the lock to the same owner again, with a higher
fence. A release sent twice finds the lock gone the second time, so on a cluster `release` can say
`Lost` for a lock it did release.

## Guarantees and limits

Those of [core](core.md), and:

- Replication is asynchronous. A failover before the lock key reached the replica gives a second
  holder the lock, and before the fence key did, a fence no higher than the first's.
- The server must not evict keys: set `maxmemory-policy noeviction`. The provider doesn't check it,
  since `CONFIG` and `INFO` are often closed to a service's user.
- On Garnet a script is one step only with `--lua-transaction-mode`: see
  [Garnet](../compatibility.md#garnet).
- Leases run on the server's clock; the guard's margin covers network time, not a server clock
  that jumps.
- What works on which server and setup is in [Compatibility](../compatibility.md).

## Errors

`LockError::Backend` with the redis-rs error for every server or connection failure; the rest are
core's.

## Formats

[The Redis keys and scripts](../formats.md#redis).
