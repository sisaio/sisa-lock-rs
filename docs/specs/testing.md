# Crate: sisa-lock-testing

Status: **Implemented** in 0.1.0 · Published: no · Label: `area:testing` · Commit scope: `testing`

## Purpose

What the providers' tests share: Redis-family and PostgreSQL servers in Docker, faults to inject, and the
contract suite every provider runs. Not published.

## Public contract

| Item | For |
| --- | --- |
| `Redis` | A fresh server per test; `pause`, `unpause`, `stop`, `restart` |
| `RedisCluster` | Three primaries, joined by gossip or, on Dragonfly, `DFLYCLUSTER CONFIG` |
| `RedisSentinel` | A primary, a replica and a Sentinel; `failover`, `demote_old_primary`, `pause_primary` |
| `postgres::Postgres` | A fresh PostgreSQL server per test, `POSTGRES_IMAGE`, by default `postgres:19-alpine`; `pause`, `unpause`, and `bouncer`, PgBouncer in front of it in transaction pooling |
| `RedisTls` | A TLS-only server on certificates made for the test, with or without client certificates |
| `Proxy` | A TCP proxy a test can cut, as a network split would |
| `Server` | Which server `REDIS_IMAGE` names, by default `redis:8-alpine` |
| `eventually` | Polls until a condition holds, for 5 s |
| `contract` | The checks every provider passes |
| `rustls` feature | `RedisTls::client`, with the CA and the client certificate |

## Behaviour

`REDIS_IMAGE` picks the server for every helper, `redis:8-alpine` by default; Garnet is started
with `--lua`. With `REDIS_URL` set, `Redis` uses that server instead of Docker, and a test that
pauses or stops it fails with a message saying it needs Docker.

The contract suite:

| Check | What it shows |
| --- | --- |
| `holders_take_turns` | 20 holders over several connections take a lock 3 times each; never two at once, each fence higher |
| `a_takeover_gets_a_higher_fence` | A lease that runs out is taken over with a higher fence, and the old release says `Lost` |
| `a_dropped_guard_frees_the_lock` | A dropped guard frees the lock within a second |
| `a_frozen_backend_reports_the_lock_lost` | A backend that stops answering makes `lost()` fire before the TTL, and a later holder gets a higher fence |

The Redis provider's own tests also run holders in three processes, by starting their test binary
again, and check on the server that never two hold the lock and that each fence is higher.

## Guarantees and limits

Each test gets its own containers, so tests run in parallel. Containers are reached at their own
addresses, which works where Docker runs on the same Linux host, as on CI.

## Errors

None: helpers panic, since they run only in tests.

## Formats

None.
