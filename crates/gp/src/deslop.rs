//! Child processes, scratch space, and the `deslop-please` baseline ratchet.

use std::collections::HashSet;
use std::fmt::Display;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{env, fs};

use serde::Deserialize;

use crate::{Violation, ViolationKind};

#[derive(Deserialize)]
struct Report {
    diagnostics: Vec<Diagnostic>,
}

#[derive(Deserialize)]
struct Diagnostic {
    lint: String,
    key: String,
    message: String,
    file: Option<String>,
}

/// `map_err` adapter naming what failed.
pub(crate) fn failed<E: Display>(what: impl Display) -> impl FnOnce(E) -> String {
    move |err| format!("{what}: {err}")
}

fn output(command: &mut Command) -> Result<Output, String> {
    command
        .output()
        .map_err(|err| format!("{command:?}: {err}"))
}

/// Stdout of a command that must succeed. Non-UTF-8 output fails closed instead of mangling a path.
pub(crate) fn capture(command: &mut Command) -> Result<String, String> {
    let out = output(command)?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{command:?}: {}", stderr.trim()));
    }
    String::from_utf8(out.stdout).map_err(|err| format!("{command:?}: {err}"))
}

pub(crate) fn git(dir: &Path) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir);
    command
}

pub(crate) fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// A private temporary directory, removed on drop.
pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
    pub(crate) fn new() -> Result<Self, String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let nanos = std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0, |age| age.as_nanos());
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = cache_dir().join(format!("tmp-{}-{serial}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).map_err(failed(dir.display()))?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cache_dir() -> PathBuf {
    env::temp_dir().join("gp-deslop-cache")
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.mode() & 0o111 != 0)
}

/// An explicit path must be executable; auto-detection may come up empty.
pub(crate) fn locate(explicit: Option<&Path>) -> Result<Option<PathBuf>, String> {
    if let Some(path) = explicit.filter(|path| !is_executable(path)) {
        return Err(format!(
            "--deslop-bin {} is not an executable file",
            path.display()
        ));
    }
    let named = explicit
        .map(Path::to_path_buf)
        .or_else(|| env_path("DESLOP_BIN"));
    let candidates = named.map_or_else(
        || {
            let home_bin = env_path("HOME").map(|home| home.join(".local/bin"));
            let dirs = env::var_os("PATH").unwrap_or_default();
            let dirs = env::split_paths(&dirs).chain(home_bin);
            dirs.map(|dir| dir.join("deslop-please")).collect()
        },
        |path| vec![path],
    );
    let found = candidates.into_iter().find(|path| is_executable(path));
    // Absolute, because the binary runs from other directories than ours.
    found
        .map(std::path::absolute)
        .transpose()
        .map_err(failed("deslop-please path"))
}

/// Diagnostics in the live tree at `root` that the tree of `base_sha` did not already have.
pub(crate) fn regressions(
    bin: &Path,
    root: &Path,
    base_sha: &str,
) -> Result<Vec<Violation>, String> {
    let (folder, workspace) = (name_of(root), workspace_name(root)?);
    let allow = baseline(bin, root, base_sha, &workspace)?;
    let mut lint = Command::new(bin);
    lint.current_dir(root).arg("--allow").arg(&allow);
    let out = output(lint.arg("--json"))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    // Nothing lintable in the live tree, so nothing regressed; any other missing report is an error.
    if out.stdout.is_empty() && stderr.contains("workspace found in") {
        return Ok(Vec::new());
    }
    let report: Report = serde_json::from_slice(&out.stdout)
        .map_err(|err| format!("{lint:?}: {err}: {}", stderr.trim()))?;
    // Keys of unnamed packages start with the checkout's folder name, so a linked worktree's
    // `feature/lib/x` is the baseline's `workspace/lib/x`.
    let allowed = fs::read_to_string(&allow).map_err(failed(allow.display()))?;
    let allowed = allowed.lines().filter_map(|line| line.split_once(' '));
    let allowed: HashSet<_> = allowed
        .map(|(lint, key)| (lint, rekey(key, &workspace, &workspace)))
        .collect();
    let is_known = |diag: &Diagnostic| {
        let key = rekey(&diag.key, &folder, &workspace);
        folder != workspace && allowed.contains(&(diag.lint.as_str(), key))
    };
    let fresh = report
        .diagnostics
        .into_iter()
        .filter(|diag| !is_known(diag));
    let violations = fresh.map(|diag| Violation {
        kind: ViolationKind::DeslopRegression,
        message: format!("[{}] {}", diag.lint, diag.message),
        path: diag.file,
    });
    Ok(violations.collect())
}

/// The sorted comma-separated members of `key`, those under folder `from` moved to `to`.
fn rekey(key: &str, from: &str, to: &str) -> Vec<String> {
    let in_name = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    let rename = |member: &str| match member.strip_prefix(from) {
        Some(rest) if !rest.starts_with(in_name) => format!("{to}{rest}"),
        _ => member.to_owned(),
    };
    let mut members: Vec<String> = key.split(',').map(rename).collect();
    members.sort_unstable();
    members
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Folder name of the main checkout (or bare repository) that `root` belongs to.
fn workspace_name(root: &Path) -> Result<String, String> {
    let common = capture(git(root).args(["rev-parse", "--git-common-dir"]))?;
    let common = root.join(common.trim_end_matches('\n'));
    let common = common.canonicalize().map_err(failed(common.display()))?;
    let name = match name_of(&common).strip_suffix(".git") {
        Some("") => common.parent().map(name_of).unwrap_or_default(),
        Some(bare) => bare.to_owned(),
        None => name_of(&common),
    };
    Ok(if name.is_empty() { name_of(root) } else { name })
}

/// Cached allow-file listing the debt already present in the tree of `base_sha`.
fn baseline(bin: &Path, root: &Path, base_sha: &str, workspace: &str) -> Result<PathBuf, String> {
    let tree = capture(git(root).args(["rev-parse", &format!("{base_sha}^{{tree}}")]))?;
    let meta = fs::metadata(bin).map_err(failed(bin.display()))?;
    let mut hasher = DefaultHasher::new();
    (bin, meta.len(), meta.modified().ok()).hash(&mut hasher);
    let name = format!("{workspace}-{:016x}-{}.allow", hasher.finish(), tree.trim());
    let cached = cache_dir().join(name);
    if cached.is_file() {
        return Ok(cached);
    }
    let scratch = Scratch::new()?;
    let (tar, allow) = (scratch.0.join(".base.tar"), scratch.0.join(".base.allow"));
    let checkout = scratch.0.join(workspace);
    fs::create_dir(&checkout).map_err(failed(checkout.display()))?;
    fs::write(&allow, "").map_err(failed(allow.display()))?;
    let mut archive = git(root);
    archive.args(["archive", "--format=tar", base_sha, "-o"]);
    capture(archive.arg(&tar))?;
    let mut unpack = Command::new("tar");
    capture(unpack.current_dir(&checkout).arg("-xf").arg(&tar))?;
    let mut update = Command::new(bin);
    update.current_dir(&checkout).arg("--update-allow");
    let out = output(update.arg(&allow))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    // A base without any lintable workspace has no debt: keep the empty allow-file.
    if !out.status.success() && !stderr.contains("workspace found in") {
        return Err(format!("{update:?} on base: {}", stderr.trim()));
    }
    fs::rename(&allow, &cached).map_err(failed(cached.display()))?;
    Ok(cached)
}
