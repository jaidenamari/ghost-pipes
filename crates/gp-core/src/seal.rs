//! Protected paths made read-only by their mode bits, and restored.
//!
//! [`seal_paths`] clears write bits while preserving read and execute bits (`mode & 0o555`)
//! and records each path's original mode and `(dev, ino)` identity; [`unseal_paths`] puts the
//! original modes back only after verifying that each path is not a symlink and still names
//! the same inode. File contents are never touched.
//!
//! What is sealed is `cartridge.toml` and every protected entry that exists, directories with
//! everything below them. Entries are read as in [`crate::policy`]. Internal symlinks inside
//! a protected directory are followed when their target stays inside the worktree; symlinks
//! pointing outside the worktree are skipped.

use std::collections::BTreeMap;
use std::fs;
use std::io;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use crate::cartridge::FILE_NAME;
use crate::paths::{PathError, canonical_root};
use crate::policy::{is_case_insensitive, resolve_protected_entry};

const SEALED_MODE_MASK: u32 = 0o555;

/// What [`seal_paths`] changed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SealManifest {
    /// The canonical path of everything sealed, with its mode bits (`0o7777`) from before.
    pub modes: BTreeMap<PathBuf, u32>,
    identities: BTreeMap<PathBuf, (u64, u64)>,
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
    /// A sealed path was replaced by a symlink or a different inode. Its mode was left alone.
    #[error("`{}` was replaced since it was sealed", .path.display())]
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
    let root = canonical_root(worktree_root, FILE_NAME)?;
    let case_insensitive = is_case_insensitive(&root);
    let mut manifest = SealManifest::default();
    let entries = protected_rel_paths.iter().map(String::as_str);
    for entry in std::iter::once(FILE_NAME).chain(entries) {
        let resolved = resolve_protected_entry(&root, entry, case_insensitive, drop)?;
        for path in resolved.paths {
            collect(&root, path, &mut manifest)?;
        }
    }

    // Capture every original mode before sealing children ahead of parents.
    for (done, (path, &mode)) in manifest.modes.iter().rev().enumerate() {
        if let Err(err) = set_mode(path, mode & SEALED_MODE_MASK) {
            for (undo_path, &original) in manifest.modes.iter().rev().take(done).rev() {
                let _ = set_mode(undo_path, original);
            }
            return Err(err);
        }
    }
    Ok(manifest)
}

/// Restores every mode in `manifest`.
///
/// A path that has since been replaced by a symlink, lies below a symlink, or names a
/// different `(dev, ino)` inode is left alone: the mode belongs to what was sealed, not to
/// the replacement.
///
/// # Errors
///
/// The first [`SealError`] met. The remaining paths are restored all the same.
pub fn unseal_paths(manifest: &SealManifest) -> Result<(), SealError> {
    let mut result = Ok(());
    for (path, &mode) in &manifest.modes {
        result = result.and(restore(path, mode, manifest.identities.get(path).copied()));
    }
    result
}

fn restore(path: &Path, mode: u32, expected_id: Option<(u64, u64)>) -> Result<(), SealError> {
    let meta = fs::symlink_metadata(path).map_err(|err| io_error(path, &err))?;
    if meta.is_symlink()
        || Some(file_identity(&meta)) != expected_id
        || fs::canonicalize(path).map_err(|err| io_error(path, &err))? != path
    {
        return Err(SealError::Replaced {
            path: path.to_path_buf(),
        });
    }
    set_mode(path, mode)
}

/// Records the mode and inode identity of `root` and everything below it.
/// Internal symlinks staying inside `worktree_c` are followed; external symlinks and missing
/// paths are skipped.
fn collect(worktree_c: &Path, root: PathBuf, manifest: &mut SealManifest) -> Result<(), SealError> {
    let mut stack = vec![root];
    while let Some(path) = stack.pop() {
        if manifest.modes.contains_key(&path) {
            continue;
        }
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
        if meta.is_symlink() {
            if let Some(target) = fs::canonicalize(&path)
                .ok()
                .filter(|p| p.starts_with(worktree_c))
            {
                stack.push(target);
            }
            continue;
        }
        if meta.is_dir() {
            for entry in fs::read_dir(&path).map_err(|err| io_error(&path, &err))? {
                stack.push(entry.map_err(|err| io_error(&path, &err))?.path());
            }
        }
        manifest
            .identities
            .insert(path.clone(), file_identity(&meta));
        manifest.modes.insert(path, mode_bits(&meta));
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
fn file_identity(meta: &fs::Metadata) -> (u64, u64) {
    (meta.dev(), meta.ino())
}

#[cfg(not(unix))]
fn file_identity(_meta: &fs::Metadata) -> (u64, u64) {
    (0, 0)
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<(), SealError> {
    use rustix::fs::{AtFlags, CWD, Mode, RawMode, chmodat};
    use rustix::io::Errno;

    let raw = RawMode::try_from(mode & 0o7777).map_err(|_| SealError::Io {
        path: path.to_path_buf(),
        kind: io::ErrorKind::InvalidInput,
    })?;
    let rustix_mode = Mode::from_raw_mode(raw);
    match chmodat(CWD, path, rustix_mode, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(()) => Ok(()),
        Err(Errno::OPNOTSUPP | Errno::NOSYS) => {
            // Some Unix kernels lack AT_SYMLINK_NOFOLLOW on fchmodat; re-verify non-symlink.
            let meta = fs::symlink_metadata(path).map_err(|err| io_error(path, &err))?;
            if meta.file_type().is_symlink() {
                return Err(SealError::Replaced {
                    path: path.to_path_buf(),
                });
            }
            fs::set_permissions(path, fs::Permissions::from_mode(mode))
                .map_err(|err| io_error(path, &err))
        }
        Err(errno) => Err(io_error(path, &io::Error::from(errno))),
    }
}

#[cfg(not(unix))]
fn set_mode(path: &Path, _mode: u32) -> Result<(), SealError> {
    Err(SealError::Io {
        path: path.to_path_buf(),
        kind: io::ErrorKind::Unsupported,
    })
}
