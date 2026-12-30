# Roadmap

What shipped is in the [changelog](CHANGELOG.md). The issues and their milestones show the work in
progress. Each milestone is a release, and the milestones on GitHub come from
[.github/milestones.yml](.github/milestones.yml).

| Milestone | Status | Goal |
| --- | --- | --- |
| 0.1.0 | Released | Locks on a Redis-family server (Redis, Valkey, Dragonfly, Garnet) and in PostgreSQL, with leases, renewal, loss detection and fencing tokens; leader election, shared cache fills and a readiness check |
| 0.2.0 | Next | Picked from the list below, as users ask for it |

## Later

Ideas that wait until users ask for them:

- etcd and Kubernetes Lease backends, with etcd's revision as the fencing token.
- Redlock across independent Redis servers, for efficiency locks when one server isn't available
  enough.
- Waiting for replicas with `WAIT` before a Redis acquire counts, to narrow the failover window.
- A nightly chaos run of the contract suite under server restarts, pauses and network cuts.
- 1.0, once the scheduler and one leader-only worker run on these locks.
