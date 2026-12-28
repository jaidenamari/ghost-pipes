use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Args;
use serde::{Deserialize, Serialize};

use crate::hygiene::{DiffMass, compute_numstat, run_hygiene};
use crate::workflows::{
    Harness, Role, WorkflowOpts, compile_bundle, find_tube, parse_workflow_csv, prepare_imbue,
    ratchet_tube, resolve_tube_workflows,
};
use crate::{
    RepoIdentity, atomic_write, checkout_root, diff_changed_paths, git, git_bytes, git_ok,
    git_status_z, git_stdin, gp_state_dir, has_ext, repo_identity, utc_now_iso, verify_commit,
    write_json, write_working_tree,
};

/// Largest diff a surgical lane may release without human review.
const SURGICAL_MAX_FILES: usize = 8;
const SURGICAL_MAX_LINES: usize = 250;

const REGENERABLE_CACHE_DIRS: &[&str] = &[
    "target",
    "node_modules",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".turbo",
    ".parcel-cache",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".cache",
    ".gradle",
];

fn default_stage() -> String {
    "intake".into()
}

#[derive(Debug, Clone, Args)]
pub struct OpenArgs {
    pub lane: String,
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
    #[arg(long)]
    pub branch: Option<String>,
    /// Commit the lane is measured against and a new branch starts at [default: HEAD]
    #[arg(long, value_name = "REF")]
    pub base: Option<String>,
    #[command(flatten)]
    pub wf: WorkflowOpts,
    #[arg(long, value_enum)]
    pub harness: Option<Harness>,
    #[arg(long)]
    pub goal: Option<String>,
    #[arg(long)]
    pub in_place: bool,
    #[arg(long)]
    pub force: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, Args)]
pub struct StageArgs {
    pub lane: String,
    pub stage: String,
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
    #[arg(long, value_enum)]
    pub role: Option<Role>,
    #[arg(long)]
    pub note: Option<String>,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, Args)]
pub struct CloseArgs {
    pub lane: String,
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
    #[arg(long)]
    pub gate: Option<String>,
    #[arg(long)]
    pub in_place: bool,
    #[arg(long)]
    pub remove_worktree: bool,
    #[arg(long)]
    pub discard_worktree: bool,
    #[arg(long)]
    pub force: bool,
    /// After closing, surface the branch into the primary working tree for review
    #[arg(long)]
    pub surface: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, Args)]
