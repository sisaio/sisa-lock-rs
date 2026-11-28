# Security

## Reporting

Report a vulnerability privately through
[GitHub security advisories](https://github.com/sisaio/sisa-lock-rs/security/advisories/new),
not in a public issue.

## Supported versions

| Version | Security fixes |
| --- | --- |
| The latest 0.x minor release | Yes, as a patch release of that minor |
| Older releases | No: upgrade to the latest minor |

## After you report

- You get a first answer within 7 days.
- We confirm the problem with you, agree on a fix, and keep the advisory private until the fixed
  release is on crates.io.
- The fix ships as a patch release, and the advisory is published with it, crediting you unless
  you'd rather not be named.

## What counts

An owner token, a connection URL or a password reaching a log, an error message, a metric or a
`Debug` output is a vulnerability: a leaked owner token lets another process renew or release a
lock it doesn't hold. Two holders of one lock at once, where the docs promise exclusion, is a bug
to report the same way. A Redis lock lost in a failover is a documented limit, not a
vulnerability: Redis locks are for efficiency only.
