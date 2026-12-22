//! A [`Policy`] as a macOS `sandbox-exec` profile, in SBPL.
//!
//! In a profile the last rule that matches an operation decides, so the order is the meaning:
//!
//! ```text
//! (version 1)
//! (allow default)
//! (deny file-write*)
//! (allow file-write* (literal "/dev/null") …)     ; the character devices
//! (allow file-write* (subpath "/w/feature") …)    ; write and scratch_write
//! (deny file-write* (subpath "/w/feature/tests") …)
//! (deny file-write* (literal "/w/feature/tests") …)
//! ```
//!
//! The devices are `/dev/null`, `/dev/zero`, `/dev/tty`, `/dev/dtracehelper`, `/dev/urandom`
//! and `/dev/random`. A rule for an empty set of paths is left out: without a filter it would
//! match every path. Equal policies compile to equal profiles.
//!
//! # Paths
//!
//! A path is written as one string literal, with `\` and `"` escaped by a backslash and every
//! other character as it is. A path that cannot be written that way is refused.

use std::path::PathBuf;

use crate::policy::Policy;

/// Why a policy has no profile.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SeatbeltError {
    /// A path holds an ASCII control character: a byte below 0x20, or 0x7f.
    #[error("path {path:?} holds a control character")]
    ControlCharacter {
        /// The offending path.
        path: PathBuf,
    },
    /// A path is not UTF-8.
    #[error("path {path:?} is not UTF-8")]
    NotUtf8 {
        /// The offending path.
        path: PathBuf,
    },
}

/// Compiles `policy` to the profile of the [module docs](self).
///
/// # Errors
///
/// A [`SeatbeltError`] naming a path of `write`, `scratch_write` or `deny_write` that no
/// string literal can hold.
pub fn compile_sbpl(policy: &Policy) -> Result<String, SeatbeltError> {
    let _ = policy;
    unimplemented!()
}
