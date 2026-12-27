//! The `[lock]` settings a service reads from its config, and the options of one acquire.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::LockError;

/// The longest a lease or a wait may be: one day. A longer lease outlives most crashes it is
/// meant to survive; take a shorter one and let the guard renew it.
pub const MAX_DURATION: Duration = Duration::from_secs(24 * 60 * 60);

/// The backend a service's locks live on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ProviderKind {
    /// A Redis-family server: Redis, Valkey, Dragonfly or Garnet.
    Redis,
    /// PostgreSQL table leases.
    Postgres,
}

/// How `acquire` waits for a lock another holder has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct AcquireSettings {
    /// How long `acquire` waits by default, in milliseconds. 0, the default, tries once.
    pub wait_ms: u64,
    /// How long `acquire` sleeps between tries while it waits, in milliseconds, give or take half
    /// of it at random so waiters don't retry in step. 200 by default.
    pub poll_ms: u64,
}

// Try once, and retry every 200 ms when told to wait.
impl Default for AcquireSettings {
    fn default() -> Self {
        Self {
            wait_ms: 0,
            poll_ms: 200,
        }
    }
}

/// The `[lock]` section of a service's config. Every field has a default, so an empty section
/// works; build it in code from `default()` and set the fields you need.
///
/// ```
/// use sisa_lock_core::LockSettings;
///
/// let settings: LockSettings = serde_json::from_str(r#"{ "provider": "redis" }"#)?;
/// assert_eq!(settings.default_ttl_ms, 30_000);
/// assert_eq!(settings.acquire.poll_ms, 200);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct LockSettings {
    /// The backend, for the `sisa-lock` crate to build. `None` until set.
    pub provider: Option<ProviderKind>,
    /// The prefix of every lock name, usually the service's name. `None` until set; the
    /// `sisa-lock` crate needs it.
    pub namespace: Option<String>,
    /// How long a lease lasts unless an acquire says otherwise, in milliseconds. 30 000 by
    /// default.
    pub default_ttl_ms: u64,
    /// How often a held lease is renewed, in milliseconds. `None`, the default, renews every
    /// third of the lease's TTL.
    pub renew_every_ms: Option<u64>,
    /// How `acquire` waits.
    pub acquire: AcquireSettings,
}

// No backend or namespace yet, 30 s leases renewed every 10 s, and `acquire` tries once.
impl Default for LockSettings {
    fn default() -> Self {
        Self {
            provider: None,
            namespace: None,
            default_ttl_ms: 30_000,
            renew_every_ms: None,
            acquire: AcquireSettings::default(),
        }
    }
}

impl LockSettings {
    /// Fails on a setting that can't work.
    pub fn check(&self) -> Result<(), LockError> {
        check_duration(
            "default_ttl_ms",
            Duration::from_millis(self.default_ttl_ms),
            false,
        )?;
        check_duration(
            "acquire.wait_ms",
            Duration::from_millis(self.acquire.wait_ms),
            true,
        )?;
        check_duration(
            "acquire.poll_ms",
            Duration::from_millis(self.acquire.poll_ms),
            false,
        )?;

        if let Some(every) = self.renew_every_ms {
            check_duration("renew_every_ms", Duration::from_millis(every), false)?;
        }

        LockOptions::from_settings(self).renewal()?;
        Ok(())
    }

    /// The options of an acquire that names none.
    pub fn options(&self) -> LockOptions {
        LockOptions::from_settings(self)
    }

    pub(crate) fn poll(&self) -> Duration {
        Duration::from_millis(self.acquire.poll_ms)
    }
}

/// Fails when `duration` is over [`MAX_DURATION`], or is 0 and `zero_ok` is false.
fn check_duration(field: &'static str, duration: Duration, zero_ok: bool) -> Result<(), LockError> {
    if duration.is_zero() && !zero_ok {
        Err(LockError::invalid_settings(field, "is 0"))
    } else if duration > MAX_DURATION {
        Err(LockError::invalid_settings(field, "is over one day"))
    } else {
        Ok(())
    }
}

