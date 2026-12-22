//! The write scope of a caged program, as plain sets of paths and wildcard patterns.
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
//! granted. At Tier 1 and Tier 2 `<worktree>/.git` is denied; at Tier 1 the main checkout
//! and its `.git` are also out of reach. At Tier 2 `<repo_root>/.git/{hooks,config,info,worktrees}`
//! are in [`deny_write`](Policy::deny_write), whether or not they exist yet.
//!
//! # Scratch
//!
//! A scratch directory is granted only when it neither holds nor lies in the repo root, the
//! home directory, or the worktree. A scratch directory that fails this is left out of the
//! policy.
//!
//! # Protected entries
//!
//! In [`Phase::Build`], `<worktree>/cartridge.toml` and every entry of
//! [`Cartridge::protected_paths`] are denied at every tier. An entry is resolved inside the
//! worktree by the rule of [`crate::paths`], and:
//!
//! - an entry without a wildcard names one path (plus the symlink itself when the entry is a
//!   symlink), which need not exist;
//! - `dir/**` names `dir` itself, and so everything that is or will be below it;
//! - in any other entry `*` and `?` match within one path segment and a `**` segment matches
//!   any number of them; both existing matches and future matching paths are denied.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt as _;
use std::path::{Component, Path, PathBuf};

use crate::cartridge::{Cartridge, FILE_NAME};
use crate::paths::{PathError, PathRejection, normalize_lexical, resolve_components};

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

/// A compiled wildcard denial rooted at a canonical directory.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct DenyGlob {
    /// Canonical base directory under which `segments` match.
    pub(crate) base: PathBuf,
    /// Pattern segments containing at least one wildcard (`*` or `?`).
    pub(crate) segments: Vec<String>,
}

impl DenyGlob {
    fn matches(&self, canonical_path: &Path, case_insensitive: bool) -> bool {
        let Some(relative) = strip_prefix(canonical_path, &self.base, case_insensitive) else {
            return false;
        };
        let rel: Vec<_> = relative.iter().map(OsStr::to_string_lossy).collect();
        (1..=rel.len()).any(|len| {
            wildcard_match(
                &self.segments,
                &rel[..len],
                |segment| segment == "**",
                |segment, name| segment_matches(segment, name, case_insensitive),
            )
        })
    }
}

/// What a protected entry resolves to inside a worktree.
pub(crate) struct ResolvedProtected {
    /// Canonical paths to deny or seal.
    pub(crate) paths: Vec<PathBuf>,
    /// Wildcard pattern to deny future matching paths, if any.
    pub(crate) glob: Option<DenyGlob>,
}

