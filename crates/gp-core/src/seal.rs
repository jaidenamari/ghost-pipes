//! Protected paths made read-only by their mode bits, and restored.
//!
//! [`seal_paths`] sets every protected file to `0o444` and every protected directory to
//! `0o555`, and remembers what they were; [`unseal_paths`] puts it back. File contents are
//! never touched.
//!
//! What is sealed is `cartridge.toml` and every protected entry that exists, directories with
//! everything below them. Entries are read as in [`crate::policy`]. A symlink met below a
//! protected directory is skipped, and nothing is sealed through it.

use std::collections::BTreeMap;
use std::fs;
use std::io;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use crate::cartridge::FILE_NAME;
use crate::paths::{PathError, resolve_contained_path};
use crate::policy::resolve_protected_entry;

const SEALED_FILE_MODE: u32 = 0o444;
const SEALED_DIR_MODE: u32 = 0o555;

/// What [`seal_paths`] changed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SealManifest {
    /// The canonical path of everything sealed, with its mode bits (`0o7777`) from before.
    pub modes: BTreeMap<PathBuf, u32>,
}

/// Why paths could not be sealed or unsealed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SealError {
    /// A protected entry does not stay inside the worktree.
    #[error(transparent)]
    Protected(#[from] PathError),
    /// The filesystem refused to read or change a mode.
    #[error("cannot change the mode of `{}`: {kind}", .path.display())]
    Io {
        /// The path it refused.
        path: PathBuf,
        /// What the filesystem said.
        kind: io::ErrorKind,
    },
    /// A sealed path is now reached through a symlink. Its mode was left alone.
    #[error("`{}` now leads through a symlink", .path.display())]
    Replaced {
        /// The path as it was sealed.
        path: PathBuf,
    },
}

/// Seals `cartridge.toml` and `protected_rel_paths` inside `worktree_root`.
///
/// Entries may repeat or overlap: each path is recorded once, with the mode it had before the
/// call. Entries that do not exist are skipped.
///
/// # Errors
///
/// A [`SealError`]. Every mode is then what it was before the call.
pub fn seal_paths(
    worktree_root: &Path,
    protected_rel_paths: &[String],
) -> Result<SealManifest, SealError> {
    let mut roots = vec![resolve_contained_path(worktree_root, FILE_NAME)?.absolute];
    for entry in protected_rel_paths {
        roots.extend(resolve_protected_entry(worktree_root, entry)?);
    }
    // Every mode is read before any is changed, so an entry met twice keeps its first mode.
    let mut targets = BTreeMap::new();
    for root in roots {
        collect(root, &mut targets)?;
    }

    for (done, (path, &(_, is_dir))) in targets.iter().enumerate() {
        let sealed = if is_dir {
            SEALED_DIR_MODE
        } else {
            SEALED_FILE_MODE
        };
        if let Err(err) = set_mode(path, sealed) {
            for (path, &(mode, _)) in targets.iter().take(done) {
                let _ = set_mode(path, mode);
            }
            return Err(err);
        }
    }

    let modes = targets
        .into_iter()
        .map(|(path, (mode, _))| (path, mode))
        .collect();
    Ok(SealManifest { modes })
}

/// Restores every mode in `manifest`.
///
/// A path that has since been replaced by a symlink, or that lies below one, is left alone:
/// the mode belongs to what was sealed, not to whatever the path leads to now.
///
/// # Errors
///
/// The first [`SealError`] met. The remaining paths are restored all the same.
pub fn unseal_paths(manifest: &SealManifest) -> Result<(), SealError> {
    let mut result = Ok(());
    for (path, &mode) in &manifest.modes {
        let restored = restore(path, mode);
        if result.is_ok() {
            result = restored;
        }
    }
    result
}

fn restore(path: &Path, mode: u32) -> Result<(), SealError> {
    let canonical = fs::canonicalize(path).map_err(|err| io_error(path, &err))?;
    if canonical != path {
        return Err(SealError::Replaced {
            path: path.to_path_buf(),
        });
    }
    set_mode(path, mode)
}

/// Records the mode of `root` and of everything below it, and whether each is a directory.
/// Symlinks, and paths that are not there, are left out.
fn collect(root: PathBuf, targets: &mut BTreeMap<PathBuf, (u32, bool)>) -> Result<(), SealError> {
    let mut stack = vec![root];
    while let Some(path) = stack.pop() {
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                continue;
            }
            Err(err) => return Err(io_error(&path, &err)),
        };
        if meta.is_symlink() || targets.contains_key(&path) {
            continue;
        }
        if meta.is_dir() {
            for entry in fs::read_dir(&path).map_err(|err| io_error(&path, &err))? {
                stack.push(entry.map_err(|err| io_error(&path, &err))?.path());
            }
        }
        targets.insert(path, (mode_bits(&meta), meta.is_dir()));
    }
    Ok(())
}

fn io_error(path: &Path, err: &io::Error) -> SealError {
    SealError::Io {
        path: path.to_path_buf(),
        kind: err.kind(),
    }
}

#[cfg(unix)]
fn mode_bits(meta: &fs::Metadata) -> u32 {
    meta.permissions().mode() & 0o7777
}

#[cfg(not(unix))]
fn mode_bits(_meta: &fs::Metadata) -> u32 {
    0
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<(), SealError> {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|err| io_error(path, &err))
}

#[cfg(not(unix))]
fn set_mode(path: &Path, _mode: u32) -> Result<(), SealError> {
    Err(SealError::Io {
        path: path.to_path_buf(),
        kind: io::ErrorKind::Unsupported,
    })
}
