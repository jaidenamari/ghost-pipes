//! A [`Policy`] as a macOS `sandbox-exec` profile, in SBPL.
//!
//! In a profile the last rule that matches an operation decides, so the order is the meaning:
//!
//! ```text
//! (version 1)
//! (allow default)
//! (deny file-write*)
//! (deny signal)
//! (allow signal (target same-sandbox))
//! (deny network-outbound)                          ; omitted when writes are granted
//! (allow file-write* (literal "/dev/null") …)      ; character devices and PTYs
//! (allow file-write* (subpath "/w/feature") …)     ; write and scratch_write
//! (deny file-write* (subpath "/w/feature/tests") …)
//! (deny file-write* (regex "^/w/feature/fixtures/[^/]*\\.snap(/.*)?$") …)
//! (deny file-write-unlink (literal "/w/feature/packages") …)
//! ```
//!
//! A rule for an empty set of paths is left out: without a filter it would match every path.
//! Equal policies compile to equal profiles.
//!
//! # Paths
//!
//! A path is written as one string literal, with `\` and `"` escaped by a backslash and every
//! other character as it is. A path that cannot be written that way is refused.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::policy::{DenyGlob, Policy};

const LITERAL_DEVICES: [&str; 9] = [
    "/dev/null",
    "/dev/zero",
    "/dev/tty",
    "/dev/dtracehelper",
    "/dev/urandom",
    "/dev/random",
    "/dev/ptmx",
    "/dev/stdout",
    "/dev/stderr",
];

const REGEX_DEVICES: [&str; 2] = ["^/dev/ttys[0-9]+$", "^/dev/fd/[0-9]+$"];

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
/// A [`SeatbeltError`] naming a path of `write`, `scratch_write`, `deny_write`, or a
/// protected glob that no string literal can hold.
pub fn compile_sbpl(policy: &Policy) -> Result<String, SeatbeltError> {
    let granted: BTreeSet<&PathBuf> = policy.write.iter().chain(&policy.scratch_write).collect();
    let ancestors = policy.protected_ancestors();

    let mut out = String::from(
        "(version 1)\n\
         (allow default)\n\
         (deny file-write*)\n\
         (deny signal)\n\
         (allow signal (target same-sandbox))\n",
    );
    if granted.is_empty() {
        out.push_str("(deny network-outbound)\n");
    }
    write_devices(&mut out);
    write_path_rule(&mut out, "allow", "file-write*", "subpath", granted)?;
    write_path_rule(
        &mut out,
        "deny",
        "file-write*",
        "subpath",
        &policy.deny_write,
    )?;
    write_glob_rule(&mut out, &policy.deny_globs)?;
    write_path_rule(&mut out, "deny", "file-write-unlink", "literal", &ancestors)?;
    Ok(out)
}

fn write_devices(out: &mut String) {
    out.push_str("(allow file-write*");
    for dev in LITERAL_DEVICES {
        out.push_str(" (literal \"");
        out.push_str(dev);
        out.push_str("\")");
    }
    for pattern in REGEX_DEVICES {
        out.push_str(" (regex #\"");
        out.push_str(pattern);
        out.push_str("\")");
    }
    out.push_str(")\n");
}

/// Appends `(<verdict> <op> (<filter> "<path>") …)`, or nothing without paths.
fn write_path_rule<P: AsRef<Path>>(
    out: &mut String,
    verdict: &str,
    op: &str,
    filter: &str,
    paths: impl IntoIterator<Item = P>,
) -> Result<(), SeatbeltError> {
    let mut paths = paths.into_iter().peekable();
    if paths.peek().is_none() {
        return Ok(());
    }
    out.push('(');
    out.push_str(verdict);
    out.push(' ');
    out.push_str(op);
    for path in paths {
        let text = validate_path(path.as_ref())?;
        out.push_str(" (");
        out.push_str(filter);
        out.push(' ');
        push_sbpl_string(out, text);
        out.push(')');
    }
    out.push_str(")\n");
    Ok(())
}

/// Appends `(deny file-write* (regex "...") …)` for protected wildcard patterns.
fn write_glob_rule(out: &mut String, globs: &BTreeSet<DenyGlob>) -> Result<(), SeatbeltError> {
    if globs.is_empty() {
        return Ok(());
    }
    out.push_str("(deny file-write*");
    for glob in globs {
        let pattern = compile_glob_regex(glob)?;
        out.push_str(" (regex ");
        push_sbpl_string(out, &pattern);
        out.push(')');
    }
    out.push_str(")\n");
    Ok(())
}

fn compile_glob_regex(glob: &DenyGlob) -> Result<String, SeatbeltError> {
    let mut regex = String::from("^");
    for ch in validate_path(&glob.base)?.trim_end_matches('/').chars() {
        push_regex_char(&mut regex, ch);
    }
    let mut recursive = false;
    for segment in &glob.segments {
        if segment.bytes().any(|byte| byte.is_ascii_control()) {
            return Err(SeatbeltError::ControlCharacter {
                path: glob.base.join(segment),
            });
        }
        if segment == "**" {
            recursive = true;
            continue;
        }
        if recursive {
            regex.push_str("(/[^/]+)*");
            recursive = false;
        }
        regex.push('/');
        for ch in segment.chars() {
            match ch {
                '*' => regex.push_str("[^/]*"),
                '?' => regex.push_str("[^/]"),
                other => push_regex_char(&mut regex, other),
            }
        }
    }
    // Every match denies its descendants, including a trailing `**`.
    regex.push_str("(/.*)?$");
    Ok(regex)
}

fn validate_path(path: &Path) -> Result<&str, SeatbeltError> {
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
    Ok(text)
}

fn push_sbpl_string(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        if matches!(ch, '\\' | '"') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
}

fn push_regex_char(out: &mut String, ch: char) {
    if matches!(
        ch,
        '\\' | '.' | '^' | '$' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
    ) {
        out.push('\\');
    }
    out.push(ch);
}
