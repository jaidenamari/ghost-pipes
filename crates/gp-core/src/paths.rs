//! Repo-relative path containment: a resolved cartridge path stays under the repo root.
//!
//! A cartridge path is a `/`-separated string relative to the repo root.
//! [`resolve_contained_path`] turns it into a [`ContainedPath`] or says exactly why not.
//!
//! # The rule
//!
//! Lexical steps first. They never touch the filesystem, and the first one that applies
//! decides:
//!
//! 1. `""` is rejected: [`Empty`](PathRejection::Empty).
//! 2. A path holding a NUL is rejected: [`NulByte`](PathRejection::NulByte).
//! 3. A path starting with `/` is rejected: [`Absolute`](PathRejection::Absolute).
//! 4. The path is split on `/` and walked with a stack of components. An empty segment
//!    and `.` are skipped. `..` pops the stack; on an empty stack it is rejected:
//!    [`ParentEscape`](PathRejection::ParentEscape). Anything else is a name and is
//!    pushed, including `~`, `...` and `..x`. The stack that remains is the
//!    [`relative`](ContainedPath::relative) path; it may be empty, which names the root.
//!
//! Then the filesystem:
//!
//! 5. The root is canonicalized. If that fails, or the result is not a directory:
//!    [`RootUnavailable`](PathRejection::RootUnavailable).
//! 6. The remaining components are walked from the canonical root, one at a time. A
//!    component that is a symlink is resolved completely, chains included, and judged by
//!    where it ends:
//!    - outside the canonical root: [`SymlinkEscape`](PathRejection::SymlinkEscape);
//!    - nowhere, because its target does not exist: [`DanglingSymlink`](PathRejection::DanglingSymlink);
//!    - never, because it loops: [`SymlinkLoop`](PathRejection::SymlinkLoop);
//!    - inside the root: the walk goes on from there.
//!
//!    The walk ends at the first component that does not exist, or that lies below
//!    something that is not a directory: what is left names nothing yet and is kept as
//!    written.
//!
//! `..` is resolved in step 4, before any symlink is looked at: `link/..` is the directory
//! that holds `link`, whatever `link` points at. This is safe only because callers use the
//! [`ContainedPath`] and never join the raw string onto the root themselves.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

/// A cartridge path proven to stay under the repo root.
///
/// Only [`resolve_contained_path`] makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ContainedPath {
    /// The path as written, normalized: no empty segment, no `.`, no `..`, no trailing
    /// slash, symlinks not resolved. Empty when the path names the root.
    pub relative: PathBuf,
    /// Where the path is on disk: the canonical root followed by `relative`, with every
    /// symlink in the part that exists resolved. It always starts with the canonical
    /// root, and equals `canonicalize(root.join(relative))` whenever that path exists.
    pub absolute: PathBuf,
}

/// A cartridge path that was refused, and why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("path {raw:?} is not contained in the repo: {reason}")]
pub struct PathError {
    /// The path exactly as the cartridge wrote it.
    pub raw: String,
    /// The exact reason.
    pub reason: PathRejection,
}

/// Why a path was refused. The [module docs](self) give the order the checks run in.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathRejection {
    /// The path is the empty string.
    #[error("it is empty")]
    Empty,
    /// The path holds a NUL.
    #[error("it holds a NUL byte")]
    NulByte,
    /// The path starts with `/`.
    #[error("it is absolute")]
    Absolute,
    /// A `..` climbs above the repo root.
    #[error("`..` climbs above the repo root")]
    ParentEscape,
    /// A symlink on the path ends outside the repo root.
    #[error("symlink `{}` leaves the repo root", .link.display())]
    SymlinkEscape {
        /// The symlink, as the normalized relative path that reaches it.
        link: PathBuf,
    },
    /// A symlink on the path points at something that does not exist.
    #[error("symlink `{}` points at nothing", .link.display())]
    DanglingSymlink {
        /// The symlink, as the normalized relative path that reaches it.
        link: PathBuf,
    },
    /// A symlink on the path never resolves.
    #[error("symlink `{}` loops", .link.display())]
    SymlinkLoop {
        /// The symlink, as the normalized relative path that reaches it.
        link: PathBuf,
    },
    /// The repo root cannot be canonicalized, or is not a directory.
    #[error("the repo root is unavailable: {kind}")]
    RootUnavailable {
        /// What the filesystem said; `NotADirectory` when the root is not a directory.
        kind: io::ErrorKind,
    },
    /// The filesystem refused to answer while walking the path.
    #[error("the filesystem refused: {kind}")]
    Io {
        /// What the filesystem said.
        kind: io::ErrorKind,
    },
}

