# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.0](https://github.com/sisaio/sisa-lock-rs/releases/tag/v0.1.0) - 2026-12-28

### Added

- add PostgreSQL locks, leader election, cache fills and readiness
- expose the readiness check through `sisa-healthz-core` 0.1.0 with the `health` feature
- *(redis)* [**breaking**] hash-tag only a lock name's last level in its keys
- *(facade)* add the sisa-lock crate and build the provider from settings
- *(core)* record lock metrics and spans
- *(core)* add the lock contract and guards that renew their lease

### Fixed

- preserve cleanup errors and undo failed fence reads
- release local locks on fallback and clean up late leases
- check leadership before polling and keep fallback loads local
- *(core)* log a dropped guard's lost lease as lost
- *(core)* leave no lock behind and report every loss

### Other

- Initial commit