/// What a caged program may write.
///
/// Every path made by [`build_policy`] is canonical: absolute, with every symlink in the part
/// that exists resolved (except protected symlink entries themselves, whose parents are
/// canonical). Each one stands for itself and everything below it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Policy {
    /// The directories the program may write.
    pub write: BTreeSet<PathBuf>,
    /// The paths it may not write, even below a writable directory.
    pub deny_write: BTreeSet<PathBuf>,
    /// The writable directory for temporary files.
    pub scratch_write: Option<PathBuf>,
    pub(crate) deny_globs: BTreeSet<DenyGlob>,
    pub(crate) case_insensitive: bool,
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
    let case_insensitive = is_case_insensitive(&worktree);

    let mut write = BTreeSet::new();
    let mut deny_write = BTreeSet::new();
    let mut deny_globs = BTreeSet::new();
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
        let wt_git = worktree.join(".git");
        deny_write.insert(wt_git.clone());
        if let Ok(resolved) = fs::canonicalize(&wt_git)
            && resolved.starts_with(&worktree)
        {
            deny_write.insert(resolved);
        }
        if tier == Tier::Tier2 {
            check_not_exposing(&repo_root, &home_dir)?;
            let marker = repo_root.join(".git");
            if marker != git_dir {
                deny_write.insert(marker);
            }
            for admin in ["hooks", "config", "info", "worktrees"] {
                let path = git_dir.join(admin);
                if let Ok(target) = fs::canonicalize(&path) {
                    deny_write.insert(target);
                }
                deny_write.insert(path);
            }
            write.insert(repo_root.clone());
        }
        scratch_write =
            scratch_dir.filter(|dir| scratch_allowed(dir, &repo_root, &home_dir, &worktree));
        write.insert(worktree.clone());
    }

    if phase == Phase::Build {
        let protected = cartridge.map_or(&[][..], |c| &c.protected_paths);
        let mut visited = BTreeSet::new();
        for entry in std::iter::once(FILE_NAME).chain(protected.iter().map(String::as_str)) {
            let resolved = resolve_protected_entry(&worktree, entry, case_insensitive, |link| {
                deny_write.insert(link);
            })?;
            for path in resolved.paths {
                collect_internal_symlink_targets(&worktree, &path, &mut visited, &mut deny_write);
                deny_write.insert(path);
            }
            deny_globs.extend(resolved.glob);
        }
    }

    Ok(Policy {
        write,
        deny_write,
        scratch_write,
        deny_globs,
        case_insensitive,
    })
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
            ..Self::default()
        }
    }

    /// Whether the program may write `canonical_path`.
    ///
    /// True when the path equals or descends from [`scratch_write`](Self::scratch_write) or an
    /// entry of [`write`](Self::write), and matches neither [`deny_write`](Self::deny_write) nor
    /// any protected wildcard pattern. Descent goes by whole path components: `/a/bc` is not
    /// below `/a/b`. A path that is relative or holds `..` is never writable.
    #[must_use]
    pub fn allows_write(&self, canonical_path: &Path) -> bool {
        if !canonical_path.is_absolute()
            || canonical_path
                .components()
                .any(|part| part == Component::ParentDir)
        {
            return false;
        }
        let covers =
            |base: &PathBuf| strip_prefix(canonical_path, base, self.case_insensitive).is_some();
        self.write.iter().chain(&self.scratch_write).any(covers)
            && !self.deny_write.iter().any(covers)
            && !self
                .deny_globs
                .iter()
                .any(|glob| glob.matches(canonical_path, self.case_insensitive))
    }

    /// Strict ancestor directories sitting between a writable root and a denied path or glob.
    pub(crate) fn protected_ancestors(&self) -> BTreeSet<&Path> {
        let parents = self.deny_write.iter().filter_map(|path| path.parent());
        let bases = self.deny_globs.iter().map(|glob| glob.base.as_path());
        let mut ancestors = BTreeSet::new();
        for dir in parents.chain(bases) {
            for ancestor in dir.ancestors() {
                if !self
                    .write
                    .iter()
                    .any(|root| ancestor != root && ancestor.starts_with(root))
                    || !ancestors.insert(ancestor)
                {
                    break;
                }
            }
        }
        ancestors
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
    !(overlaps(scratch, repo) || overlaps(scratch, home) || overlaps(scratch, worktree))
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

/// Probes whether the volume holding `dir` folds ASCII filename case.
#[cfg(unix)]
pub(crate) fn is_case_insensitive(dir: &Path) -> bool {
    for ancestor in dir.ancestors() {
        let Some(name) = ancestor.file_name().and_then(OsStr::to_str) else {
            continue;
        };
        let other = if name.bytes().any(|b| b.is_ascii_lowercase()) {
            ancestor.with_file_name(name.to_ascii_uppercase())
        } else if name.bytes().any(|b| b.is_ascii_uppercase()) {
            ancestor.with_file_name(name.to_ascii_lowercase())
        } else {
            continue;
        };
        if let (Ok(a), Ok(b)) = (fs::metadata(ancestor), fs::metadata(&other)) {
            return a.dev() == b.dev() && a.ino() == b.ino();
        }
        return false;
    }
    false
}

#[cfg(not(unix))]
pub(crate) fn is_case_insensitive(_dir: &Path) -> bool {
    false
}

fn strip_prefix<'a>(path: &'a Path, base: &Path, case_insensitive: bool) -> Option<&'a Path> {
    if !case_insensitive {
        return path.strip_prefix(base).ok();
    }
    let mut components = path.components();
    for expected in base.components() {
        let actual = components.next()?;
        if actual != expected {
            let a = actual.as_os_str().to_str()?;
            let b = expected.as_os_str().to_str()?;
            if !a.eq_ignore_ascii_case(b) && a.to_lowercase() != b.to_lowercase() {
                return None;
            }
        }
    }
    Some(components.as_path())
}

/// The paths and optional glob a protected entry names, by the rule of the [module docs](self).
pub(crate) fn resolve_protected_entry(
    worktree_root: &Path,
    raw: &str,
    case_insensitive: bool,
    on_link: impl FnMut(PathBuf),
) -> Result<ResolvedProtected, PathError> {
    let segments = normalize_lexical(raw).map_err(|reason| PathError {
        raw: raw.to_owned(),
        reason,
    })?;
    let prefix_len = segments
        .iter()
        .take_while(|s| !s.contains(['*', '?']))
        .count();
    let (prefix, pattern) = segments.split_at(prefix_len);
    let dir = resolve_components(worktree_root, raw, prefix, on_link)?;
    if pattern.is_empty() || (!prefix.is_empty() && pattern == ["**"]) {
        return Ok(ResolvedProtected {
            paths: vec![dir],
            glob: None,
        });
    }

    let mut matches = Vec::new();
    if dir.is_dir() {
        let mut walk = GlobWalk {
            root: worktree_root,
            pattern,
            raw,
            case_insensitive,
            ancestors: BTreeSet::new(),
            names: Vec::new(),
            matches: &mut matches,
        };
        walk.visit(&dir)?;
    }
    let glob = DenyGlob {
        base: dir,
        segments: pattern.iter().map(|s| (*s).to_owned()).collect(),
    };
    Ok(ResolvedProtected {
        paths: matches,
        glob: Some(glob),
    })
}

