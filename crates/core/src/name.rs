//! Lock names: checked once, then shared by the guard and its renewal task.

use std::{fmt, ops::Deref, sync::Arc};

use crate::error::LockError;

/// The longest a full lock name, namespace included, may be, in bytes.
pub const MAX_NAME_LEN: usize = 512;

/// Fails when `name` can't be a lock name or a part of one.
fn check(name: &str) -> Result<(), LockError> {
    let reason = if name.is_empty() {
        "is empty"
    } else if name.len() > MAX_NAME_LEN {
        "is longer than 512 bytes"
    } else if name
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        "holds whitespace or a control character"
    } else if name.contains(['{', '}']) {
        // Redis reads `{...}` as a hash tag, and the Redis backend puts the last level in one.
        "holds `{` or `}`"
    } else if name.split(':').any(str::is_empty) {
        // An empty last level would be `{}`, which Redis doesn't read as a hash tag.
        "has an empty level: a leading, trailing or doubled `:`"
    } else {
        return Ok(());
    };

    Err(LockError::InvalidName {
        name: name.to_owned(),
        reason,
    })
}

/// A checked lock name, with its namespace in front: `{namespace}:{name}`, such as
/// `billing:tenant-7:invoice-run`. Name locks `{service}:{tenant}:{resource}`, with the service
/// as the namespace. The two aren't marked off: `c` in the namespace `a:b` is the same lock as `b:c`
/// in the namespace `a`.
///
/// A part is 1 to 512 bytes with no whitespace, control characters, `{` or `}`, and none of its
/// levels, the pieces between `:`, is empty.
///
/// ```
/// use sisa_lock_core::LockName;
///
/// let name = LockName::new("billing", "tenant-7:invoice-run")?;
/// assert_eq!(&*name, "billing:tenant-7:invoice-run");
/// # Ok::<(), sisa_lock_core::LockError>(())
/// ```
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct LockName(Arc<str>);

impl LockName {
    /// `name` in `namespace`. Fails when either part isn't allowed, or the whole is too long.
    pub fn new(namespace: &str, name: &str) -> Result<Self, LockError> {
        check_namespace(namespace)?;
        check(name)?;

        let full = format!("{namespace}:{name}");
        // Joining two valid parts with one separator preserves every rule except length.
        if full.len() > MAX_NAME_LEN {
            return Err(LockError::InvalidName {
                name: full,
                reason: "is longer than 512 bytes",
            });
        }
        Ok(Self(full.into()))
    }
}

/// Fails when `namespace` can't start a lock name.
pub(crate) fn check_namespace(namespace: &str) -> Result<(), LockError> {
    check(namespace)
}

// The full name, so it reads like the `&str` it is.
impl Deref for LockName {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

// The full name, as logs and errors show it.
impl fmt::Display for LockName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

// The full name in quotes, like a string.
impl fmt::Debug for LockName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, formatter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_takes_its_namespace_in_front() {
        let name = LockName::new("app", "tenant:job").unwrap();

        assert_eq!(&*name, "app:tenant:job");
        assert_eq!(format!("{name:?}"), "\"app:tenant:job\"");
    }

    #[test]
    fn names_that_would_break_a_key_are_refused() {
        for name in [
            "",
            "a b",
            "tab\there",
            "{tag}",
            "x}",
            ":job",
            "job:",
            "tenant::job",
            &"n".repeat(MAX_NAME_LEN + 1),
        ] {
            let error = LockName::new("app", name).unwrap_err();

            assert!(matches!(error, LockError::InvalidName { .. }), "{name:?}");
        }
    }

    #[test]
    fn a_name_too_long_with_its_namespace_is_refused() {
        let name = "n".repeat(MAX_NAME_LEN - 2);

        assert!(LockName::new("ab", &name).is_err());
        assert!(LockName::new("a", &name).is_ok());
    }

    #[test]
    fn an_empty_namespace_is_refused() {
        assert!(LockName::new("", "job").is_err());
    }
}
