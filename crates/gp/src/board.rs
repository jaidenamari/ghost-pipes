use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use clap::Args;
use serde::{Deserialize, Serialize};

use crate::hygiene::{DiffMass, compute_numstat, run_hygiene};
use crate::workflows::{
    Harness, WorkflowOpts, compile_bundle, parse_workflow_csv, prepare_imbue, resolve_workflows,
};
use crate::{
    atomic_write, git, git_ok, gp_state_dir, repo_key, repo_root, utc_now_iso, write_json,
};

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
pub struct CloseArgs {
    pub lane: String,
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
    #[arg(long)]
    pub gate: Option<String>,
    #[arg(long)]
    pub remove_worktree: bool,
    #[arg(long)]
    pub force: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaneMeta {
    pub lane: String,
    pub repo: String,
    pub branch: String,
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
    #[serde(flatten)]
    pub mass: DiffMass,
    pub hygiene_ok: bool,
    pub hygiene_findings: Vec<String>,
    pub gate_cmd: Option<String>,
    pub gate_exit: Option<i32>,
    pub closed_at: String,
}

fn validate_lane(lane: &str) -> Result<(), String> {
    let ok = !lane.is_empty()
        && lane
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    ok.then_some(())
        .ok_or_else(|| format!("invalid lane '{lane}'"))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    serde_json::from_str(&raw).map_err(|e| format!("parse {}: {e}", path.display()))
}

pub fn open_lane(gp_home: &Path, opts: &OpenArgs) -> Result<LaneRecord, String> {
    validate_lane(&opts.lane)?;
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
        let wt = state.join("worktrees").join(&repo_name).join(&opts.lane);
        let br = opts
            .branch
            .clone()
            .unwrap_or_else(|| format!("gp/{}", opts.lane));
        if !wt.join(".git").exists() {
            if let Some(p) = wt.parent() {
                fs::create_dir_all(p).map_err(|e| format!("mkdir: {e}"))?;
            }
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
    let base_sha = match prev {
        Some(p) => p.meta.base_sha,
        None => git(&wt, &["rev-parse", "HEAD"])?.trim().into(),
    };
    let explicit = parse_workflow_csv(&opts.wf.workflows);
    let workflows = resolve_workflows(&explicit, &opts.wf.for_paths, opts.wf.exact)?;
    let bpath = ldir.join("BUNDLE.md");
    let argv = if let Some(h) = opts.harness {
        Some(
            prepare_imbue(
                gp_home,
                h,
                &workflows,
                &wt,
                &opts.wf,
                opts.goal.as_deref(),
                Some(&bpath),
            )?
            .argv,
        )
    } else {
        atomic_write(&bpath, compile_bundle(gp_home, &workflows)?.as_bytes())?;
        None
    };

    let meta = LaneMeta {
        lane: opts.lane.clone(),
        repo: root.display().to_string(),
        branch,
        workflows,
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
    };
    write_json(&ldir.join("lane.json"), &rec)?;
    Ok(rec)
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

pub fn close_lane(opts: &CloseArgs) -> Result<CloseReceipt, String> {
    validate_lane(&opts.lane)?;
    let root = repo_root(&opts.repo)?;
    let ldir = gp_state_dir()?
        .join("board")
        .join(repo_key(&root).1)
        .join(&opts.lane);
    let lfile = ldir.join("lane.json");
    let mut rec: LaneRecord = read_json(&lfile)?;
    let wt = PathBuf::from(&rec.worktree);
    if !wt.is_dir() {
        return Err(format!("lane worktree missing: {}", wt.display()));
    }
    let head_sha = git(&wt, &["rev-parse", "HEAD"])?.trim().to_string();

    if opts.remove_worktree && !rec.in_place && !opts.force {
        if !git(&wt, &["status", "--porcelain"])?.trim().is_empty() {
            return Err(format!(
                "refusing to remove dirty worktree {}; pass --force",
                wt.display()
            ));
        }
        let on_main = git_ok(
            &root,
            &["show-ref", "--verify", "--quiet", "refs/heads/main"],
        ) && git_ok(&root, &["merge-base", "--is-ancestor", &head_sha, "main"]);
        let merged = head_sha == rec.meta.base_sha
            || git_ok(&root, &["merge-base", "--is-ancestor", &head_sha, "HEAD"])
            || on_main;
        if !merged {
            return Err(format!(
                "refusing to remove worktree {} with unmerged commit {}; merge or pass --force",
                wt.display(),
                short_sha(&head_sha)
            ));
        }
    }

    let hyg = run_hygiene(&wt, Some(&rec.meta.base_sha), false)?;
    let gate_exit = match opts.gate.as_deref() {
        Some(cmd) => Some(
            Command::new("sh")
                .args(["-c", cmd])
                .current_dir(&wt)
                .status()
                .map_err(|e| format!("gate: {e}"))?
                .code()
                .unwrap_or(1),
        ),
        None => None,
    };
    let closed_at = utc_now_iso();
    let receipt = CloseReceipt {
        meta: rec.meta.clone(),
        head_sha,
        mass: hyg.mass,
        hygiene_ok: hyg.ok,
        hygiene_findings: hyg.findings,
        gate_cmd: opts.gate.clone(),
        gate_exit,
        closed_at: closed_at.clone(),
    };
    write_json(&ldir.join("receipt.json"), &receipt)?;
    rec.status = "closed".into();
    rec.closed_at = Some(closed_at);
    write_json(&lfile, &rec)?;

    if opts.remove_worktree && !rec.in_place {
        let wt_s = wt.display().to_string();
        let rm: &[&str] = if opts.force {
            &["worktree", "remove", "--force", &wt_s]
        } else {
            &["worktree", "remove", &wt_s]
        };
        git(&root, rm)?;
    }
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