/// Resolves the cartridge path `raw` against the repo root `root`.
///
/// `root` may be relative or reached through a symlink; it is canonicalized. The path
/// need not exist.
///
/// # Errors
///
/// A [`PathError`] holding `raw` and the first [`PathRejection`] that applies, in the
/// order of the [module docs](self). The four lexical rejections do not depend on the
/// filesystem: they are returned even when `root` does not exist.
pub fn resolve_contained_path(root: &Path, raw: &str) -> Result<ContainedPath, PathError> {
    let stack = normalize_lexical(raw).map_err(|reason| path_err(raw, reason))?;
    let root_c = fs::canonicalize(root)
        .map_err(|err| path_err(raw, PathRejection::RootUnavailable { kind: err.kind() }))?;
    let root_meta = fs::metadata(&root_c)
        .map_err(|err| path_err(raw, PathRejection::RootUnavailable { kind: err.kind() }))?;
    if !root_meta.is_dir() {
        return Err(path_err(
            raw,
            PathRejection::RootUnavailable {
                kind: io::ErrorKind::NotADirectory,
            },
        ));
    }

    let relative: PathBuf = stack.iter().collect();
    let mut resolved = root_c.clone();

    for (idx, name) in stack.iter().enumerate() {
        let candidate = resolved.join(name);
        let meta = match fs::symlink_metadata(&candidate) {
            Ok(meta) => meta,
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                let tail: PathBuf = stack[idx..].iter().collect();
                return Ok(ContainedPath {
                    relative,
                    absolute: resolved.join(tail),
                });
            }
            Err(err) => {
                return Err(path_err(raw, PathRejection::Io { kind: err.kind() }));
            }
        };

        if meta.file_type().is_symlink() {
            let link: PathBuf = stack[..=idx].iter().collect();
            let target = match fs::canonicalize(&candidate) {
                Ok(target) => target,
                Err(err) => {
                    let reason = match err.kind() {
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => {
                            PathRejection::DanglingSymlink { link }
                        }
                        _ if detect_symlink_loop(&candidate) => PathRejection::SymlinkLoop { link },
                        kind => PathRejection::Io { kind },
                    };
                    return Err(path_err(raw, reason));
                }
            };
            if !target.starts_with(&root_c) {
                return Err(path_err(raw, PathRejection::SymlinkEscape { link }));
            }
            resolved = target;
        } else {
            resolved = fs::canonicalize(&candidate)
                .map_err(|err| path_err(raw, PathRejection::Io { kind: err.kind() }))?;
            if !resolved.starts_with(&root_c) {
                let link: PathBuf = stack[..=idx].iter().collect();
                return Err(path_err(raw, PathRejection::SymlinkEscape { link }));
            }
        }
    }

    Ok(ContainedPath {
        relative,
        absolute: resolved,
    })
}

fn path_err(raw: &str, reason: PathRejection) -> PathError {
    PathError {
        raw: raw.to_owned(),
        reason,
    }
}

fn normalize_lexical(raw: &str) -> Result<Vec<&str>, PathRejection> {
    if raw.is_empty() {
        return Err(PathRejection::Empty);
    }
    if raw.contains('\0') {
        return Err(PathRejection::NulByte);
    }
    if raw.starts_with('/') {
        return Err(PathRejection::Absolute);
    }
    let mut stack = Vec::new();
    for segment in raw.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if stack.pop().is_none() {
                    return Err(PathRejection::ParentEscape);
                }
            }
            name => stack.push(name),
        }
    }
    Ok(stack)
}

fn detect_symlink_loop(start: &Path) -> bool {
    const MAX_HOPS: usize = 64;
    let mut hops = 0usize;
    let mut current_path = start.to_path_buf();

    loop {
        let components: Vec<_> = current_path.components().collect();
        let mut expanded = None;
        let mut prefix = PathBuf::new();

        for (idx, comp) in components.iter().enumerate() {
            match comp {
                Component::RootDir => prefix.push(comp),
                Component::Prefix(p) => prefix.push(p.as_os_str()),
                Component::CurDir => {}
                Component::ParentDir => {
                    prefix.pop();
                }
                Component::Normal(name) => {
                    prefix.push(name);
                    if let Ok(meta) = fs::symlink_metadata(&prefix)
                        && meta.file_type().is_symlink()
                    {
                        hops += 1;
                        if hops > MAX_HOPS {
                            return true;
                        }
                        let Ok(target) = fs::read_link(&prefix) else {
                            return false;
                        };
                        let mut next = if target.is_absolute() {
                            target
                        } else {
                            prefix
                                .parent()
                                .map_or_else(PathBuf::new, Path::to_path_buf)
                                .join(target)
                        };
                        for rest in &components[idx + 1..] {
                            next.push(rest);
                        }
                        expanded = Some(next);
                        break;
                    }
                }
            }
        }

        let Some(next) = expanded else {
            return false;
        };
        current_path = next;
    }
}
