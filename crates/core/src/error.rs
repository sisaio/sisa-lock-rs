//! The errors every provider returns.

use std::{error::Error, time::Duration};

/// What went wrong with a lock. Each variant names the lock or the setting it is about, never an
/// owner token.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LockError {
    /// A lock name or namespace that isn't allowed.
    #[error("invalid lock name `{name}`: {reason}")]
    InvalidName {
        /// The name as given.
        name: String,
        /// Why it isn't allowed.
        reason: &'static str,
    },

    /// A setting or option that can't work, such as a TTL of 0.
    #[error("invalid lock setting `{field}`: {reason}")]
    InvalidSettings {
        /// The setting or option.
        field: &'static str,
        /// Why it can't work, and what to set instead.
        reason: String,
    },

    /// Another holder kept the lock for as long as `acquire` waited.
    #[error("lock `{name}` is held by another holder; waited {waited:?}")]
    NotAcquired {
        /// The lock's full name, with its namespace.
        name: String,
        /// How long `acquire` waited.
        waited: Duration,
    },

    /// The lease ended before `release`: a renewal was refused, or the backend didn't answer in
    /// time. Another holder may have the lock now.
    #[error("lock `{name}` was lost before it was released")]
    Lost {
        /// The lock's full name, with its namespace.
        name: String,
    },

    /// The backend failed or couldn't be reached.
    #[error("the lock backend failed")]
    Backend(#[source] Box<dyn Error + Send + Sync>),
}

impl LockError {
    /// A backend error, for the backend crates.
    pub fn backend(source: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        Self::Backend(source.into())
    }

    /// The backend didn't answer `operation` in time.
    pub(crate) fn no_answer(operation: &'static str) -> Self {
        Self::backend(format!("the backend didn't answer the {operation} in time"))
    }

    pub(crate) fn invalid_settings(field: &'static str, reason: impl Into<String>) -> Self {
        Self::InvalidSettings {
            field,
            reason: reason.into(),
        }
    }
}
