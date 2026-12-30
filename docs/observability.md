# Observability

The providers trace through `tracing` and record metrics through the OpenTelemetry metrics API.
They export nothing themselves: install an OpenTelemetry SDK, for example with an OTLP exporter,
and a `tracing` subscriber, with the `tracing-opentelemetry` layer to send spans on.

Build on the `opentelemetry` version the providers use, 0.33, the same as sisa-caching: a second
version in the build has its own global providers, and the locks would record into the ones you
didn't install. Install the meter provider before building the first provider. Each provider
creates its instruments when it is built, from the meter provider installed at that time.

## Metrics

The meter is `sisa-lock`. Provider metrics carry `provider` (`redis` or `postgres`) and
`namespace`. The table-wide cleanup counter carries neither attribute.

| Metric | Type | Attributes | What it counts |
| --- | --- | --- | --- |
| `sisa.lock.acquired` | counter | | Acquires that took the lock, by `try_acquire` or `acquire` |
| `sisa.lock.not_acquired` | counter | | `try_acquire` calls that found the lock held, and `acquire` calls that waited it out without taking it |
| `sisa.lock.wait.duration` | histogram, seconds | `outcome`: `acquired`, `not_acquired` or `error` | How long each `acquire` waited; `try_acquire` doesn't wait and isn't recorded |
| `sisa.lock.lost` | counter | `reason`: `refused`, `timeout` or `expired` | Leases that ended before their release |
| `sisa.lock.errors` | counter | `operation`: `acquire`, `renew` or `release` | Backend calls that failed |
| `sisa.lock.leader.duration` | histogram, seconds | | Duration of each leadership term |
| `sisa.lock.leader.handovers` | counter | | Terms ended, including cancellation |
| `sisa.lock.cleanup.rows` | counter | No provider or namespace | Expired PostgreSQL rows deleted across the table |

`reason` says how a lease was lost:

- `refused`: the backend no longer had this holder, at a renewal or at the release. Another holder
  may have the lock, or an operator deleted it, or a failover lost it.
- `timeout`: renewals failed or didn't answer until a tenth of the TTL was left.
- `expired`: a lease taken `without_renewal` reached that point.

Lock names are not attributes. A name per tenant or per job would make a series for each, kept for
the life of the process; the spans carry the name instead. Keep namespaces a fixed set.

Worth an alert:

- `lost` above 0: holders stopped in the middle of their work. With `timeout`, the backend is slow
  or down, and `errors` with `operation=renew` grows too. With `refused`, look for a TTL shorter
  than a pause the process takes, such as a long GC or a blocked runtime thread, or a failover.
- `errors` above 0: the backend can't be reached, and acquires fail.
- `wait.duration` growing, or its `outcome=not_acquired` series growing: holders keep the
  lock longer than waiters wait.

## Spans

Every span is at `debug`, so a subscriber at `info` creates none of them.

| Span | Fields | Covers |
| --- | --- | --- |
| `lock try` | `lock`, `fence` once taken | One acquire call to the backend |
| `lock acquire` | `lock`, `fence` once taken | An `acquire`, with its tries and waits between them |
| `lock renew` | `lock`, `fence` | One renewal |
| `lock release` | `lock`, `fence` | One release, by `release` or a dropped guard |

`lock` is the full name, `{namespace}:{name}`. The renewal and release spans run on the guard's own
task, so they start new traces rather than joining the caller's.

## Logs

| Level | Message | Fields |
| --- | --- | --- |
| warn | `lock lost: the backend refused a renewal` | `lock`, `fence` |
| warn | `lock lost: the backend didn't renew it in time` | `lock`, `fence` |
| warn | `lock lost: its lease ran out before a renewal` | `lock`, `fence` |
| warn | `lock lost: a dropped lock's lease was over before its release` | `lock`, `fence` |
| warn | `a lock renewal failed` | `lock`, `fence`, `error`; retried until the margin |
| warn | `a dropped lock's release failed; its lease runs out instead` | `lock`, `fence`, `error` |
| warn | `the leader election failed; it keeps trying` | `lock`, `error`; once until it works again |
| warn | `the leader's lock wasn't released` | `lock`, `error` |
| warn | `the leader's task ignored its cancellation and was dropped` | `lock`, `fence` |
| warn | `the cleanup of expired leases failed` | `error`; tried again at its next time |
| warn | `a loaded value couldn't be encoded for the cache` | `cache` |
| warn | `a loaded value wasn't cached` | `cache`, `kind` |
| warn | `caching a loaded value timed out` | `cache` |

No metric, span or log carries a holder's owner token: anyone who has it can renew or release the
lock. The unit tests check that it never reaches a span or log.
