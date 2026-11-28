# Formats

What another language reads or writes to take part in the same locks. These are public API: a
change to any of them is breaking.

## Lock names

A full lock name is `{namespace}:{name}`: the provider's namespace, a colon, and the name the
caller passed. Each part, and the whole, is 1 to 512 bytes of UTF-8 with no whitespace, no
control characters and no `{` or `}`: Redis reads braces as a hash tag, and the key already puts
the name inside one.

## Redis

Each lock is two keys. Both carry the full name as their hash tag, so they live in one slot on a
cluster and one script can touch both.

| Key | Type | Value | Expiry |
| --- | --- | --- | --- |
| `sisa-lock:{<full name>}` | string | The holder's owner token: 32 lowercase hex digits | The lease's TTL, as `PX` |
| `sisa-lock:{<full name>}:fence` | string | The last fence, a decimal integer | None |

For example, `billing`'s lock `tenant-7:invoice-run` is `sisa-lock:{billing:tenant-7:invoice-run}`
and `sisa-lock:{billing:tenant-7:invoice-run}:fence`.

Each step is one Lua script, so it is atomic on the server:

| Step | Script | Returns |
| --- | --- | --- |
| Acquire | `SET lock owner NX PX ttl`; only if it set the key, `INCR fence` | The new fence, or nil when another owner holds the lock |
| Renew | If `GET lock` is the owner, `PEXPIRE lock ttl` | 1, or 0 when the owner no longer holds it |
| Release | If `GET lock` is the owner, `DEL lock` | 1, or 0 when the owner no longer holds it |

TTLs are whole milliseconds, at least 1. An owner token is new for each acquire; a client in
another language should make its own from 128 random bits and never reuse one. The fence key never
expires, so fences keep increasing across holders; deleting it restarts them at 1.

## PostgreSQL

Planned for 0.3.0: the `sisa_locks (name, owner, fence, expires_at)` table, the `sisa_lock_fence`
sequence, and the hash from a lock name to an advisory-lock id. This section will hold them once
they exist.
