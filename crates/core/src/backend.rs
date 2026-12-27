//! What a backend does for [`Locks`](crate::Locks): three owner-checked calls on the server.
//! Public for the backend crates, not part of the API.

use std::{
    fmt,
    hash::{BuildHasher, Hasher, RandomState},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use crate::{error::LockError, name::LockName};

/// The longest an acquire or a release waits for the backend's answer, whatever timeouts its
/// connection has.
pub(crate) const CALL_TIMEOUT: Duration = Duration::from_secs(5);

/// A 64-bit value no other call in this process returns, and no other process can guess:
/// SipHash of a counter, under a key the standard library seeds from the system's randomness.
fn unique_u64() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    hasher.finish()
}

/// A number in `0..bound`, for jitter. `bound` must not be 0.
pub(crate) fn random_below(bound: u64) -> u64 {
    unique_u64() % bound
}

/// The token that marks one acquire as the holder: 128 random bits as 32 hex digits. Renew and
/// release send it, and the backend acts only when it still matches. It never reaches a log, an
/// error or `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct Owner(String);

impl Owner {
    /// A token no other acquire has.
    pub fn new() -> Self {
        Self(format!("{:016x}{:016x}", unique_u64(), unique_u64()))
    }

    /// The token, for the backend to send.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

// A fresh token, as `new` gives.
impl Default for Owner {
    fn default() -> Self {
        Self::new()
    }
}

// Redacted: a token that leaks lets another process renew or release the lock.
impl fmt::Debug for Owner {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Owner(..)")
    }
}

/// A server that holds leases. Each call is one atomic step on the server, and renew and release
/// act only while `owner` still holds the lease.
pub trait LockBackend: Send + Sync + 'static {
    /// The `provider` attribute of the metrics, such as `redis`.
    const PROVIDER: &'static str;

    /// Probe connectivity without taking a lease.
    fn ping(&self) -> impl Future<Output = Result<(), LockError>> + Send {
        async { Err(LockError::backend("backend does not support readiness")) }
    }

    /// Takes `name` for `owner` for `ttl` if nobody holds it, and returns the lock's next fence:
    /// higher than every fence any earlier acquire of `name` returned. `None` when another owner
    /// holds it. When `owner` holds it already, because the connection sent the call twice, it
    /// takes the lease again rather than returning `None`.
    fn acquire(
        &self,
        name: &LockName,
        owner: &Owner,
        ttl: Duration,
    ) -> impl Future<Output = Result<Option<u64>, LockError>> + Send;

    /// Extends `owner`'s lease on `name` to `ttl` from now. `false` when `owner` no longer holds
    /// it.
    fn renew(
        &self,
        name: &LockName,
        owner: &Owner,
        ttl: Duration,
    ) -> impl Future<Output = Result<bool, LockError>> + Send;

    /// Ends `owner`'s lease on `name`. `false` when `owner` no longer held it.
    fn release(
        &self,
        name: &LockName,
        owner: &Owner,
    ) -> impl Future<Output = Result<bool, LockError>> + Send;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_owner_is_new() {
        let first = Owner::new();
        let second = Owner::new();

        assert_ne!(first, second);
        assert_eq!(first.as_str().len(), 32);
    }

    #[test]
    fn an_owner_never_shows_in_debug() {
        let owner = Owner::new();

        assert!(!format!("{owner:?}").contains(owner.as_str()));
    }
}
