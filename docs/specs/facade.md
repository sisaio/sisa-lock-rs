# Crate: sisa-lock

Status: **Implemented** in 0.1.0 · Published: yes · Label: `area:facade` · Commit scope: `facade`

## Purpose

The crate services depend on. It re-exports what a service uses from `sisa-lock-core` and from the
backend behind its feature, and builds the provider the `[lock]` settings name. It holds no lock
logic of its own.

## Public contract

| Feature | Adds |
| --- | --- |
| `redis` | `RedisLocks`, the [Redis provider](redis.md), and the `redis` and `sisa_caching_redis` crates it is built on |
| `tls-rustls` | `rediss://` URLs through rustls; turns on `redis` |
| `tls-native-tls` | `rediss://` URLs through the system's TLS library; turns on `redis` |
| `postgres` | `PgLeaseLocks` and the [PostgreSQL module](postgres.md) |
| `cache` | `LockedCache::new(name, connection)` wraps a Redis cache store with conditional fills |
| `health` | `LockReadiness` for the readiness probe |

No feature is on by default.

```rust
pub async fn connect(settings: &LockSettings, url: &str) -> Result<Box<dyn LockProvider>, LockError>;
```

## Behaviour

`connect` checks the settings, then builds the provider `settings.provider` names, in
`settings.namespace`, with the rest of the settings: for `redis`, `RedisLocks::connect(namespace,
url)` and `with_settings`. The URL is an argument rather than a setting, since it often carries a
password and services keep it beside their cache's. For Cluster or Sentinel, a service builds
`RedisLocks::new` on its connection and calls `with_settings` itself.

CI builds the crate alone with no features and with each one, so a feature never needs another
it doesn't turn on.

## Guarantees and limits

Changing providers requires a [coordinated cutover](../../crates/sisa-lock/README.md#switching-providers-for-an-existing-workload).
Two providers never coordinate ownership or fence history automatically.

Cache fallback releases the local key lock before calling the loader. A failed publication
logs the cache name and returns the loaded value. The cache server must support atomic
scripts and the [cache commands](../formats.md#redis).

The library's guarantees are in [Architecture](../architecture.md#guarantees-and-limits). The
redis-rs and sisa-caching-redis types that reach the API through the re-exports are part of the
public API: a release of either that breaks its own API is breaking here too.

## Errors

| Type | Says |
| --- | --- |
| `LockError::InvalidSettings { field: "provider" }` | No provider is set, or its feature is off, naming the feature |
| `LockError::InvalidSettings { field: "namespace" }` | No namespace is set |
| `LockError::InvalidSettings`, other fields | A setting that can't work, from `LockSettings::check` |
| `LockError::Backend` | The backend couldn't be reached |

## Formats

None of its own: see [Formats](../formats.md).
