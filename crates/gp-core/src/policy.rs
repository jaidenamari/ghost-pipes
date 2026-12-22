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
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::cartridge::{Cartridge, FILE_NAME};
use crate::paths::{PathError, PathRejection, resolve_contained_path};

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
#[non_exhaustive]
pub struct Policy {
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
    let repo_root = canonical_dir(&layout.repo_root)?;
    let worktree = canonical_dir(&layout.worktree)?;
    let home_dir = canonical_dir(&layout.home_dir)?;
    let scratch_dir = layout
        .scratch_dir
        .as_deref()
        .map(canonical_dir)
        .transpose()?;

    let mut write = BTreeSet::new();
    let mut deny_write = BTreeSet::new();
    let mut scratch_write = None;

    if tier != Tier::Tier0 {
        let git_dir = canonicalize_existing(&repo_root.join(".git"));
        check_not_exposing(&worktree, &home_dir)?;
        if tier == Tier::Tier1 {
            check_not_exposing(&worktree, &repo_root)?;
            check_not_exposing(&worktree, &git_dir)?;
        }
        if worktree.starts_with(&git_dir) {
            return Err(PolicyError::Exposes {
                path: worktree,
                excluded: git_dir,
            });
        }
        if tier == Tier::Tier2 {
            check_not_exposing(&repo_root, &home_dir)?;
            deny_write.insert(canonicalize_existing(&git_dir.join("hooks")));
            write.insert(repo_root.clone());
        }
        scratch_write =
            scratch_dir.filter(|dir| scratch_allowed(dir, &repo_root, &home_dir, &worktree));
        write.insert(worktree.clone());
    }

    if phase == Phase::Build {
        deny_write.insert(resolve_contained_path(&worktree, FILE_NAME)?.absolute);
        for entry in cartridge.map_or(&[][..], |cartridge| cartridge.protected_paths.as_slice()) {
            deny_write.extend(resolve_protected_entry(&worktree, entry)?);
        }
    }

    Ok(Policy::new(write, deny_write, scratch_write))
}

impl Policy {
    /// Creates a policy from canonical writable roots, denied subtrees and an optional scratch directory.
    #[must_use]
    pub fn new(
        write: BTreeSet<PathBuf>,
        deny_write: BTreeSet<PathBuf>,
        scratch_write: Option<PathBuf>,
    ) -> Self {
        Self {
            write,
            deny_write,
            scratch_write,
        }
    }

    /// Whether the program may write `canonical_path`.
    ///
    /// True when the path equals or descends from [`scratch_write`](Self::scratch_write) or an
    /// entry of [`write`](Self::write), and from no entry of [`deny_write`](Self::deny_write).
    /// Descent goes by whole path components: `/a/bc` is not below `/a/b`. A path that is
    /// relative or holds `..` is never writable.
    #[must_use]
    pub fn allows_write(&self, canonical_path: &Path) -> bool {
        let covers = |base: &PathBuf| canonical_path.starts_with(base);
        canonical_path.is_absolute()
            && !canonical_path
                .components()
                .any(|part| part == Component::ParentDir)
            && self.write.iter().chain(&self.scratch_write).any(covers)
            && !self.deny_write.iter().any(covers)
    }
}

fn canonical_dir(path: &Path) -> Result<PathBuf, PolicyError> {
    let unavailable = |kind| PolicyError::Unavailable {
        path: path.to_path_buf(),
        kind,
    };
    let canonical = fs::canonicalize(path).map_err(|err| unavailable(err.kind()))?;
    match fs::metadata(&canonical) {
        Ok(meta) if meta.is_dir() => Ok(canonical),
        Ok(_) => Err(unavailable(io::ErrorKind::NotADirectory)),
        Err(err) => Err(unavailable(err.kind())),
    }
}

fn check_not_exposing(granted: &Path, excluded: &Path) -> Result<(), PolicyError> {
    if excluded.starts_with(granted) {
        return Err(PolicyError::Exposes {
            path: granted.to_path_buf(),
            excluded: excluded.to_path_buf(),
        });
    }
    Ok(())
}

fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn scratch_allowed(scratch: &Path, repo: &Path, home: &Path, worktree: &Path) -> bool {
    let among_siblings = worktree.parent().is_some_and(|parent| {
        parent.starts_with(scratch)
            || (scratch.starts_with(parent) && !scratch.starts_with(worktree))
    });
    !(overlaps(scratch, repo) || overlaps(scratch, home) || among_siblings)
}

/// `path` with every symlink in the part of it that exists resolved.
fn canonicalize_existing(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|prefix| {
            let mut real = fs::canonicalize(prefix).ok()?;
            real.extend(path.strip_prefix(prefix).ok()?.components());
            Some(real)
        })
        .unwrap_or_else(|| path.to_path_buf())
}

/// The paths a protected entry names, by the rule of the [module docs](self).
pub(crate) fn resolve_protected_entry(
    worktree_root: &Path,
    raw: &str,
) -> Result<Vec<PathBuf>, PathError> {
    let contained = resolve_contained_path(worktree_root, raw)?;
    let segments: Vec<&str> = contained
        .relative
        .iter()
        .filter_map(OsStr::to_str)
        .collect();
    let Some(first_wild) = segments
        .iter()
        .position(|segment| segment.contains(['*', '?']))
    else {
        return Ok(vec![contained.absolute]);
    };

    let (prefix, pattern) = segments.split_at(first_wild);
    let dir = if prefix.is_empty() {
        ".".to_owned()
    } else {
        prefix.join("/")
    };
    let dir = resolve_contained_path(worktree_root, &dir)
        .map_err(|err| PathError {
            raw: raw.to_owned(),
            reason: err.reason,
        })?
        .absolute;
    if !prefix.is_empty() && pattern == ["**"] {
        return Ok(vec![dir]);
    }

    let mut matches = Vec::new();
    if dir.is_dir() {
        walk_glob(&dir, pattern, raw, &mut Vec::new(), &mut matches)?;
    }
    Ok(matches)
}

/// Pushes onto `matches` every path below `dir` whose names, after those in `names`, match
/// `pattern`. Symlinks are neither matched nor followed.
fn walk_glob(
    dir: &Path,
    pattern: &[&str],
    raw: &str,
    names: &mut Vec<String>,
    matches: &mut Vec<PathBuf>,
) -> Result<(), PathError> {
    let io_error = |err: io::Error| PathError {
        raw: raw.to_owned(),
        reason: PathRejection::Io { kind: err.kind() },
    };
    for entry in fs::read_dir(dir).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        let kind = entry.file_type().map_err(io_error)?;
        if kind.is_symlink() {
            continue;
        }
        // A name that is not UTF-8 can still match a wildcard; the profile compiler refuses it.
        names.push(entry.file_name().to_string_lossy().into_owned());
        if wildcard_match(
            pattern,
            names,
            |segment| segment == "**",
            |segment, name| segment_matches(segment, name),
        ) {
            matches.push(entry.path());
        }
        if kind.is_dir() && (names.len() < pattern.len() || pattern.contains(&"**")) {
            walk_glob(&entry.path(), pattern, raw, names, matches)?;
        }
        names.pop();
    }
    Ok(())
}

fn segment_matches(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    wildcard_match(&pattern, &name, |c| c == '*', |c, n| c == '?' || c == *n)
}

/// Whether all of `text` matches `pattern`. A pattern item that `is_star` matches any run of
/// text items, and any other item matches one text item by `matches_one`.
fn wildcard_match<P: Copy, T>(
    pattern: &[P],
    text: &[T],
    is_star: impl Fn(P) -> bool,
    matches_one: impl Fn(P, &T) -> bool,
) -> bool {
    let (mut p, mut t) = (0, 0);
    // Where to go back to when a match fails: just after the last star, one text item later.
    let mut retry = None;
    while t < text.len() {
        if p < pattern.len() && is_star(pattern[p]) {
            p += 1;
            retry = Some((p, t));
        } else if p < pattern.len() && matches_one(pattern[p], &text[t]) {
            p += 1;
            t += 1;
        } else if let Some((after_star, from)) = retry {
            p = after_star;
            t = from + 1;
            retry = Some((p, t));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&item| is_star(item))
}
