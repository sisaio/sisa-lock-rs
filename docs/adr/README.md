# Architecture decision records

Short records of significant decisions: why, not only what. The rules:

1. Copy [0000-template.md](0000-template.md) to the next number, such as `0042-short-title.md`.
2. Open it as **Proposed** in the PR that needs it. It becomes **Accepted** when the PR merges.
3. Never rewrite an accepted ADR. Write a new one and mark the old one **Superseded by
   ADR-XXXX**.
4. Write an ADR when a choice is hard to reverse, changes a rule, a data format or a dependency,
   or someone will ask "why did we do this?" in six months.

Don't re-propose an accepted decision without new evidence.

<!-- own: records -->
| # | Decision | Status |
| --- | --- | --- |
| [0001](0001-every-guard-carries-a-fencing-token.md) | Every guard carries a fencing token, strictly increasing per lock name | Accepted |
| [0002](0002-redis-locks-are-for-efficiency.md) | Locks on a Redis-family server are for efficiency only | Accepted |
| [0003](0003-redis-family-first.md) | Redis-family backends ship first and are made to work well; PostgreSQL follows | Accepted |
| [0004](0004-redis-provider-on-sisa-caching-connections.md) | The Redis provider uses the connections of sisa-caching-redis | Accepted |
| [0005](0005-no-redlock.md) | No Redlock in the first releases | Accepted |
| [0006](0006-locked-cache.md) | Offer shared cache fills through the lock facade | Accepted |
| [0007](0007-provider-dependencies.md) | Isolate PostgreSQL and service integration dependencies | Accepted; superseded in part by 0008 |
| [0008](0008-sqlx-0-9-and-one-minimum-rust.md) | Build on sqlx 0.9, and on Rust 1.94 in every crate | Accepted |
<!-- end own -->
