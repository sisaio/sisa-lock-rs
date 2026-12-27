//! Distributed locks on a Redis-family server: Redis, Valkey, Dragonfly, Garnet, or anything that
//! runs the same commands and Lua scripts.
//!
//! These locks are for efficiency: not doing the same work twice, not loading the same cold key
//! from ten instances at once. Replication is asynchronous, so a failover can lose a lock silently:
//! the replica that takes over may not have seen it, and a second holder gets it while the first
//! still runs. Each guard's fence still increases, but only when the fence key reached the
//! replica, so when correctness depends on the lock, use a backend whose fence survives failover.
//!
//! The server must not evict keys (`maxmemory-policy noeviction`): any other policy can delete a
//! held lock once the server is full, and give it to a second holder. Check it before sharing a
//! cache's server.
//!
//! Each lock is two keys, which other languages can read and take part in:
//!
//! | Key | Value |
//! | --- | --- |
//! | `<parent>:{<last>}` | The holder's owner token, with the lease's TTL as the key's `PX` |
//! | `<parent>:{<last>}:fence` | The last fence, an integer incremented by each acquire; never expires |
//!
//! `<last>` is the last level of the full lock name, `{namespace}:{name}`, and `<parent>` every
//! level before it: `app:lock`'s lock `job:expire-passes` is `app:lock:job:{expire-passes}`. Only the
//! last level is the hash tag, so key browsers show the levels as folders, and both keys share it,
//! so the scripts run on Cluster. Nothing else is added: the namespace keeps a service's locks
//! apart from its other keys, so name it for its locks, such as `<app>:lock`. An acquire is `INCR fence` and
//! `SET lock owner PX ttl`, unless another owner holds the lock, in one script; renew and release compare the owner before `PEXPIRE` or `DEL`.
//!
//! ```no_run
//! use std::time::Duration;
//! use sisa_lock_core::{LockOptions, LockProvider};
//! use sisa_lock_redis::RedisLocks;
//!
//! # async fn example() -> Result<(), sisa_lock_core::LockError> {
//! let locks = RedisLocks::connect("billing", "redis://127.0.0.1:6379").await?;
//! let options = LockOptions::lease(Duration::from_secs(10));
//!
//! if let Some(guard) = locks.try_acquire("tenant-7:invoice-run", &options).await? {
//!     // ... the work ...
//!     guard.release().await?;
//! }
//! # Ok(())
//! # }
//! ```
//!
//! For Cluster, Sentinel, TLS or a connection the service already has, build one with the
//! connections of [`sisa_caching_redis`] and pass it to [`RedisLocks::new`]: a service then shares
//! one Redis client between its cache and its locks.
//!
//! `rediss://` URLs need one of two features: `tls-rustls`, for rustls with the system's root
//! certificates, or `tls-native-tls`, for the system's TLS library. Which servers and setups are
//! tested, and what a lock sees through a failover, is in
//! [the compatibility notes](https://github.com/sisaio/sisa-lock-rs/blob/main/docs/compatibility.md).

mod backend;

use std::fmt;

use redis::{Client, aio::ConnectionManager};
use sisa_caching_redis::{RedisConnection, connection_config};
use sisa_lock_core::{
    LockError, LockFuture, LockGuard, LockOptions, LockProvider, LockSettings, Locks,
    sealed::Sealed,
};

#[doc(hidden)]
pub use backend::RedisBackend;
/// The redis-rs crate this one is built on, for building connections without depending on it.
pub use redis;
/// The crate whose connections this one runs on: [`ConnectionManager`] for one server, and
/// redis-rs's cluster connection or its [`SentinelConnection`](sisa_caching_redis::SentinelConnection).
pub use sisa_caching_redis;

/// Locks on a Redis-family server, named `{namespace}:{name}`.
pub struct RedisLocks<C = ConnectionManager> {
    locks: Locks<RedisBackend<C>>,
}

impl RedisLocks<ConnectionManager> {
    /// Locks on the server at `url`, over a connection that reconnects by itself, with
    /// sisa-caching-redis's [`connection_config`]: while the server is down, a call fails at once
    /// instead of retrying. `rediss://` URLs need the `tls-rustls` or `tls-native-tls` feature.
    pub async fn connect(namespace: &str, url: &str) -> Result<Self, LockError> {
        let client = Client::open(url).map_err(LockError::backend)?;
        let connection = ConnectionManager::new_with_config(client, connection_config())
            .await
            .map_err(LockError::backend)?;

        Self::new(namespace, connection)
    }
}

impl<C: RedisConnection> RedisLocks<C> {
    /// Locks in `namespace` on `connection`, with the default settings.
    pub fn new(namespace: &str, connection: C) -> Result<Self, LockError> {
        Ok(Self {
            locks: Locks::new(namespace, RedisBackend::new(connection))?,
        })
    }

    /// The same locks with `settings`, which set the defaults of [`options`](Self::options) and
    /// how often `acquire` retries.
    pub fn with_settings(self, settings: LockSettings) -> Result<Self, LockError> {
        Ok(Self {
            locks: self.locks.with_settings(settings)?,
        })
    }

    /// The namespace in front of every lock name.
    pub fn namespace(&self) -> &str {
        self.locks.namespace()
    }

    /// The settings.
    pub fn settings(&self) -> &LockSettings {
        self.locks.settings()
    }

    /// The options the settings give: their TTL, wait and renewal.
    pub fn options(&self) -> LockOptions {
        self.locks.options()
    }

    /// The backend, for tests.
    #[doc(hidden)]
    pub fn backend(&self) -> &RedisBackend<C> {
        self.locks.backend()
    }
}

// The namespace and settings; never the connection.
impl<C> fmt::Debug for RedisLocks<C> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RedisLocks")
            .field("locks", &self.locks)
            .finish()
    }
}

// One of the providers this workspace ships.
impl<C: RedisConnection> Sealed for RedisLocks<C> {}

// The locks of `Locks`, on the Redis scripts.
impl<C: RedisConnection> LockProvider for RedisLocks<C> {
    fn ping(&self) -> LockFuture<'_, ()> {
        self.locks.ping()
    }

    fn try_acquire<'call>(
        &'call self,
        name: &'call str,
        options: &'call LockOptions,
    ) -> LockFuture<'call, Option<LockGuard>> {
        self.locks.try_acquire(name, options)
    }

    fn acquire<'call>(
        &'call self,
        name: &'call str,
        options: &'call LockOptions,
    ) -> LockFuture<'call, LockGuard> {
        self.locks.acquire(name, options)
    }

    fn options(&self) -> LockOptions {
        self.locks.options()
    }
}