/// Collects canonical targets of contained symlinks beneath `dir`.
fn collect_internal_symlink_targets(
    root_c: &Path,
    dir: &Path,
    visited: &mut BTreeSet<PathBuf>,
    out: &mut BTreeSet<PathBuf>,
) {
    if !dir.is_dir() || !visited.insert(dir.to_path_buf()) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            let Ok(target) = fs::canonicalize(entry.path()) else {
                continue;
            };
            if target.starts_with(root_c) {
                collect_internal_symlink_targets(root_c, &target, visited, out);
                out.insert(target);
            }
        } else if kind.is_dir() {
            collect_internal_symlink_targets(root_c, &entry.path(), visited, out);
        }
    }
}

/// Track the active ancestry, not all visited directories: aliases can match different patterns.
struct GlobWalk<'a> {
    root: &'a Path,
    pattern: &'a [&'a str],
    raw: &'a str,
    case_insensitive: bool,
    ancestors: BTreeSet<PathBuf>,
    names: Vec<String>,
    matches: &'a mut Vec<PathBuf>,
}

impl GlobWalk<'_> {
    fn visit(&mut self, dir: &Path) -> Result<(), PathError> {
        if !self.ancestors.insert(dir.to_path_buf()) {
            return Ok(());
        }
        let raw = self.raw;
        let io_error = |err: io::Error| PathError {
            raw: raw.to_owned(),
            reason: PathRejection::Io { kind: err.kind() },
        };
        for entry in fs::read_dir(dir).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let kind = entry.file_type().map_err(io_error)?;
            let path = entry.path();
            let target = if kind.is_symlink() {
                let Ok(target) = fs::canonicalize(&path) else {
                    continue;
                };
                if !target.starts_with(self.root) {
                    continue;
                }
                Some(target)
            } else {
                None
            };
            self.names
                .push(entry.file_name().to_string_lossy().into_owned());
            if wildcard_match(
                self.pattern,
                &self.names,
                |segment| *segment == "**",
                |segment, name| segment_matches(segment, name, self.case_insensitive),
            ) {
                self.matches.push(path);
                self.matches.extend(target);
            } else if (self.names.len() < self.pattern.len() || self.pattern.contains(&"**"))
                && (kind.is_dir() || target.as_ref().is_some_and(|p| p.is_dir()))
            {
                self.visit(target.as_deref().unwrap_or(&path))?;
            }
            self.names.pop();
        }
        self.ancestors.remove(dir);
        Ok(())
    }
}

fn segment_matches(pattern: &str, name: &str, case_insensitive: bool) -> bool {
    if pattern.is_ascii() && name.is_ascii() {
        return wildcard_match(
            pattern.as_bytes(),
            name.as_bytes(),
            |c| *c == b'*',
            |c, n| *c == b'?' || c == n || (case_insensitive && c.eq_ignore_ascii_case(n)),
        );
    }
    let pattern: Vec<char> = if case_insensitive {
        pattern.to_lowercase().chars().collect()
    } else {
        pattern.chars().collect()
    };
    let name: Vec<char> = if case_insensitive {
        name.to_lowercase().chars().collect()
    } else {
        name.chars().collect()
    };
    wildcard_match(&pattern, &name, |c| *c == '*', |c, n| *c == '?' || *c == *n)
}

/// Whether all of `text` matches `pattern`. A pattern item that `is_star` matches any run of
/// text items, and any other item matches one text item by `matches_one`.
fn wildcard_match<P, T>(
    pattern: &[P],
    text: &[T],
    is_star: impl Fn(&P) -> bool,
    matches_one: impl Fn(&P, &T) -> bool,
) -> bool {
    let (mut p, mut t) = (0, 0);
    // Where to go back to when a match fails: just after the last star, one text item later.
    let mut retry = None;
    while t < text.len() {
        if p < pattern.len() && is_star(&pattern[p]) {
            p += 1;
            retry = Some((p, t));
        } else if p < pattern.len() && matches_one(&pattern[p], &text[t]) {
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
    pattern[p..].iter().all(is_star)
}
