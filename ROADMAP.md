# Roadmap

The issues and their milestones show the work in progress. Each milestone is a release, and the
milestones on GitHub come from [.github/milestones.yml](.github/milestones.yml).

| Milestone | Status | Goal |
| --- | --- | --- |
| 0.1.0 | Next | First release on crates.io: locks on a Redis-family server (Redis, Valkey, Dragonfly, Garnet), with leases, renewal, loss detection and fencing tokens |
| 0.2.0 | Planned | Built on the Redis-family locks: leader election, loading a cold cache key once, and a readiness check |
| 0.3.0 | Planned | Locks on PostgreSQL: the lease table, advisory-lock helpers and the cleanup of expired leases, with the 0.2.0 helpers running on them too |

Redis-family backends come first, and are made to work well, helpers included, before anything
else: they serve the high-frequency efficiency locks, and they reuse the connections sisa-caching
already opens. PostgreSQL rolls out after, for locks that correctness depends on.

## Later

Ideas that wait until users ask for them:

- etcd and Kubernetes Lease backends, with etcd's revision as the fencing token.
- Redlock across independent Redis servers, for efficiency locks when one server isn't available
  enough.
- Waiting for replicas with `WAIT` before a Redis acquire counts, to narrow the failover window.
- A nightly chaos run of the contract suite under server restarts, pauses and network cuts.
- 1.0, once the scheduler and one leader-only worker run on these locks.
