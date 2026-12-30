# sisa-lock docs

<!-- own: intro -->
sisa-lock gives a Rust service distributed locks: one holder at a time for a named piece of work,
across every instance. Code takes locks through one trait, `LockProvider`, so the backend is a
setting. Add the `sisa-lock` crate with the backend's feature; none is on by default.

| Backend | Feature | Where leases live | Use it for |
| --- | --- | --- | --- |
| `RedisLocks` | `redis` | A Redis-family server: Redis, Valkey, Dragonfly or Garnet | Efficiency: not doing the same work twice |
| `PgLeaseLocks` | `postgres` | A table in the service's database | Correctness: a fence that survives failover |
<!-- end own -->

## Layout

<!-- own: layout -->
```text
docs/
├── README.md          this page: the index and the words used everywhere
├── architecture.md    when to lock, the crate map, guarantees, failures, and the rules
├── formats.md         the Redis keys and PostgreSQL tables other languages share
├── compatibility.md   Rust and runtime, and what works on each server and setup
├── observability.md   the metrics, every span and log, and what to alert on
├── specs/             what each crate does: one page per crate
├── adr/               architecture decision records: why it is this way
└── templates/         the crate spec and the flow; the ADR template is in adr/
```
<!-- end own -->

At the repository root: [ROADMAP.md](../ROADMAP.md) for what comes next,
[CHANGELOG.md](../CHANGELOG.md) for what shipped, [CONTRIBUTING.md](../CONTRIBUTING.md) for the
checks, code style and Git rules, [SECURITY.md](../SECURITY.md), and [AGENTS.md](../AGENTS.md) for
coding agents. What each type does for users is in its Rust docs, not here.

## Where to start

<!-- own: start -->
| You want to | Read |
| --- | --- |
| Know whether a lock is the right tool, and which backend | [architecture.md](architecture.md#when-to-use-a-lock) |
| Know what a holder sees and must do when something fails | [Failures](architecture.md#failures) |
| Change or use one crate | Its page in [specs/](specs/README.md) |
| Take the same lock from another language | [formats.md](formats.md) |
| Know what works on Redis, Valkey, Dragonfly and Garnet, on Cluster, Sentinel and TLS | [compatibility.md](compatibility.md) |
| Build a dashboard or an alert | [observability.md](observability.md) |
| Know why something was chosen, before proposing another way | [adr/](adr/README.md) |
| Know what's next | [ROADMAP.md](../ROADMAP.md) |
| Contribute, commit, release | [CONTRIBUTING.md](../CONTRIBUTING.md) |
<!-- end own -->

## Words used everywhere

<!-- own: words -->
- **Lock**: a name, such as `tenant-7:invoice-run`, that one holder at a time may hold. Its full
  name puts the provider's **namespace** in front: `billing:tenant-7:invoice-run`.
- **Lease**: a hold on a lock that ends by itself after its **TTL**, so a holder that crashes
  frees the lock by then.
- **Holder**: whoever took the lock, through one acquire. Each acquire is a new holder, even in
  the same process.
- **Owner token**: 128 random bits that mark one acquire as the holder. Renew and release send it,
  and the backend acts only while it still matches. It never reaches a log, a metric, an error or
  `Debug`: anyone who has it can renew or release the lock.
- **Fencing token**, or **fence**: a number each acquire of a lock gets, higher than every earlier
  holder's. The protected resource rejects a write with a fence lower than the highest it has
  seen, so a holder that lost its lock can't overwrite the next holder's work.
- **Renewal**: the guard's task extends the lease every third of the TTL while the guard lives.
- **Loss**: the lease may have ended before `release`: a renewal was refused, or the backend
  didn't answer before a tenth of the TTL was left (the **margin**). `LockGuard::lost` completes,
  and the holder must stop.
<!-- end own -->

## How docs grow

Docs change in the same PR as the code they describe.

1. **A change to what a crate does:** update its page in [specs/](specs/README.md), and the diagram
   of a flow whose step changes.
2. **A change to a data format, a setting, a metric or anything else users match on:** update the
   page that lists it. It is part of the public API, so the change is breaking.
3. **A new crate:** copy [templates/crate-spec.md](templates/crate-spec.md) to
   `specs/<crate>.md`, and add it to the [specs index](specs/README.md) and the crate map in
   [architecture.md](architecture.md).
4. **A new flow across crates:** describe it in the shape of
   [templates/flow-spec.md](templates/flow-spec.md), in `flows.md`.
5. **A choice that is hard to reverse, or that changes a rule or a dependency:** write an
   [ADR](adr/README.md). An accepted ADR is never rewritten; a new one supersedes it.

A spec's `Status` moves from Draft to Accepted to Implemented.