pub struct SurfaceArgs {
    pub lane: String,
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
    /// Move the lane worktree to the trash instead of leaving it detached
    #[arg(long)]
    pub remove_worktree: bool,
    /// Surface a lane that is open, failed its gate, or moved past its receipt
    #[arg(long)]
    pub force: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StageStamp {
    pub stage: String,
    pub role: Option<Role>,
    pub tree_sha: String,
    pub at: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaneMeta {
    pub lane: String,
    pub repo: String,
    pub branch: String,
    #[serde(default)]
    pub tube: Option<String>,
    #[serde(default)]
    pub role: Option<Role>,
    #[serde(default = "default_stage")]
    pub stage: String,
    pub workflows: Vec<String>,
    pub harness: Option<Harness>,
    pub base_sha: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaneRecord {
    #[serde(flatten)]
    pub meta: LaneMeta,
    pub worktree: String,
    pub in_place: bool,
    pub goal: Option<String>,
    pub bundle_path: String,
    pub argv: Option<Vec<String>>,
    pub status: String,
    pub opened_at: String,
    pub closed_at: Option<String>,
    #[serde(default)]
    pub transitions: Vec<StageStamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trashed_to: Option<String>,
    #[serde(flatten)]
    pub surfaced: Option<Surfaced>,
}

/// Where the verified commit stays reachable once its branch is reset to `base_sha`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Surfaced {
    pub verified_ref: String,
    pub verified_sha: String,
    pub surfaced_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SurfaceReceipt {
    #[serde(flatten)]
    pub meta: LaneMeta,
    pub repo_root: String,
    pub files_changed: usize,
    #[serde(flatten)]
    pub surfaced: Surfaced,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trashed_to: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Release {
    pub effective_tube: String,
    pub release_valve: ReleaseValve,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReleaseValve {
    ReadOnly,
    Hold,
    AutoPr,
    HumanReview,
}

impl ReleaseValve {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Hold => "hold",
            Self::AutoPr => "auto-pr",
            Self::HumanReview => "human-review",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardRow {
    #[serde(flatten)]
    pub meta: LaneMeta,
    pub head_sha: String,
    #[serde(flatten)]
    pub mass: DiffMass,
    /// Absent unless the lane is closed and `HEAD` still matches its receipt.
    #[serde(flatten)]
    pub release: Option<Release>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloseReceipt {
    #[serde(flatten)]
    pub meta: LaneMeta,
    pub head_sha: String,
    pub tree_sha: String,
    #[serde(default)]
    pub dirty: bool,
    #[serde(flatten)]
    pub mass: DiffMass,
    /// Absent only in receipts written without a verdict.
    #[serde(flatten)]
    pub release: Option<Release>,
    pub hygiene_ok: bool,
    pub hygiene_findings: Vec<String>,
    pub gate_cmd: Option<String>,
    pub gate_status: String,
    pub gate_exit: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trashed_to: Option<String>,
    pub closed_at: String,
    /// Reported to the caller only; `lane.json` is the durable surface record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<SurfaceReceipt>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrashEntry {
    pub repo_key: String,
    pub name: String,
    pub path: String,
    pub bytes: u64,
}

fn validate_ident(val: &str, kind: &str) -> Result<(), String> {
    let ok = !val.is_empty()
        && val
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    ok.then_some(())
        .ok_or_else(|| format!("invalid {kind} '{val}'"))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    serde_json::from_str(&raw).map_err(|e| format!("parse {}: {e}", path.display()))
}

#[must_use]
pub fn is_doc_path(path: &str) -> bool {
    let lc = path.replace('\\', "/").to_ascii_lowercase();
    has_ext(&lc, &["md", "html", "png", "svg"])
        || ["docs/", "specs/", "notes/", "research/"]
            .iter()
            .any(|p| lc.starts_with(p))
}

fn is_sensitive_filename(name: &str) -> bool {
    let lc = name.to_ascii_lowercase();
    lc == ".env"
        || lc.starts_with(".env.")
        || lc.contains(".local")
        || lc.contains("secret")
        || lc.contains(".sqlite")
        || has_ext(&lc, &["env", "key", "pem", "p12", "pfx", "db"])
}

const MAX_IGNORED_EXPAND: usize = 64;
const MAX_IGNORED_DEPTH: usize = 64;

struct IgnoredWalk<'a> {
    base: &'a Path,
    sensitive_only: bool,
    limit: usize,
    out: &'a mut Vec<String>,
    truncated: bool,
    skipped_ds_store: bool,
}

impl IgnoredWalk<'_> {
    fn walk(&mut self, rel: &str, depth: usize) {
        if depth == 0 {
            self.out.push(format!("{}/", rel.trim_end_matches('/')));
            return;
        }
        let Ok(rd) = fs::read_dir(self.base.join(rel)) else {
            self.out.push(format!("{}/", rel.trim_end_matches('/')));
            return;
        };
        let mut entries: Vec<_> = rd.filter_map(Result::ok).collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == ".DS_Store" {
                self.skipped_ds_store = true;
                continue;
            }
            if self.out.len() >= self.limit {
                self.truncated = true;
                return;
            }
            let child_rel = if rel.is_empty() {
                name.clone()
            } else {
                format!("{}/{name}", rel.trim_end_matches('/'))
            };
            let is_dir = entry.file_type().is_ok_and(|ft| ft.is_dir());
            if self.sensitive_only {
                if is_sensitive_filename(&name) {
                    self.out.push(child_rel);
                } else if is_dir {
                    self.walk(&child_rel, depth - 1);
                }
            } else if is_dir {
                self.walk(&child_rel, depth - 1);
            } else {
                self.out.push(child_rel);
            }
        }
    }
}

fn blocking_ignored_paths(wt: &Path, ignored: &[String]) -> Vec<String> {
    let mut blocking = Vec::new();
    for entry in ignored {
        let norm = entry.replace('\\', "/");
        let trimmed = norm.trim_end_matches('/');
        if trimmed.rsplit('/').next() == Some(".DS_Store") {
            continue;
        }
        let is_dir = norm.ends_with('/')
            || wt
                .join(trimmed)
                .symlink_metadata()
                .is_ok_and(|m| m.is_dir());
        if is_dir {
            let leaf = trimmed.rsplit('/').next().unwrap_or("");
            let sensitive_only = REGENERABLE_CACHE_DIRS.contains(&leaf);
            let start = blocking.len();
            let mut walker = IgnoredWalk {
                base: wt,
                sensitive_only,
                limit: start.saturating_add(MAX_IGNORED_EXPAND),
                out: &mut blocking,
                truncated: false,
                skipped_ds_store: false,
            };
            walker.walk(trimmed, MAX_IGNORED_DEPTH);
            let (truncated, skipped_ds_store) = (walker.truncated, walker.skipped_ds_store);
            if truncated {
                blocking.push(format!("{trimmed}/... (truncated)"));
            } else if !sensitive_only && blocking.len() == start && !skipped_ds_store {
                blocking.push(entry.clone());
            }
            continue;
        }
        blocking.push(norm);
    }
    blocking
}

fn allocate_worktree_dir(
    state: &Path,
    ident: &RepoIdentity,
    lane: &str,
) -> Result<PathBuf, String> {
    let common_s = ident.common_git_dir.display().to_string();
    let short_parent = state.join("worktrees").join(&ident.repo_name);
    let marker = short_parent.join(".gp-repo");
    let short_lane = short_parent.join(lane);

    let owned_by_other = if marker.is_file() {
        fs::read_to_string(&marker).map_or(true, |s| s.trim() != common_s)
    } else if short_lane.join(".git").exists() {
        repo_identity(&short_lane).ok().map(|i| i.common_git_dir)
            != Some(ident.common_git_dir.clone())
    } else if short_parent.is_dir() {
        subdirs(&short_parent).ok().into_iter().flatten().any(|d| {
            d.join(".git").exists()
                && repo_identity(&d).ok().map(|i| i.common_git_dir)
                    != Some(ident.common_git_dir.clone())
        })
    } else {
        false
    };

    let parent = if owned_by_other {
        state.join("worktrees").join(&ident.board_key)
    } else {
        short_parent
    };
    fs::create_dir_all(&parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    atomic_write(&parent.join(".gp-repo"), format!("{common_s}\n").as_bytes())?;
    Ok(parent.join(lane))
}

pub fn open_lane(gp_home: &Path, opts: &OpenArgs) -> Result<LaneRecord, String> {
    validate_ident(&opts.lane, "lane")?;
    let ident = repo_identity(&opts.repo)?;
    let state = gp_state_dir()?;
    let ldir = state.join("board").join(&ident.board_key).join(&opts.lane);

    let explicit = parse_workflow_csv(&opts.wf.workflows);
    let resolved = resolve_tube_workflows(
        opts.wf.tube.as_deref(),
        opts.wf.role,
        &explicit,
        &opts.wf.for_paths,
        opts.wf.exact,
    )?;

    let base = match opts.base.as_deref() {
        Some(r) => {
            Some(verify_commit(&opts.repo, r).map_err(|e| format!("invalid --base '{r}': {e}"))?)
        }
        None => None,
    };
    // A base the lane does not contain would diff as reverting whatever that base added.
    let require_contains_base = |dir: &Path, tip: &str| match &base {
        Some(b) if !git_ok(dir, &["merge-base", "--is-ancestor", b, tip]) => Err(format!(
            "--base {} is not an ancestor of {tip} in {}; pass their merge-base or rebase first",
            short_sha(b),
            dir.display()
        )),
        _ => Ok(()),
    };

    let (wt, branch) = if opts.in_place {
        let top = checkout_root(&opts.repo)?;
        require_contains_base(&top, "HEAD")?;
        let cur = git(&top, &["rev-parse", "--abbrev-ref", "HEAD"])?
            .trim()
            .into();
        (top, opts.branch.clone().unwrap_or(cur))
    } else {
        let wt = allocate_worktree_dir(&state, &ident, &opts.lane)?;
        let br = opts
            .branch
            .clone()
            .unwrap_or_else(|| format!("gp/{}", opts.lane));
        if wt.join(".git").exists() {
            if repo_identity(&wt)?.common_git_dir != ident.common_git_dir {
                return Err(format!("worktree {} belongs to another repo", wt.display()));
            }
            require_contains_base(&wt, "HEAD")?;
        } else {
            let wt_s = wt.display().to_string();
            let br_ref = format!("refs/heads/{br}");
            let exists = git_ok(
                &ident.common_git_dir,
                &["show-ref", "--verify", "--quiet", &br_ref],
            );
            if exists {
                require_contains_base(&ident.common_git_dir, &br_ref)?;
                git(&ident.common_git_dir, &["worktree", "add", &wt_s, &br])?;
            } else {
                let start = match &base {
                    Some(b) => b.clone(),
                    None => verify_commit(&opts.repo, "HEAD")?,
                };
                git(
                    &ident.common_git_dir,
                    &["worktree", "add", "-b", &br, &wt_s, &start],
                )?;
            }
        }
        (wt, br)
    };

    let prev = read_json::<LaneRecord>(&ldir.join("lane.json"))
        .ok()
        .filter(|p| p.status == "open");
    if let Some(ref p) = prev
        && !opts.force
        && (p.meta.tube != resolved.0
            || Path::new(&p.worktree) != wt.as_path()
            || base.as_ref().is_some_and(|b| *b != p.meta.base_sha))
    {
        return Err(format!(
            "lane '{}' is already open with tube={} base={} worktree={}; pass --force to replace",
            opts.lane,
            p.meta.tube.as_deref().unwrap_or("-"),
            short_sha(&p.meta.base_sha),
            p.worktree
        ));
    }

    let (prev_base, cur_stage, transitions) = match prev {
        Some(p) => (Some(p.meta.base_sha), p.meta.stage, p.transitions),
        None => (None, default_stage(), Vec::new()),
    };
    let base_sha = match base.or(prev_base) {
        Some(b) => b,
        None => verify_commit(&wt, "HEAD")?,
    };
    let bpath = ldir.join("BUNDLE.md");
    let argv = if let Some(h) = opts.harness {
        Some(
            prepare_imbue(
                gp_home,
                h,
                &resolved,
                &wt,
                &opts.wf,
                opts.goal.as_deref(),
                Some(&bpath),
            )?
            .argv,
        )
    } else {
        atomic_write(&bpath, compile_bundle(gp_home, &resolved.1)?.as_bytes())?;
        None
    };

    let meta = LaneMeta {
        lane: opts.lane.clone(),
        repo: ident.repo_name,
        branch,
        tube: resolved.0,
        role: opts.wf.role,
        stage: cur_stage,
        workflows: resolved.1,
        harness: opts.harness,
        base_sha,
    };
    let rec = LaneRecord {
        meta,
        worktree: wt.display().to_string(),
        in_place: opts.in_place,
        goal: opts.goal.clone(),
        bundle_path: bpath.display().to_string(),
        argv,
        status: "open".into(),
        opened_at: utc_now_iso(),
        closed_at: None,
        transitions,
        trashed_to: None,
        surfaced: None,
    };
    write_json(&ldir.join("lane.json"), &rec)?;
    Ok(rec)
}

pub fn stage_lane(opts: &StageArgs) -> Result<StageStamp, String> {
    validate_ident(&opts.lane, "lane")?;
    validate_ident(&opts.stage, "stage")?;
    let ident = repo_identity(&opts.repo)?;
    let lfile = gp_state_dir()?
        .join("board")
        .join(&ident.board_key)
        .join(&opts.lane)
        .join("lane.json");
    let mut rec: LaneRecord = read_json(&lfile)?;
    let wt = Path::new(&rec.worktree);
    if !wt.is_dir() {
        return Err(format!("lane worktree missing: {}", wt.display()));
    }
    let tree_sha = git(wt, &["rev-parse", "HEAD^{tree}"])?.trim().to_string();
    let stamp = StageStamp {
        stage: opts.stage.clone(),
        role: opts.role.or(rec.meta.role),
        tree_sha,
        at: utc_now_iso(),
        note: opts.note.clone(),
    };
    rec.meta.stage.clone_from(&opts.stage);
    if opts.role.is_some() {
        rec.meta.role = opts.role;
    }
    rec.transitions.push(stamp.clone());
    write_json(&lfile, &rec)?;
    Ok(stamp)
}

pub fn list_board(repo_filter: Option<&Path>, all: bool) -> Result<Vec<BoardRow>, String> {
    let root = gp_state_dir()?.join("board");
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let want = match repo_filter {
        Some(r) => Some(repo_identity(r)?.board_key),
        None => None,
    };
    let mut rows = Vec::new();
    for rdir in subdirs(&root)? {
        if want
            .as_deref()
            .is_some_and(|w| rdir.file_name().and_then(|s| s.to_str()) != Some(w))
        {
            continue;
        }
        for ldir in subdirs(&rdir)? {
            let lfile = ldir.join("lane.json");
            if !lfile.is_file() {
                continue;
            }
            let rec: LaneRecord = read_json(&lfile)?;
            if !all && rec.status != "open" {
                continue;
            }
            let wt = Path::new(&rec.worktree);
            let receipt = read_json::<CloseReceipt>(&ldir.join("receipt.json")).ok();
            let (head_sha, mass) = if wt.is_dir() {
                let h = git(wt, &["rev-parse", "HEAD"])
                    .map_or_else(|_| rec.meta.base_sha.clone(), |s| s.trim().into());
                (h, compute_numstat(wt, Some(&rec.meta.base_sha)))
            } else if let Some(r) = &receipt {
                (r.head_sha.clone(), r.mass.clone())
            } else {
                (rec.meta.base_sha.clone(), DiffMass::default())
            };
            let release = receipt
                .filter(|r| rec.status == "closed" && r.head_sha == head_sha)
                .and_then(|r| r.release);
            rows.push(BoardRow {
                meta: rec.meta,
                head_sha,
                mass,
                release,
                status: rec.status,
            });
        }
    }
    Ok(rows)
}

fn run_gate(cmd: &str, wt: &Path) -> (String, Option<i32>) {
    match Command::new("sh")
        .args(["-c", cmd])
        .current_dir(wt)
        .status()
    {
        Ok(st) if st.success() => ("passed".into(), Some(0)),
        Ok(st) => {
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                if let Some(sig) = st.signal() {
                    return ("failed".into(), Some(128 + sig));
                }
            }
            let code = st.code().unwrap_or(1);
            let label = if matches!(code, 126 | 127) {
                "unavailable"
            } else {
                "failed"
            };
            (label.into(), Some(code))
        }
        Err(_) => ("unavailable".into(), None),
    }
}

fn is_merged_into(common_git_dir: &Path, target: &str, head_sha: &str) -> bool {
    if git_ok(
        common_git_dir,
        &["merge-base", "--is-ancestor", head_sha, target],
    ) {
        return true;
    }
    let Ok(target_tree) = git(
        common_git_dir,
        &["rev-parse", &format!("{target}^{{tree}}")],
    ) else {
        return false;
    };
    git(
        common_git_dir,
        &["merge-tree", "--write-tree", target, head_sha],
    )
    .is_ok_and(|merged_tree| merged_tree.trim() == target_tree.trim())
}

fn is_worktree_locked(common_git_dir: &Path, wt: &Path) -> bool {
    let wt_git = fs::canonicalize(wt)
        .unwrap_or_else(|_| wt.to_path_buf())
        .join(".git");
    let wt_admin = common_git_dir.join("worktrees");
    subdirs(&wt_admin).ok().into_iter().flatten().any(|dir| {
        if !dir.join("locked").exists() {
            return false;
        }
        fs::read_to_string(dir.join("gitdir")).is_ok_and(|s| {
            let p = PathBuf::from(s.trim());
            fs::canonicalize(&p).unwrap_or(p) == wt_git
        })
    })
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("mkdir {}: {e}", dst.display()))?;
    for entry in fs::read_dir(src).map_err(|e| format!("read {}: {e}", src.display()))? {
        let entry = entry.map_err(|e| format!("entry: {e}"))?;
        let (sp, dp) = (entry.path(), dst.join(entry.file_name()));
        let ft = entry.file_type().map_err(|e| format!("type: {e}"))?;
        if ft.is_dir() {
            copy_dir_recursive(&sp, &dp)?;
        } else if ft.is_symlink() {
            #[cfg(unix)]
            {
                let target = fs::read_link(&sp).map_err(|e| format!("readlink: {e}"))?;
                std::os::unix::fs::symlink(target, &dp).map_err(|e| format!("symlink: {e}"))?;
            }
        } else {
            fs::copy(&sp, &dp).map_err(|e| format!("copy {}: {e}", sp.display()))?;
        }
    }
    Ok(())
}

fn trash_worktree(
    state: &Path,
    board_key: &str,
    lane: &str,
    wt: &Path,
    common_git_dir: &Path,
) -> Result<PathBuf, String> {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let dest = state
        .join("trash")
        .join(board_key)
        .join(format!("{lane}-{ms}"));
    if let Some(p) = dest.parent() {
        fs::create_dir_all(p).map_err(|e| format!("mkdir {}: {e}", p.display()))?;
    }
    if let Err(err) = fs::rename(wt, &dest) {
        if err.raw_os_error() == Some(18) {
            copy_dir_recursive(wt, &dest)?;
            fs::remove_dir_all(wt).map_err(|e| format!("remove {}: {e}", wt.display()))?;
        } else {
            return Err(format!(
                "trash {} -> {}: {err}",
                wt.display(),
                dest.display()
            ));
        }
    }
    git(common_git_dir, &["worktree", "prune"])?;
    Ok(dest)
}

/// Reasons `wt` cannot move to the trash even when its commits are safe elsewhere.
fn removal_blockers(common_git_dir: &Path, wt: &Path, ignored: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    if is_worktree_locked(common_git_dir, wt) {
        out.push(format!("worktree {} is locked", wt.display()));
    }
    let non_build = blocking_ignored_paths(wt, ignored);
    if !non_build.is_empty() {
        out.push(format!(
            "refusing --remove-worktree; non-build ignored files would be lost: {}",
            non_build.join(", ")
        ));
    }
    out
}

fn gate_allows_surface(gate_status: &str) -> bool {
    matches!(gate_status, "passed" | "skipped")
}

struct SurfacePlan {
    repo_root: PathBuf,
    on_branch: bool,
    verified_sha: String,
    /// NUL-terminated paths absent from the base.
    added: Vec<u8>,
    files_changed: usize,
}

/// Checks every surface precondition without changing a worktree or ref.
fn plan_surface(
    ident: &RepoIdentity,
    rec: &LaneRecord,
    closed_head: Option<&str>,
    remove_worktree: bool,
) -> Result<SurfacePlan, String> {
    let (common, wt) = (ident.common_git_dir.as_path(), Path::new(&rec.worktree));
    let branch_ref = format!("refs/heads/{}", rec.meta.branch);
    if remove_worktree && rec.in_place {
        return Err("in-place lane has no worktree to remove; omit --remove-worktree".into());
    }
    let verified_sha = if wt.is_dir() {
        let st = git_status_z(wt)?;
        if !st.dirty_non_ignored.is_empty() {
            return Err(format!(
                "lane worktree {} is not clean: {}",
                wt.display(),
                st.dirty_non_ignored.join(", ")
            ));
        }
        if remove_worktree {
            let blockers = removal_blockers(common, wt, &st.ignored);
            if !blockers.is_empty() {
                return Err(blockers.join("; "));
            }
        }
        verify_commit(wt, "HEAD")?
    } else {
        closed_head
            .ok_or_else(|| format!("no worktree at {} and no close receipt", wt.display()))?
            .to_string()
    };
    let tip = verify_commit(common, &branch_ref)?;
    if tip != verified_sha {
        return Err(format!(
            "branch {} is at {}, not the lane's commit {}",
            rec.meta.branch,
            short_sha(&tip),
            short_sha(&verified_sha)
        ));
    }

    let list = git(common, &["worktree", "list", "--porcelain"])?;
    let holds_branch = |attrs: &str| {
        attrs
            .lines()
            .any(|l| l.strip_prefix("branch ") == Some(&branch_ref))
    };
    let mut entries = list
        .split("\n\n")
        .filter_map(|b| b.strip_prefix("worktree ")?.split_once('\n'));
    let (primary, attrs) = entries.next().ok_or("git lists no primary worktree")?;
    if attrs.lines().any(|l| l == "bare") {
        return Err(format!(
            "{primary} is bare; there is no primary working tree to surface into"
        ));
    }
    let releasable = fs::canonicalize(wt).ok().filter(|_| !rec.in_place);
    if let Some((held, _)) =
        entries.find(|(p, attrs)| holds_branch(attrs) && fs::canonicalize(p).ok() != releasable)
    {
        return Err(format!(
            "branch {} is checked out at {held}",
            rec.meta.branch
        ));
    }
    let repo_root = checkout_root(Path::new(primary))?;
    let root_st = git_status_z(&repo_root)?;
    if !root_st.dirty_non_ignored.is_empty() {
        return Err(format!(
            "primary working tree {} is not clean: {}",
            repo_root.display(),
            root_st.dirty_non_ignored.join(", ")
        ));
    }

    // `--no-renames` keeps a renamed file's new path in the added set.
    let changed_since = |from: &str| {
        let args = ["diff", "--name-status", "--no-renames", "-z"];
        git_bytes(&repo_root, &[&args[..], &[from, &verified_sha]].concat())
    };
    let from_root = changed_since("HEAD")?;
    let is_ignored_file = |p: &Path| {
        let rel = p.to_string_lossy();
        fs::symlink_metadata(repo_root.join(p)).is_ok_and(|m| !m.is_dir())
            && root_st
                .ignored
                .iter()
                .any(|i| *i == rel || (i.ends_with('/') && rel.starts_with(i.as_str())))
    };
    for (_, path) in name_status(&from_root).filter(|(st, _)| *st == b"A") {
        let path = String::from_utf8_lossy(path);
        if let Some(hit) = Path::new(&*path).ancestors().find(|a| is_ignored_file(a)) {
            return Err(format!(
                "surfacing would overwrite ignored file {}",
                repo_root.join(hit).display()
            ));
        }
    }
    let (mut added, mut files_changed) = (Vec::new(), 0);
    for (st, path) in name_status(&changed_since(&rec.meta.base_sha)?) {
        files_changed += 1;
        if st == b"A" {
            added.extend_from_slice(path);
            added.push(0);
        }
    }
    Ok(SurfacePlan {
        repo_root,
        on_branch: holds_branch(attrs),
        verified_sha,
        added,
        files_changed,
    })
}

fn name_status(raw: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut fields = raw.split(|&b| b == 0);
    std::iter::from_fn(move || Some((fields.next()?, fields.next()?)))
}

fn apply_surface(
    state: &Path,
    ident: &RepoIdentity,
    rec: &mut LaneRecord,
    plan: SurfacePlan,
    remove_worktree: bool,
) -> Result<SurfaceReceipt, String> {
    let (common, root) = (ident.common_git_dir.as_path(), plan.repo_root.as_path());
    let lane = rec.meta.lane.as_str();
    let lfile = state
        .join("board")
        .join(&ident.board_key)
        .join(lane)
        .join("lane.json");
    let verified_ref = format!("refs/gp/verified/{lane}");
    git(common, &["update-ref", &verified_ref, &plan.verified_sha])?;

    let wt = Path::new(&rec.worktree);
    if !rec.in_place && wt.is_dir() {
        if remove_worktree {
            let dest = trash_worktree(state, &ident.board_key, lane, wt, common)?;
            rec.trashed_to = Some(dest.display().to_string());
            write_json(&lfile, rec)?;
        } else {
            git(wt, &["checkout", "--detach", &plan.verified_sha])?;
        }
    }
    if !plan.on_branch {
        let args = ["checkout", "--no-overwrite-ignore", &rec.meta.branch, "--"];
        git(root, &args)?;
    }
    git(root, &["reset", "--mixed", &rec.meta.base_sha])?;
    if !plan.added.is_empty() {
        // `-f` because a lane may track files its own ignore rules match.
        let args = [
            "--literal-pathspecs",
            "add",
            "-N",
            "-f",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ];
        git_stdin(root, &args, &plan.added)?;
    }

    let surfaced = Surfaced {
        verified_ref,
        verified_sha: plan.verified_sha,
        surfaced_at: utc_now_iso(),
    };
    rec.surfaced = Some(surfaced.clone());
    write_json(&lfile, rec)?;
    Ok(SurfaceReceipt {
        meta: rec.meta.clone(),
        repo_root: root.display().to_string(),
        files_changed: plan.files_changed,
        surfaced,
        trashed_to: rec.trashed_to.clone(),
    })
}

pub fn surface_lane(opts: &SurfaceArgs) -> Result<SurfaceReceipt, String> {
    validate_ident(&opts.lane, "lane")?;
    let ident = repo_identity(&opts.repo)?;
    let state = gp_state_dir()?;
    let ldir = state.join("board").join(&ident.board_key).join(&opts.lane);
    let mut rec: LaneRecord = read_json(&ldir.join("lane.json"))?;
    let receipt = read_json::<CloseReceipt>(&ldir.join("receipt.json")).ok();
    let gate = receipt.as_ref().map_or("missing", |r| &r.gate_status);
    if !opts.force && (rec.status != "closed" || !gate_allows_surface(gate)) {
        return Err(format!(
            "lane '{}' is {} with gate {gate}; close it with a passing gate or pass --force",
            opts.lane, rec.status
        ));
    }
    let closed_head = receipt.as_ref().map(|r| r.head_sha.as_str());
    let plan = plan_surface(&ident, &rec, closed_head, opts.remove_worktree)?;
    if !opts.force && closed_head != Some(&plan.verified_sha) {
        return Err(format!(
            "lane '{}' moved to {} after it closed; re-close it or pass --force",
            opts.lane,
            short_sha(&plan.verified_sha)
        ));
    }
    apply_surface(&state, &ident, &mut rec, plan, opts.remove_worktree)
}

pub fn close_lane(opts: &CloseArgs) -> Result<CloseReceipt, String> {
    validate_ident(&opts.lane, "lane")?;
    if opts.in_place && opts.remove_worktree {
        return Err("cannot combine --in-place with --remove-worktree".into());
    }
    let ident = repo_identity(&opts.repo)?;
    let state = gp_state_dir()?;
    let ldir = state.join("board").join(&ident.board_key).join(&opts.lane);
    let lfile = ldir.join("lane.json");
    let mut rec: LaneRecord = read_json(&lfile)?;
    if opts.in_place && !rec.in_place {
        return Err(format!(
            "lane '{}' is a worktree lane (not opened with --in-place); omit --in-place to close it",
            opts.lane
        ));
    }
    if rec.status == "closed" && !opts.force {
        return Err(format!(
            "lane '{}' is already closed; pass --force to re-close",
            opts.lane
        ));
    }
    let wt = PathBuf::from(&rec.worktree);
    if !wt.is_dir() {
        return Err(format!("lane worktree missing: {}", wt.display()));
    }

    let pre_tree = git(&wt, &["rev-parse", "HEAD^{tree}"])?.trim().to_string();
    let pre_status = git_status_z(&wt)?;
    let hyg = run_hygiene(&wt, Some(&rec.meta.base_sha), false)?;
    let (gate_status, gate_exit) = match opts.gate.as_deref() {
        None => ("skipped".to_string(), None),
        Some(cmd) => run_gate(cmd, &wt),
    };

    // Re-check status & HEAD^{tree} after the gate runs so gate side-effects cannot forge a clean receipt.
    let head_sha = git(&wt, &["rev-parse", "HEAD"])?.trim().to_string();
    let post_tree = git(&wt, &["rev-parse", "HEAD^{tree}"])?.trim().to_string();
    let post_status = git_status_z(&wt)?;
    let is_dirty = !post_status.dirty_non_ignored.is_empty();
    let gate_mutated = opts.gate.is_some()
        && (post_tree != pre_tree || post_status.dirty_non_ignored != pre_status.dirty_non_ignored);

    let declared = rec.meta.tube.as_deref().and_then(find_tube);
    let read_only = declared.is_some_and(|t| t.read_only_code);
    let touched = diff_changed_paths(&wt, &rec.meta.base_sha)?;
    let non_doc: Vec<_> = touched
        .iter()
        .map(String::as_str)
        .filter(|p| read_only && !is_doc_path(p))
        .collect();

    let mut blockers = Vec::new();
    if !opts.force {
        if gate_mutated {
            blockers.push(
                "gate modified worktree files; inspect and commit so tree_sha matches what passed"
                    .into(),
            );
        } else if is_dirty {
            blockers.push("uncommitted changes in worktree; commit or clean before closing".into());
        }
        if !hyg.ok {
            blockers.push(format!("hygiene failed ({})", hyg.findings.join("; ")));
        }
        if opts.gate.is_some() && gate_status != "passed" {
            blockers.push(format!("gate {gate_status}"));
        }
        if !non_doc.is_empty() {
            blockers.push(format!(
                "read-only tube touched non-doc files: {}",
                non_doc.join(", ")
            ));
        }
    }

    if opts.remove_worktree && !rec.in_place && !opts.discard_worktree {
        blockers.extend(
            removal_blockers(&ident.common_git_dir, &wt, &post_status.ignored)
                .into_iter()
                .map(|b| format!("{b} (pass --discard-worktree to override)")),
        );
        if is_dirty {
            blockers.push(format!(
                "refusing --remove-worktree; uncommitted files would be lost: {} (pass --discard-worktree to delete)",
                post_status.dirty_non_ignored.join(", ")
            ));
        }
        let has_main = git_ok(
            &ident.common_git_dir,
            &["show-ref", "--verify", "--quiet", "refs/heads/main"],
        );
        let merged = head_sha == rec.meta.base_sha
            || is_merged_into(&ident.common_git_dir, "HEAD", &head_sha)
            || (has_main && is_merged_into(&ident.common_git_dir, "main", &head_sha));
        // A surfaced lane is unmerged by design, and its verified ref keeps the commit.
        if !merged && !opts.surface {
            blockers.push(format!(
                "unmerged commit {}; merge or pass --discard-worktree",
                short_sha(&head_sha)
            ));
        }
    }

    let mut plan = None;
    if opts.surface && blockers.is_empty() {
        if gate_allows_surface(&gate_status) {
            match plan_surface(&ident, &rec, Some(&head_sha), false) {
                Ok(p) => plan = Some(p),
                Err(e) => blockers.push(e),
            }
        } else {
            blockers.push(format!("--surface refuses a {gate_status} gate"));
        }
    }
    if !blockers.is_empty() {
        return Err(format!("exit lock refused close ({})", blockers.join("; ")));
    }

    let effective_tube = match declared {
        Some(t) if read_only && non_doc.is_empty() => t.name,
        _ => ratchet_tube(declared, &touched),
    };
    // Hygiene and mass describe the pre-gate tree, so a gate that moved it voids them even under --force.
    let release_valve = if is_dirty || gate_mutated || !hyg.ok || !non_doc.is_empty() {
        ReleaseValve::Hold
    } else {
        match gate_status.as_str() {
            "passed" | "skipped" if read_only => ReleaseValve::ReadOnly,
            "passed"
                if effective_tube == "surgical"
                    && hyg.mass.binary_files == 0
                    && hyg.mass.files_changed <= SURGICAL_MAX_FILES
                    && hyg.mass.lines_changed() <= SURGICAL_MAX_LINES =>
            {
                ReleaseValve::AutoPr
            }
            "passed" => ReleaseValve::HumanReview,
            _ => ReleaseValve::Hold,
        }
    };

    let tree_sha = if is_dirty {
        write_working_tree(&wt)?
    } else {
        post_tree
    };

    let trashed_to = if opts.remove_worktree && !rec.in_place {
        let dest = trash_worktree(
            &state,
            &ident.board_key,
            &opts.lane,
            &wt,
            &ident.common_git_dir,
        )?;
        Some(dest.display().to_string())
    } else {
        None
    };

    let closed_at = utc_now_iso();
    let mut receipt = CloseReceipt {
        meta: rec.meta.clone(),
        head_sha,
        tree_sha,
        dirty: is_dirty,
        mass: hyg.mass,
        hygiene_ok: hyg.ok,
        hygiene_findings: hyg.findings,
        gate_cmd: opts.gate.clone(),
        gate_status,
        gate_exit,
        release: Some(Release {
            effective_tube: effective_tube.into(),
            release_valve,
        }),
        trashed_to: trashed_to.clone(),
        closed_at: closed_at.clone(),
        surface: None,
    };
    write_json(&ldir.join("receipt.json"), &receipt)?;
    rec.status = "closed".into();
    rec.closed_at = Some(closed_at);
    rec.trashed_to = trashed_to;
    write_json(&lfile, &rec)?;
    if let Some(plan) = plan {
        let surface = apply_surface(&state, &ident, &mut rec, plan, false).map_err(|e| {
            format!(
                "lane '{}' closed, but surfacing stopped: {e}; fix it and run `gp surface {0}`",
                opts.lane
            )
        })?;
        receipt.surface = Some(surface);
    }
    Ok(receipt)
}

fn dir_size(path: &Path) -> u64 {
    let Ok(rd) = fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0;
    for entry in rd.filter_map(Result::ok) {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        total += if meta.is_dir() {
            dir_size(&entry.path())
        } else {
            meta.len()
        };
    }
    total
}

pub fn list_trash() -> Result<Vec<TrashEntry>, String> {
    let root = gp_state_dir()?.join("trash");
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for rdir in subdirs(&root)? {
        let rk = rdir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        for item in subdirs(&rdir)? {
            let name = item
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            out.push(TrashEntry {
                repo_key: rk.clone(),
                name,
                path: item.display().to_string(),
                bytes: dir_size(&item),
            });
        }
    }
    Ok(out)
}

pub fn empty_trash() -> Result<usize, String> {
    let root = gp_state_dir()?.join("trash");
    if !root.is_dir() {
        return Ok(0);
    }
    let mut removed = 0;
    for rdir in subdirs(&root)? {
        for item in subdirs(&rdir)? {
            fs::remove_dir_all(&item).map_err(|e| format!("remove {}: {e}", item.display()))?;
            removed += 1;
        }
        let _ = fs::remove_dir(&rdir);
    }
    Ok(removed)
}

fn subdirs(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut d: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("read {}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    d.sort();
    Ok(d)
}

#[must_use]
pub fn short_sha(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}
