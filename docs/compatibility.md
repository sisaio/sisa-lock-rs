# Compatibility

## Rust and runtime

- Rust 1.89 or newer, edition 2024. CI builds on 1.89.
- The Tokio runtime. Each guard renews its lease on a Tokio task, and the Redis connections use
  redis-rs with Tokio.

## Redis-family servers

The Redis locks need a server that runs Lua scripts with `SET NX PX`, `INCR`, `GET`, `PEXPIRE` and
`DEL`. Each lock is two keys with one hash tag, the name's last level: `<parent>:{<last>}` and
`<parent>:{<last>}:fence`, so each script touches one slot.

| Server | One primary | Cluster | Sentinel | TLS |
| --- | --- | --- | --- | --- |
| Redis 7.4, 8 | ✅ tested in CI | ✅ tested in CI | ✅ tested in CI | ✅ tested in CI |
| Valkey 8 | ✅ tested in CI | ✅ tested in CI | ✅ tested in CI | ✅ tested in CI |
| Dragonfly 2 | ✅ tested in CI | ✅ tested in CI | ✅ tested in CI, watched by Redis Sentinel | ✅ tested in CI |
| Garnet 2 | ✅ tested in CI, started with `--lua` | ✅ tested in CI, started with `--lua` | ❌ Garnet has no Sentinel | ✅ tested in CI |

Every PR runs the tests on Redis 8; each push to main runs them on every server above.

`RedisLocks::connect` takes a URL for one server. For the others, build a connection with
sisa-caching-redis and pass it to `RedisLocks::new`, so a service shares one Redis client between
its cache and its locks.

### Cluster

Give `RedisLocks::new` a `ClusterConnection`. Each script goes to the primary that owns the lock's
slot, and locks with different names spread over the primaries.

A lock whose slot moves keeps working once its keys have moved with it: the client follows the
`MOVED` or `ASK` reply (not tested yet). A slot assigned to another node without its keys, as after losing a primary
that had no replica, loses the lock: the next renewal finds no owner and `lost()` fires. The fence
key goes with it, so the next holder can see a fence that is not higher than the last one.

### Sentinel

Connect through a `SentinelConnection`. A call that fails because the primary went away, or
answers `READONLY`, asks Sentinel for the primary and moves there.

Through a failover a holder either keeps its lock, renewing on the new primary, or `lost()` fires
before a second holder's lease can overlap its own. That holds when the lock key had reached the
replica before it was promoted. Replication is asynchronous, so when it hadn't, a second holder
can take the lock while the first still renews on the old primary, until Sentinel demotes it;
the fence is then no higher than the first holder's. Use these locks for efficiency, and a backend
whose fence survives failover when correctness depends on the lock.

Waiting for replicas with `WAIT` before an acquire counts would narrow that window without closing
it; it is on the roadmap.

### TLS

Use a `rediss://` URL with one of two features, which turn on the same feature of
sisa-caching-redis:

- `tls-rustls`: rustls with aws-lc-rs, trusting the system's root certificates. For a private CA
  or a client certificate, build the client with `redis::Client::build_with_tls`.
- `tls-native-tls`: the system's TLS library (OpenSSL, Schannel or Security.framework). It can't
  show a client certificate.

With both on, redis-rs uses rustls.
