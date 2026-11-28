# Specs

What each crate does, written so it can be built, reviewed and tested against. One page per
crate, all with the same sections: purpose, public contract, behaviour, guarantees and limits,
errors, and formats.

| Crate | Spec | Holds |
| --- | --- | --- |
| `sisa-lock` | [facade.md](facade.md) | The re-exports, the features that pick the backend, and `connect` |
| `sisa-lock-core` | [core.md](core.md) | Names, options, settings, guards and their renewal, `LockProvider`, metrics |
| `sisa-lock-redis` | [redis.md](redis.md) | Locks on a Redis-family server |
| `sisa-lock-postgres` | [postgres.md](postgres.md) | Locks on PostgreSQL; planned for 0.3.0 |
| `sisa-lock-testing` | [testing.md](testing.md) | The test servers and the contract suite; not published |

What spans the crates is one level up: how they fit, the guarantees and the failures in
[Architecture](../architecture.md), and the keys in [Formats](../formats.md).

Changing what a crate does: update its page in the same PR. A new crate starts from
[templates/crate-spec.md](../templates/crate-spec.md). A choice that is hard to reverse gets an
[ADR](../adr/README.md). Planned work goes in the [roadmap](../../ROADMAP.md): a spec says what the
code does, and marks what is still open as an open question.
