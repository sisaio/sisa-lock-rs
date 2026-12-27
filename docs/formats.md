# Formats

What another language reads or writes to take part in the same locks. These are public API: a
change to any of them is breaking.

## Lock names

A full lock name is `{namespace}:{name}`: the provider's namespace, a colon, and the name the
caller passed. Each part, and the whole, is 1 to 512 bytes of UTF-8 with no whitespace, no
control characters and no `{` or `}`: Redis reads braces as a hash tag, and the key already puts
the last level inside one. The levels, the pieces between `:`, are never empty, so a part can't
start or end with `:` or hold `::`.

The namespace isn't marked off from the name: `c` in the namespace `a:b` is the same lock as `b:c`
in the namespace `a`. Nothing is added in front of the name in a key, so the namespace is what keeps a service's locks
apart from its other keys. Name it for the locks, such as `<app>:lock`.

## Redis

Each lock is two keys: the full name with its last level in braces, and that key with `:fence`.
Both carry the last level as their hash tag, so they live in one slot on a cluster and one script
can touch both. Only the last level is in braces, so key browsers that split on `:` show the
name's levels as folders.

| Key | Type | Value | Expiry |
| --- | --- | --- | --- |
| `<parent>:{<last>}` | string | The holder's owner token: 32 lowercase hex digits | The lease's TTL, as `PX` |
| `<parent>:{<last>}:fence` | string | The last fence, a decimal integer | None |

`<last>` is the full name's last level and `<parent>` every level before it. For example,
`billing:lock`'s lock `tenant-7:invoice-run` is `billing:lock:tenant-7:{invoice-run}` and
`billing:lock:tenant-7:{invoice-run}:fence`.

Each step is one Lua script, so it is atomic on the server. Garnet needs a
[flag](compatibility.md#garnet) for that:

| Step | Script | Returns |
| --- | --- | --- |
| Acquire | `SET lock owner NX PX ttl`, or `PEXPIRE lock ttl` if `GET lock` is the owner already, then `INCR fence`; if that fails, `DEL lock` | The new fence, or nil when another owner holds the lock |
| Renew | If `GET lock` is the owner, `PEXPIRE lock ttl` | 1, or 0 when the owner no longer holds it |
| Release | If `GET lock` is the owner, `DEL lock` | 1, or 0 when the owner no longer holds it |

At and above 2^53, the script returns the decimal bytes from `GET fence` to preserve
precision. Grant `GET` on both keys. Failure to read the fence also deletes the lease.

TTLs are whole milliseconds, at least 1. An owner token is new for each acquire; a client in
another language should make its own from 128 random bits and never reuse one. The fence key never
expires, so fences keep increasing across holders; deleting it restarts them at 1.

Cache fills reserve `cache:` within the lock namespace. Hash the formatted store key's UTF-8
bytes with SipHash-2-4 and zero keys. Append the result as 16 lowercase hexadecimal digits
to that prefix before applying the Redis key rules above. See [ADR 0006](adr/0006-locked-cache.md).

On a confirmed miss, the cache server checks absence and writes a sisa-caching-redis
0.4 hash in one Lua script. The key is the formatted store key. The fields are `value`
(JSON), `created_at` (Unix milliseconds) and `ttl_ms` (positive milliseconds rounded up).
The script applies `PEXPIRE` with that TTL. An existing key retains its value and expiry.
Grant the script `EXISTS`, `HSET`, `PEXPIRE` and `DEL`. It checks expiry permission when
the Redis ACL API is available and deletes a newly written hash if applying expiry fails.

## PostgreSQL

The [migration](../crates/postgres/migrations/202612270001_leases.sql) creates
`sisa_locks` and the shared bigint sequence `sisa_lock_fence`.

| Column | Type | Meaning |
| --- | --- | --- |
| `name` | text, C collation, primary key | Full name, including the namespace |
| `owner` | text, C collation | 32 lowercase hex digits unique to the acquire |
| `fence` | bigint | Positive sequence value, with gaps allowed |
| `expires_at` | timestamptz | Expiry by the database clock |

Take the transaction advisory lock before allocating the fence. Upsert only for an expired
row or the same owner. Commit before using the fence. Renew and delete only live rows for
the matching owner. Keep the sequence at `CACHE 1 NO CYCLE` across cleanups and deployments.
A cached range per session could issue lower values after a higher one was observed.

The advisory key is SipHash-2-4 with both 64-bit key words zero. Hash the full name's UTF-8
bytes without a length prefix, terminator or normalization. Interpret the result as a signed
two's complement 64-bit integer. For `app:job` the key is `-6661928062730960177`.
Cleanup reserves the separate two-integer advisory key `(1936289633, 1)`.
