//! The write scope of a caged program, as plain sets of paths.
//!
//! [`build_policy`] turns a [`Tier`], a [`Phase`] and a [`Layout`] into a [`Policy`];
//! [`Policy::allows_write`] answers for one path. Nothing here depends on how a platform
//! enforces the answer.
//!
//! # Tiers
//!
//! | Tier | [`write`](Policy::write) | [`scratch_write`](Policy::scratch_write) |
//! |---|---|---|
//! | [`Tier0`](Tier::Tier0) | nothing | `None` |
//! | [`Tier1`](Tier::Tier1) | the worktree | the scratch directory, if disjoint |
//! | [`Tier2`](Tier::Tier2) | the worktree and the repo root | the scratch directory, if disjoint |
//!
//! Each tier can write everything the tier below it can. The home directory is never
//! granted. At Tier 1 neither is the main checkout, its `.git` or the worktree's own git
//! admin directory: commits are made outside the cage. At Tier 2 `<repo_root>/.git/hooks`
//! is in [`deny_write`](Policy::deny_write), whether or not it exists yet.
//!
//! # Scratch
//!
//! A scratch directory is granted only when it neither holds nor lies in the repo root, the
//! home directory, or a sibling of the worktree: anything else in the directory that holds
//! the worktree. A scratch directory that fails this is left out of the policy.
//!
//! # Protected entries
//!
//! In [`Phase::Build`], `<worktree>/cartridge.toml` and every entry of
//! [`Cartridge::protected_paths`] join [`deny_write`](Policy::deny_write) at every tier. An
//! entry is resolved inside the worktree by the rule of [`crate::paths`], and:
//!
//! - an entry without a wildcard names one path, which need not exist;
//! - `dir/**` names `dir` itself, and so everything that is or will be below it;
//! - in any other entry `*` and `?` match within one path segment and a `**` segment matches
//!   any number of them; it names the paths that match when the policy is built.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use crate::cartridge::Cartridge;
use crate::paths::PathError;

/// How far a program's writes may reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
    /// Read-only: no file can be written.
    Tier0,
    /// The worktree and nothing else of the user's.
    Tier1,
    /// The worktree and the main checkout.
    Tier2,
}

/// What the program is there to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Phase {
    /// Anything the tier allows.
    Default,
    /// Implementation against fixed tests: the cartridge and its protected paths are read-only.
    Build,
}

/// Where things are on disk. Paths may be relative or reached through symlinks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// The main checkout.
    pub repo_root: PathBuf,
    /// The worktree the program works in.
    pub worktree: PathBuf,
    /// The user's home directory.
    pub home_dir: PathBuf,
    /// A directory for temporary files, if the program gets one.
    pub scratch_dir: Option<PathBuf>,
}

/// What a caged program may write.
///
/// Every path made by [`build_policy`] is canonical: absolute, with every symlink in the part
/// that exists resolved. Each one stands for itself and everything below it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Policy {
    /// The directories the program works from: the worktree and the repo root. Reads are not
    /// confined to them.
    pub read: BTreeSet<PathBuf>,
    /// The directories the program may write.
    pub write: BTreeSet<PathBuf>,
    /// The paths it may not write, even below a writable directory.
    pub deny_write: BTreeSet<PathBuf>,
    /// The writable directory for temporary files.
    pub scratch_write: Option<PathBuf>,
}

/// Why no policy could be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PolicyError {
    /// A path of the [`Layout`] cannot be canonicalized, or is not a directory.
    #[error("`{}` is unavailable: {kind}", .path.display())]
    Unavailable {
        /// The path as the layout gave it.
        path: PathBuf,
        /// What the filesystem said; `NotADirectory` when the path is not a directory.
        kind: io::ErrorKind,
    },
    /// Making `path` writable would make `excluded` writable, which the tier forbids.
    #[error("`{}` cannot be writable: it would expose `{}`", .path.display(), .excluded.display())]
    Exposes {
        /// The canonical directory the tier would grant.
        path: PathBuf,
        /// The canonical directory that must stay out of reach.
        excluded: PathBuf,
    },
    /// A protected entry of the cartridge does not stay inside the worktree.
    #[error(transparent)]
    Protected(#[from] PathError),
}

/// Builds the policy of the [module docs](self).
///
/// # Errors
///
/// - [`PolicyError::Unavailable`] when a directory of `layout` is missing.
/// - [`PolicyError::Exposes`] when a directory the tier would grant equals or holds one it
///   excludes, or when the worktree lies in `<repo_root>/.git`. A Tier 1 worktree therefore
///   cannot be the main checkout.
/// - [`PolicyError::Protected`] when `phase` is [`Phase::Build`] and a protected entry leaves
///   the worktree.
pub fn build_policy(
    tier: Tier,
    phase: Phase,
    cartridge: Option<&Cartridge>,
    layout: &Layout,
) -> Result<Policy, PolicyError> {
    let _ = (tier, phase, cartridge, layout);
    unimplemented!()
}

impl Policy {
    /// Whether the program may write `canonical_path`.
    ///
    /// True when the path equals or descends from [`scratch_write`](Self::scratch_write) or an
    /// entry of [`write`](Self::write), and from no entry of [`deny_write`](Self::deny_write).
    /// Descent goes by whole path components: `/a/bc` is not below `/a/b`. A path that is
    /// relative or holds `..` is never writable.
    #[must_use]
    pub fn allows_write(&self, canonical_path: &Path) -> bool {
        let _ = canonical_path;
        unimplemented!()
    }
}
