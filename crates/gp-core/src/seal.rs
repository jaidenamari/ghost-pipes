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
use std::io;
use std::path::{Path, PathBuf};

use crate::paths::PathError;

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
    let _ = (worktree_root, protected_rel_paths);
    unimplemented!()
}

/// Restores every mode in `manifest`.
///
/// # Errors
///
/// The first [`SealError`] met. The remaining paths are restored all the same.
pub fn unseal_paths(manifest: &SealManifest) -> Result<(), SealError> {
    let _ = manifest;
    unimplemented!()
}