/// How one acquire takes its lock: the lease's TTL, how long to wait for another holder, and
/// whether the guard renews the lease while it is held.
///
/// ```
/// use std::time::Duration;
/// use sisa_lock_core::LockOptions;
///
/// let options = LockOptions::lease(Duration::from_secs(30)).with_wait(Duration::from_secs(5));
/// assert!(options.renew);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct LockOptions {
    /// How long the lease lasts unless renewed. The backend expires it after this long, so a
    /// holder that crashes frees the lock by then.
    pub ttl: Duration,
    /// How long `acquire` waits for another holder to let go. 0 tries once.
    pub wait: Duration,
    /// Whether the guard renews the lease while it is held. Without renewal the guard reports the
    /// lock lost shortly before its TTL ends.
    pub renew: bool,
    /// How often the guard renews. `None` renews every third of the TTL.
    pub renew_every: Option<Duration>,
}

// A 30 s lease, renewed every 10 s, tried once.
impl Default for LockOptions {
    fn default() -> Self {
        Self::lease(Duration::from_secs(30))
    }
}

impl LockOptions {
    /// A lease of `ttl`, renewed every third of it, tried once.
    pub fn lease(ttl: Duration) -> Self {
        Self {
            ttl,
            wait: Duration::ZERO,
            renew: true,
            renew_every: None,
        }
    }

    /// The same options, waiting up to `wait` for the lock.
    pub fn with_wait(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    /// The same options, with a lease the guard doesn't renew.
    pub fn without_renewal(mut self) -> Self {
        self.renew = false;
        self
    }

    fn from_settings(settings: &LockSettings) -> Self {
        Self {
            ttl: Duration::from_millis(settings.default_ttl_ms),
            wait: Duration::from_millis(settings.acquire.wait_ms),
            renew: true,
            renew_every: settings.renew_every_ms.map(Duration::from_millis),
        }
    }

    /// How long before the TTL ends the guard reports a lease it couldn't renew as lost: a tenth
    /// of the TTL, so a holder stops before another can have taken over.
    pub(crate) fn margin(&self) -> Duration {
        self.ttl / 10
    }

    /// How often to renew, or `None` without renewal. Fails on options that can't work: a TTL of
    /// 0 or over a day, or a renewal too slow to beat the margin.
    pub(crate) fn renewal(&self) -> Result<Option<Duration>, LockError> {
        check_duration("ttl", self.ttl, false)?;
        check_duration("wait", self.wait, true)?;

        if !self.renew {
            return Ok(None);
        }

        let every = self.renew_every.unwrap_or(self.ttl / 3);
        if every.is_zero() || every >= self.ttl - self.margin() {
            return Err(LockError::invalid_settings(
                "renew_every",
                format!(
                    "is {every:?}, which can't renew a {:?} lease before it is reported lost; \
                     renew more often than every nine tenths of the TTL",
                    self.ttl
                ),
            ));
        }

        Ok(Some(every))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_with_only_a_provider_get_every_default() {
        let settings: LockSettings = serde_json::from_str(r#"{ "provider": "redis" }"#).unwrap();

        assert_eq!(
            settings,
            LockSettings {
                provider: Some(ProviderKind::Redis),
                ..LockSettings::default()
            }
        );
        assert_eq!(settings.default_ttl_ms, 30_000);
        assert_eq!(settings.renew_every_ms, None);
        assert_eq!(
            settings.acquire,
            AcquireSettings {
                wait_ms: 0,
                poll_ms: 200
            }
        );
        settings.check().unwrap();
    }

    #[test]
    fn a_misspelled_setting_fails_to_parse() {
        let parsed = serde_json::from_str::<LockSettings>(r#"{ "default_tll_ms": 5 }"#);

        assert!(parsed.is_err());
    }

    #[test]
    fn default_options_renew_every_third_of_the_ttl() {
        let options = LockSettings::default().options();

        assert_eq!(options.ttl, Duration::from_secs(30));
        assert_eq!(options.renewal().unwrap(), Some(Duration::from_secs(10)));
    }

    #[test]
    fn a_zero_ttl_is_refused() {
        let options = LockOptions::lease(Duration::ZERO);

        assert!(matches!(
            options.renewal(),
            Err(LockError::InvalidSettings { field: "ttl", .. })
        ));
    }

    #[test]
    fn a_renewal_slower_than_the_margin_is_refused() {
        let mut settings = LockSettings {
            default_ttl_ms: 1_000,
            renew_every_ms: Some(900),
            ..LockSettings::default()
        };

        assert!(settings.check().is_err());

        settings.renew_every_ms = Some(899);
        settings.check().unwrap();
    }

    #[test]
    fn options_without_renewal_have_no_period() {
        let options = LockOptions::lease(Duration::from_secs(1)).without_renewal();

        assert_eq!(options.renewal().unwrap(), None);
    }
}
