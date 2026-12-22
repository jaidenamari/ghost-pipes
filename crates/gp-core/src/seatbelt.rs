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
//!
//! # Limits
//!
//! A rule judges the path an operation names. Nothing stops a directory *above* a denied path
//! from being renamed while it lies below a writable one: the denied path then has another
//! name, and the profile no longer covers it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::policy::Policy;

const DEVICES: [&str; 6] = [
    "/dev/null",
    "/dev/zero",
    "/dev/tty",
    "/dev/dtracehelper",
    "/dev/urandom",
    "/dev/random",
];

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
    let granted: BTreeSet<&PathBuf> = policy.write.iter().chain(&policy.scratch_write).collect();

    let mut out = String::from("(version 1)\n(allow default)\n(deny file-write*)\n");
    write_rule(&mut out, "allow", "literal", DEVICES)?;
    write_rule(&mut out, "allow", "subpath", granted)?;
    write_rule(&mut out, "deny", "subpath", &policy.deny_write)?;
    write_rule(&mut out, "deny", "literal", &policy.deny_write)?;
    Ok(out)
}

/// Appends the rule `(<verdict> file-write* (<filter> "<path>") …)`, or nothing without paths.
fn write_rule<P: AsRef<Path>>(
    out: &mut String,
    verdict: &str,
    filter: &str,
    paths: impl IntoIterator<Item = P>,
) -> Result<(), SeatbeltError> {
    let mut paths = paths.into_iter().peekable();
    if paths.peek().is_none() {
        return Ok(());
    }
    out.push('(');
    out.push_str(verdict);
    out.push_str(" file-write*");
    for path in paths {
        let path = path.as_ref();
        let Some(text) = path.to_str() else {
            return Err(SeatbeltError::NotUtf8 {
                path: path.to_path_buf(),
            });
        };
        if text.bytes().any(|byte| byte.is_ascii_control()) {
            return Err(SeatbeltError::ControlCharacter {
                path: path.to_path_buf(),
            });
        }
        out.push_str(" (");
        out.push_str(filter);
        out.push_str(" \"");
        for ch in text.chars() {
            if matches!(ch, '\\' | '"') {
                out.push('\\');
            }
            out.push(ch);
        }
        out.push_str("\")");
    }
    out.push_str(")\n");
    Ok(())
}
