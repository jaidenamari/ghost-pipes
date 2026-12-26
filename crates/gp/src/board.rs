use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use clap::Args;
use serde::{Deserialize, Serialize};

use crate::hygiene::{DiffMass, compute_numstat, run_hygiene};
use crate::workflows::{
    Harness, Role, WorkflowOpts, compile_bundle, find_tube, parse_workflow_csv, prepare_imbue,
    resolve_tube_workflows,
};
use crate::{
    atomic_write, diff_changed_paths, git, git_ok, git_status_z, gp_state_dir, has_ext, repo_key,
    repo_root, utc_now_iso, write_json, write_working_tree,
};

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
    #[command(flatten)]
    pub wf: WorkflowOpts,
    #[arg(long, value_enum)]
    pub harness: Option<Harness>,
    #[arg(long)]
    pub goal: Option<String>,
    #[arg(long)]
    pub in_place: bool,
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
    pub remove_worktree: bool,
    #[arg(long)]
    pub discard_worktree: bool,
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardRow {
    #[serde(flatten)]
    pub meta: LaneMeta,
    pub head_sha: String,
    #[serde(flatten)]
    pub mass: DiffMass,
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
    pub hygiene_ok: bool,
    pub hygiene_findings: Vec<String>,
    pub gate_cmd: Option<String>,
    pub gate_status: String,
    pub gate_exit: Option<i32>,
    pub closed_at: String,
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

#[must_use]
pub fn is_regenerable_build_path(path: &str) -> bool {
    path.replace('\\', "/")
        .trim_end_matches('/')
        .split('/')
        .any(|seg| {
            matches!(
                seg,
                "target"
                    | "node_modules"
                    | "dist"
                    | "build"
                    | ".next"
                    | ".nuxt"
                    | ".svelte-kit"
                    | ".turbo"
                    | ".parcel-cache"
                    | "__pycache__"
                    | ".pytest_cache"
                    | ".mypy_cache"
                    | ".ruff_cache"
                    | ".cache"
                    | ".gradle"
                    | ".DS_Store"
            )
        })
}

fn allocate_worktree_dir(
    state: &Path,
    root: &Path,
    repo_name: &str,
    rkey: &str,
    lane: &str,
) -> Result<PathBuf, String> {
    let root_s = root.display().to_string();
    let short_parent = state.join("worktrees").join(repo_name);
    let marker = short_parent.join(".gp-repo");
    let short_lane = short_parent.join(lane);

    let owned_by_other = if marker.is_file() {
        fs::read_to_string(&marker).map_or(true, |s| s.trim() != root_s)
    } else if short_lane.join(".git").exists() {
        repo_root(&short_lane).ok().as_deref() != Some(root)
    } else if short_parent.is_dir() {
        subdirs(&short_parent)
            .ok()
            .into_iter()
            .flatten()
            .any(|d| d.join(".git").exists() && repo_root(&d).ok().as_deref() != Some(root))
    } else {
        false
    };

    let parent = if owned_by_other {
        state.join("worktrees").join(rkey)
    } else {
        short_parent
    };
    fs::create_dir_all(&parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    atomic_write(&parent.join(".gp-repo"), format!("{root_s}\n").as_bytes())?;
    Ok(parent.join(lane))
}

pub fn open_lane(gp_home: &Path, opts: &OpenArgs) -> Result<LaneRecord, String> {
    validate_ident(&opts.lane, "lane")?;
    let root = repo_root(&opts.repo)?;
    let (repo_name, rkey) = repo_key(&root);
    let state = gp_state_dir()?;
    let ldir = state.join("board").join(&rkey).join(&opts.lane);

    let (wt, branch) = if opts.in_place {
        let cur = git(&root, &["rev-parse", "--abbrev-ref", "HEAD"])?
            .trim()
            .into();
        (root.clone(), opts.branch.clone().unwrap_or(cur))
    } else {
        let wt = allocate_worktree_dir(&state, &root, &repo_name, &rkey, &opts.lane)?;
        let br = opts
            .branch
            .clone()
            .unwrap_or_else(|| format!("gp/{}", opts.lane));
        if wt.join(".git").exists() {
            if repo_root(&wt)? != root {
                return Err(format!("worktree {} belongs to another repo", wt.display()));
            }
        } else {
            let wt_s = wt.display().to_string();
            let exists = git_ok(
                &root,
                &[
                    "show-ref",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{br}"),
                ],
            );
            let cmd: &[&str] = if exists {
                &["worktree", "add", &wt_s, &br]
            } else {
                &["worktree", "add", "-b", &br, &wt_s, "HEAD"]
            };
            git(&root, cmd)?;
        }
        (wt, br)
    };

    let prev = read_json::<LaneRecord>(&ldir.join("lane.json"))
        .ok()
        .filter(|p| p.status == "open");
    let (base_sha, cur_stage, transitions) = match prev {
        Some(p) => (p.meta.base_sha, p.meta.stage, p.transitions),
        None => (
            git(&wt, &["rev-parse", "HEAD"])?.trim().into(),
            default_stage(),
            Vec::new(),
        ),
    };
    let explicit = parse_workflow_csv(&opts.wf.workflows);
    let resolved = resolve_tube_workflows(
        opts.wf.tube.as_deref(),
        opts.wf.role,
        &explicit,
        &opts.wf.for_paths,
        opts.wf.exact,
    )?;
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
        repo: root.display().to_string(),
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
    };
    write_json(&ldir.join("lane.json"), &rec)?;
    Ok(rec)
}

pub fn stage_lane(opts: &StageArgs) -> Result<StageStamp, String> {
    validate_ident(&opts.lane, "lane")?;
    validate_ident(&opts.stage, "stage")?;
    let root = repo_root(&opts.repo)?;
    let lfile = gp_state_dir()?
        .join("board")
        .join(repo_key(&root).1)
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
        Some(r) => Some(repo_key(&repo_root(r)?).1),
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
            let (head_sha, mass) = if wt.is_dir() {
                let h = git(wt, &["rev-parse", "HEAD"])
                    .map_or_else(|_| rec.meta.base_sha.clone(), |s| s.trim().into());
                (h, compute_numstat(wt, Some(&rec.meta.base_sha)))
            } else if let Ok(r) = read_json::<CloseReceipt>(&ldir.join("receipt.json")) {
                (r.head_sha, r.mass)
            } else {
                (rec.meta.base_sha.clone(), DiffMass::default())
            };
            rows.push(BoardRow {
                meta: rec.meta,
                head_sha,
                mass,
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

fn is_merged_into(root: &Path, target: &str, head_sha: &str) -> bool {
    if git_ok(root, &["merge-base", "--is-ancestor", head_sha, target]) {
        return true;
    }
    let Ok(target_tree) = git(root, &["rev-parse", &format!("{target}^{{tree}}")]) else {
        return false;
    };
    git(root, &["merge-tree", "--write-tree", target, head_sha])
        .is_ok_and(|merged_tree| merged_tree.trim() == target_tree.trim())
}

pub fn close_lane(opts: &CloseArgs) -> Result<CloseReceipt, String> {
    validate_ident(&opts.lane, "lane")?;
    let root = repo_root(&opts.repo)?;
    let ldir = gp_state_dir()?
        .join("board")
        .join(repo_key(&root).1)
        .join(&opts.lane);
    let lfile = ldir.join("lane.json");
    let mut rec: LaneRecord = read_json(&lfile)?;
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

    let head_sha = git(&wt, &["rev-parse", "HEAD"])?.trim().to_string();
    let status = git_status_z(&wt)?;
    let is_dirty = !status.dirty_non_ignored.is_empty();
    let hyg = run_hygiene(&wt, Some(&rec.meta.base_sha), false)?;
    let (gate_status, gate_exit) = match opts.gate.as_deref() {
        None => ("skipped".to_string(), None),
        Some(cmd) => run_gate(cmd, &wt),
    };

    let mut blockers = Vec::new();
    if !opts.force {
        if is_dirty {
            blockers.push("uncommitted changes in worktree; commit or clean before closing".into());
        }
        if !hyg.ok {
            blockers.push(format!("hygiene failed ({})", hyg.findings.join("; ")));
        }
        if opts.gate.is_some() && gate_status != "passed" {
            blockers.push(format!("gate {gate_status}"));
        }
        if rec
            .meta
            .tube
            .as_deref()
            .and_then(find_tube)
            .is_some_and(|t| t.read_only_code)
        {
            let touched = diff_changed_paths(&wt, &rec.meta.base_sha)?;
            let bad: Vec<_> = touched.into_iter().filter(|p| !is_doc_path(p)).collect();
            if !bad.is_empty() {
                blockers.push(format!(
                    "read-only tube touched non-doc files: {}",
                    bad.join(", ")
                ));
            }
        }
    }

    if opts.remove_worktree && !rec.in_place && !opts.discard_worktree {
        if is_dirty {
            blockers.push(format!(
                "refusing --remove-worktree; uncommitted files would be lost: {} (pass --discard-worktree to delete)",
                status.dirty_non_ignored.join(", ")
            ));
        }
        let non_build_ignored: Vec<&str> = status
            .ignored
            .iter()
            .map(String::as_str)
            .filter(|p| !is_regenerable_build_path(p))
            .collect();
        if !non_build_ignored.is_empty() {
            blockers.push(format!(
                "refusing --remove-worktree; non-build ignored files would be lost: {} (pass --discard-worktree to delete)",
                non_build_ignored.join(", ")
            ));
        }
        let has_main = git_ok(
            &root,
            &["show-ref", "--verify", "--quiet", "refs/heads/main"],
        );
        let merged = head_sha == rec.meta.base_sha
            || is_merged_into(&root, "HEAD", &head_sha)
            || (has_main && is_merged_into(&root, "main", &head_sha));
        if !merged {
            blockers.push(format!(
                "unmerged commit {}; merge or pass --discard-worktree",
                short_sha(&head_sha)
            ));
        }
    }

    if !blockers.is_empty() {
        return Err(format!("exit lock refused close ({})", blockers.join("; ")));
    }

    let tree_sha = if is_dirty {
        write_working_tree(&wt)?
    } else {
        git(&wt, &["rev-parse", "HEAD^{tree}"])?.trim().to_string()
    };

    if opts.remove_worktree && !rec.in_place {
        let wt_s = wt.display().to_string();
        let rm: &[&str] = if opts.discard_worktree {
            &["worktree", "remove", "--force", &wt_s]
        } else {
            &["worktree", "remove", &wt_s]
        };
        git(&root, rm)?;
    }

    let closed_at = utc_now_iso();
    let receipt = CloseReceipt {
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
        closed_at: closed_at.clone(),
    };
    write_json(&ldir.join("receipt.json"), &receipt)?;
    rec.status = "closed".into();
    rec.closed_at = Some(closed_at);
    write_json(&lfile, &rec)?;
    Ok(receipt)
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
