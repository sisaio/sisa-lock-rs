# Specs

What each crate does, written so it can be built, reviewed and tested against. One page per
crate, all with the same sections: purpose, public contract, behaviour, guarantees and limits,
errors, and formats.

<!-- own: specs -->
| Crate | Spec | Holds |
| --- | --- | --- |
| `sisa-lock` | [facade.md](facade.md) | The re-exports, the features that pick the backend, and `connect` |
| `sisa-lock-core` | [core.md](core.md) | Names, options, settings, guards and their renewal, `LockProvider`, metrics |
| `sisa-lock-redis` | [redis.md](redis.md) | Locks on a Redis-family server |
| `sisa-lock-postgres` | [postgres.md](postgres.md) | Locks in PostgreSQL: leases in a table, their cleanup, and advisory locks |
| `sisa-lock-testing` | [testing.md](testing.md) | The test servers and the contract suite; not published |
<!-- end own -->

What spans the crates is one level up: how they fit in [Architecture](../architecture.md), and the
other pages the [docs index](../README.md) lists.

Changing what a crate does: update its page in the same PR. A new crate starts from
[templates/crate-spec.md](../templates/crate-spec.md). A choice that is hard to reverse gets an
[ADR](../adr/README.md). Planned work goes in the [roadmap](../../ROADMAP.md), not here: a spec
says what the code does, and marks what is still open as an open question.
