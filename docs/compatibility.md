# Compatibility

## Rust and runtime

- Rust 1.89 or newer, edition 2024, and 1.94 with the `health` feature. CI builds on both.
- The Tokio runtime. Each guard renews its lease on a Tokio task, and the Redis connections use
  redis-rs with Tokio.

## Redis-family servers

The Redis locks need a server that runs Lua scripts with `SET NX PX`, `INCR`, `GET`, `PEXPIRE` and
`DEL`. Each lock is two keys with one hash tag, the name's last level: `<parent>:{<last>}` and
`<parent>:{<last>}:fence`, so each script touches one slot.

When upgrading, grant `GET` on both the lease and fence keys, plus `INCR` on the fence.
At 2^53 and above the script reads the exact decimal fence to avoid Lua rounding.
If this read is denied, the acquire fails and the script deletes the lease. The counter
can have gaps. Correct the permissions before retrying.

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

### Garnet

Start Garnet with `--lua --lua-transaction-mode`. The scripts need `--lua`. Without
`--lua-transaction-mode`, Garnet runs other clients' commands in between a script's own. An acquire
still gives the lock to one holder, since a single `SET NX` decides it. But each of these can change
the next holder's lock when it runs just as its own lease ends:

- A renewal, or an acquire sent again for the same owner, can extend or shorten its lease.
- A release, or an acquire that deletes its lock because the fence failed, can delete it.

CI runs the tests with `--lua` alone, the harder case.

### Eviction

Run the locks on a server with `maxmemory-policy noeviction`. Any other policy can delete a held
lock when the server reaches `maxmemory`, and a second holder then gets it. The `allkeys` policies
can also delete a fence key, and that lock's fences start again at 1. The `volatile` policies pick
from keys with a TTL, which every held lock has. A cache often runs with such a policy, so sharing
its client is safe only when its server doesn't evict.

### Cluster

Give `RedisLocks::new` a `ClusterConnection`. Each script goes to the primary that owns the lock's
slot, and locks spread over the primaries by the last level of their names. Locks that share it,
such as `tenant-1:invoice-run` and `tenant-2:invoice-run`, share a slot and so a primary. For many
busy locks of one kind, put the part that varies last: `invoice-run:tenant-1`.

A lock whose slot moves keeps working once its keys have moved with it: the client follows the
`MOVED` reply, which the tests cover, or the `ASK` one, which they don't. A slot assigned to another
node without its keys, as after losing a primary that had no replica, loses the lock: the next
renewal finds no owner and `lost()` fires. The fence key goes with it, so the next holder can see a
fence that is not higher than the last one.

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

## PostgreSQL and optional integrations

The PostgreSQL provider targets versions 15 through 19 with sqlx 0.8. CI runs the provider
contracts directly and through PgBouncer transaction pooling on 19 for PRs and 15 on main.
A session lock needs a dedicated direct connection. Apply migrations outside PgBouncer.

The optional `health` feature requires Rust 1.94 because of `sisa-healthz-core`.
The rest of the workspace supports Rust 1.89.
