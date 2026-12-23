//! The three Lua scripts a lock runs on the server, and the keys they use.

use std::{fmt, time::Duration};

use redis::Script;
use sisa_caching_redis::RedisConnection;
use sisa_lock_core::{
    LockError, LockName,
    backend::{LockBackend, Owner},
};

/// Unless another owner holds the lock key, increments the fence key and sets the lock key to the
/// owner with a TTL, in one step on the server. Returns the new fence, or nil when another owner
/// holds it.
///
/// The same owner takes it again, since a cluster connection sends a script twice when its reply
/// is lost. The fence comes first, so when it fails no lock is left behind.
const ACQUIRE: &str = r"
local holder = redis.call('GET', KEYS[1])
if holder and holder ~= ARGV[1] then
  return false
end
local fence = redis.call('INCR', KEYS[2])
redis.call('SET', KEYS[1], ARGV[1], 'PX', ARGV[2])
return fence
";

/// Extends the lock key's TTL only while it still holds the owner. Returns 1, or 0 when it
/// doesn't.
const RENEW: &str = r"
if redis.call('GET', KEYS[1]) == ARGV[1] then
  return redis.call('PEXPIRE', KEYS[1], ARGV[2])
end
return 0
";

/// Deletes the lock key only while it still holds the owner. Returns 1, or 0 when it doesn't.
const RELEASE: &str = r"
if redis.call('GET', KEYS[1]) == ARGV[1] then
  return redis.call('DEL', KEYS[1])
end
return 0
";

/// The key that holds the lock's owner while it is held: the full name with its last level as the
/// hash tag, such as `app:lock:job:{expire-passes}`. Only the last level is in braces, so key
/// browsers that split on `:` show the name's levels as folders.
pub(crate) fn lock_key(name: &str) -> String {
    // A full name always holds the `:` after its namespace, and no level is empty.
    let (parent, last) = name.rsplit_once(':').unwrap_or(("", name));
    format!("{parent}:{{{last}}}")
}

/// The key that holds the lock's last fence, which never expires: the lock key and `:fence`.
/// The shared hash tag puts it in the lock key's slot, so one script can touch both on a cluster.
pub(crate) fn fence_key(name: &str) -> String {
    format!("{}:fence", lock_key(name))
}

/// A TTL in whole milliseconds, at least 1, as `PX` and `PEXPIRE` take it.
fn millis(ttl: Duration) -> u64 {
    u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX).max(1)
}

/// The scripts on one connection. Each call runs on a clone of the connection, which shares the
/// one underneath.
pub struct RedisBackend<C> {
    connection: C,
    acquire: Script,
    renew: Script,
    release: Script,
}

impl<C: RedisConnection> RedisBackend<C> {
    pub(crate) fn new(connection: C) -> Self {
        Self {
            connection,
            acquire: Script::new(ACQUIRE),
            renew: Script::new(RENEW),
            release: Script::new(RELEASE),
        }
    }

    /// A connection of this backend's, for tests and the backend crate's own calls.
    pub fn connection(&self) -> C {
        self.connection.clone()
    }
}

// The connection isn't shown: it may hold a password.
impl<C> fmt::Debug for RedisBackend<C> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RedisBackend")
            .finish_non_exhaustive()
    }
}

// Each call is one script, which the server runs as one step.
impl<C: RedisConnection> LockBackend for RedisBackend<C> {
    const PROVIDER: &'static str = "redis";

    async fn acquire(
        &self,
        name: &LockName,
        owner: &Owner,
        ttl: Duration,
    ) -> Result<Option<u64>, LockError> {
        let mut connection = self.connection();
        let fence: Option<u64> = self
            .acquire
            .key(lock_key(name))
            .key(fence_key(name))
            .arg(owner.as_str())
            .arg(millis(ttl))
            .invoke_async(&mut connection)
            .await
            .map_err(LockError::backend)?;

        Ok(fence)
    }

    async fn renew(
        &self,
        name: &LockName,
        owner: &Owner,
        ttl: Duration,
    ) -> Result<bool, LockError> {
        let mut connection = self.connection();

        self.renew
            .key(lock_key(name))
            .arg(owner.as_str())
            .arg(millis(ttl))
            .invoke_async(&mut connection)
            .await
            .map_err(LockError::backend)
    }

    async fn release(&self, name: &LockName, owner: &Owner) -> Result<bool, LockError> {
        let mut connection = self.connection();

        self.release
            .key(lock_key(name))
            .arg(owner.as_str())
            .invoke_async(&mut connection)
            .await
            .map_err(LockError::backend)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_keys_share_the_last_levels_hash_tag() {
        assert_eq!(lock_key("app:job"), "app:{job}");
        assert_eq!(fence_key("app:job"), "app:{job}:fence");
        assert_eq!(
            lock_key("app:lock:job:expire-passes"),
            "app:lock:job:{expire-passes}"
        );
        assert_eq!(
            fence_key("app:lock:job:expire-passes"),
            "app:lock:job:{expire-passes}:fence"
        );
    }

    #[test]
    fn a_ttl_under_a_millisecond_is_one() {
        assert_eq!(millis(Duration::from_micros(10)), 1);
        assert_eq!(millis(Duration::from_secs(30)), 30_000);
    }
}
