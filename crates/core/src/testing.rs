//! A backend in memory for the unit tests, with its leases on Tokio's clock and switches that
//! make renewals fail or hang.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use tokio::time::Instant;

use crate::{
    backend::{LockBackend, Owner},
    error::LockError,
    name::LockName,
};

#[derive(Default)]
struct State {
    /// Each held lock's owner and when its lease ends.
    leases: HashMap<String, (Owner, Instant)>,
    /// The last fence of each lock name.
    fences: HashMap<String, u64>,
}

/// What a test can change and count, shared with the backend the provider owns.
#[derive(Default)]
pub(crate) struct Switches {
    /// Renewals fail with an error.
    pub(crate) renew_fails: AtomicBool,
    /// Renewals never answer.
    pub(crate) renew_hangs: AtomicBool,
    pub(crate) renewals: AtomicUsize,
    pub(crate) releases: AtomicUsize,
}

#[derive(Clone, Default)]
pub(crate) struct MemoryBackend {
    state: Arc<Mutex<State>>,
    pub(crate) switches: Arc<Switches>,
}

impl MemoryBackend {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `name` has a live lease.
    pub(crate) fn is_held(&self, name: &str) -> bool {
        self.state()
            .leases
            .get(name)
            .is_some_and(|(_, ends)| *ends > Instant::now())
    }

    /// The owner token of `name`'s holder, for tests that check it never shows.
    pub(crate) fn owner_of(&self, name: &str) -> Option<String> {
        self.state()
            .leases
            .get(name)
            .map(|(owner, _)| owner.as_str().to_owned())
    }

    /// Takes `name` from its holder, as an operator deleting the key would.
    pub(crate) fn steal(&self, name: &str) {
        self.state().leases.remove(name);
    }
}

// Leases in a map, each step under one lock, like one script on a server.
impl LockBackend for MemoryBackend {
    const PROVIDER: &'static str = "memory";

    async fn acquire(
        &self,
        name: &LockName,
        owner: &Owner,
        ttl: Duration,
    ) -> Result<Option<u64>, LockError> {
        let now = Instant::now();
        let mut state = self.state();

        if state
            .leases
            .get(&**name)
            .is_some_and(|(_, ends)| *ends > now)
        {
            return Ok(None);
        }

        state
            .leases
            .insert(name.to_string(), (owner.clone(), now + ttl));
        let fence = state.fences.entry(name.to_string()).or_default();
        *fence += 1;
        Ok(Some(*fence))
    }

    async fn renew(
        &self,
        name: &LockName,
        owner: &Owner,
        ttl: Duration,
    ) -> Result<bool, LockError> {
        self.switches.renewals.fetch_add(1, Ordering::Relaxed);

        if self.switches.renew_hangs.load(Ordering::Relaxed) {
            std::future::pending::<()>().await;
        }
        if self.switches.renew_fails.load(Ordering::Relaxed) {
            return Err(LockError::backend("connection refused"));
        }

        let now = Instant::now();
        let mut state = self.state();
        match state.leases.get_mut(&**name) {
            Some((holder, ends)) if holder == owner && *ends > now => {
                *ends = now + ttl;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    async fn release(&self, name: &LockName, owner: &Owner) -> Result<bool, LockError> {
        self.switches.releases.fetch_add(1, Ordering::Relaxed);

        let mut state = self.state();
        if state
            .leases
            .get(&**name)
            .is_some_and(|(holder, _)| holder == owner)
        {
            state.leases.remove(&**name);
            Ok(true)
        } else {
            Ok(false)
        }
    }
}
