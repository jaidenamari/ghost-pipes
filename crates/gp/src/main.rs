use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{ArgAction, CommandFactory, Parser, Subcommand, ValueEnum};
use serde::Serialize;

use gp::board::{
    CloseArgs, OpenArgs, StageArgs, SurfaceArgs, SurfaceReceipt, close_lane, empty_trash,
    list_board, list_trash, open_lane, short_sha, stage_lane, surface_lane,
};
use gp::hygiene::run_hygiene;
use gp::workflows::{
    CATALOG, Harness, Role, TUBES, WorkflowOpts, diff_paths, exec_in_place, parse_workflow_csv,
    path_floors, prepare_imbue, recommended_tube, resolve_tube_workflows,
};
use gp::{resolve_gp_home, run_doctor};

const SKILL_GUIDE: &str = "\
# Ghost Pipes (`gp`) — Workflow Shelf, Control Tubes & Exit Lock

## Six Named Control Tubes (`--tube <name>`)
- `design`     (00 Tier-0 Read-Only)   write-plans | intake -> design -> human-gate -> spec
- `discovery`  (01 Tier-0 Read-Only)   write-plans | intake -> scout -> verify -> report
- `surgical`   (02 Tier-1 Fast Loop)   direct (+floors) | intake -> oracle -> build -> verify
- `ui`         (03 Visual Fidelity)    ui-validate (+floors) | intake -> mock -> human-gate -> oracle -> build -> verify
- `core`       (04 Property/Falsifier) write-plans,proptest-praxis,mutation-challenger,root-and-branch (+floors)
                                       roles (--role): author/spec | oracle | builder | critic
- `migration`  (05 Schema Round-Trip)  real-boundary,root-and-branch (+floors) | intake -> generate -> apply -> roundtrip -> sync
                                       closes only after a live `up -> down -> up` leaves columns, constraints, indexes, and data invariants identical
- `direct` is `baseline/WORKER.md` alone.

## Monotonic Path-Floor Rules (override with --exact; tube precedence: core > migration > ui > surgical)
- Migration (`migrations/`, `*.sql`, `prisma/schema.*`, `*migration*`) -> `real-boundary`
- UI (`*.html|css|scss|tsx|jsx`, `page|site|theme`) -> `ui-validate`
- Boundary (`*.service`, `*cloud-init*`, `deploy`, `*Dockerfile*`, `*compose*.y[a]ml`, `pty` token incl. CamelCase) -> `real-boundary`
- CI (`.github/workflows|actions`, `.gitlab-ci*`, `Jenkinsfile`, `.circleci`, `.buildkite`, `azure-pipelines*`, ...) -> `real-boundary`, tube `core`

## Opt-In Audits (never part of a tube or path floor)
- `--workflow security-audit` | `--workflow perf-audit` (add `--tube discovery` for a read-only audit lane)

## Commands
- `gp workflows [--tube <t>] [--role <r>] [--for <path>...] [--diff <rev>] [--exact] [--json]`
- `gp imbue --harness <omp|agy|claude|codex> [--tube <t>] [--role <author|oracle|builder|critic>]`
  `         [--workflow <csv>] [--for <path>...] [--cwd <dir>] [--model <m>] [--effort <e>]`
  `         [--task <text>] [--bundle-out <path>] [--exact] [--print-argv] [--json]`
- `gp open <lane> [--repo <dir>] [--branch <name>] [--base <ref>] [--tube <t>] [--role <r>] [--workflow <csv>]`
  `        [--for <path>...] [--harness <h>] [--goal <text>] [--in-place] [--force] [--exact] [--json]`
  `--base` (default `HEAD`) starts a new branch at `<ref>` and measures hygiene, diff mass, and the release valve from it, so a stacked lane excludes its parent's commits.
  The base must stay an ancestor of the lane: `open`, `close`, and `surface` refuse a branch rebased or reset off it.
- `gp stage <lane> <stage> [--repo <dir>] [--role <r>] [--note <text>] [--json]`
- `gp board [--repo <dir>] [--all] [--json]`
- `gp close <lane> [--repo <dir>] [--gate <cmd>] [--in-place] [--remove-worktree] [--discard-worktree] [--surface] [--force] [--json]`
  Exit Lock stamps `tree_sha` + `gate_status` (`passed|failed|skipped|unavailable`) after verifying post-gate tree cleanliness.
  Refuses uncommitted/skip-worktree/gate-mutated edits, unhealthy diffs, failed gates, read-only code edits, or re-closing (`--force` overrides).
  `--remove-worktree` moves worktree into `~/.gp/trash/` (never rm -rf); refuses dirty, non-cache ignored files (listing exact paths), or unmerged worktrees (`--discard-worktree` overrides), and locked worktrees always.
  Stamps `effective_tube` (declared tube raised to what the diff touches, never lowered) + `release_valve`; `gp board --all` shows both while `HEAD` matches the receipt:
  `auto-pr` (gate passed, surgical, <= 8 files, <= 250 lines, no binary files) | `human-review` (gate passed, anything larger or riskier) | `read-only` (clean design/discovery) | `hold` (dirty, unhealthy, or no passing gate).
  Workers never push or open PRs; the orchestrator does, for the exact `base_sha..head_sha` judged, and `auto-pr` still needs an independent critic pass first.
- `gp surface <lane> [--repo <dir>] [--remove-worktree] [--force] [--json]` (or `gp close --surface` to verify, close, and surface at once)
  Checks the lane branch out in the primary working tree, reset to `base_sha`, so every change shows as one uncommitted review list; nothing is staged and new files are intent-to-add.
  The verified commit stays at `refs/gp/verified/<lane>` and under `surfaced` in `lane.json`. The lane worktree is left detached, or trashed with `--remove-worktree`.
  A failed checkout puts both worktrees back. Refuses open lanes, failed gates, dirty or unhygienic receipts, and commits made after close unless `--force`.
  Refuses always: a dirty primary or lane tree, a diverged branch, an ignored file in the way, a submodule change, a locked or missing worktree holding the branch, or a lane already surfaced.
- `gp trash [list|empty] [--json]`
- `gp hygiene [--repo <dir>] [--base <rev>] [--strict-mass] [--json]`
  Checks valid `--base`, `CLAUDE.md == @AGENTS.md` (when not gitignored), bare TODO/FIXME (immune to user diff config & pure renames), scratch files, and `test:src` diff mass.
- `gp doctor [--json]`
  Checks `git` version, resolved assets + every shelf skill, state/worktree/trash writability, and detected harnesses on `PATH`.
";

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TrashAction {
    List,
    Empty,
}

#[derive(Debug, Parser)]
#[command(
    name = "gp",
    version,
    about = "Ghost Pipes workflow shelf, control tubes, switchboard & imbuer"
)]
struct Cli {
    #[arg(long)]
    skill: bool,
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
enum Commands {
    Skill,
    Workflows {
        #[arg(long)]
        tube: Option<String>,
        #[arg(long, value_enum)]
        role: Option<Role>,
        #[arg(long = "for", num_args = 1.., action = ArgAction::Append)]
        for_paths: Vec<String>,
        #[arg(long)]
        diff: Option<String>,
        #[arg(long)]
        exact: bool,
        #[arg(long)]
        json: bool,
    },
    Imbue {
        #[arg(long, value_enum)]
        harness: Harness,
        #[command(flatten)]
        wf: WorkflowOpts,
        #[arg(long)]
        cwd: Option<PathBuf>,
        #[arg(long)]
        task: Option<String>,
        #[arg(long)]
        bundle_out: Option<PathBuf>,
        #[arg(long)]
        print_argv: bool,
        #[arg(long)]
        json: bool,
    },
    Open(Box<OpenArgs>),
    Stage(StageArgs),
    Board {
        #[arg(long)]
        repo: Option<PathBuf>,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    Close(CloseArgs),
    Surface(SurfaceArgs),
    Trash {
        #[arg(value_enum, default_value_t = TrashAction::List)]
        action: TrashAction,
        #[arg(long)]
        json: bool,
    },
    Hygiene {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[arg(long)]
        base: Option<String>,
        #[arg(long)]
        strict_mass: bool,
        #[arg(long)]
        json: bool,
    },
    Doctor {
        #[arg(long)]
        json: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if cli.skill {
        print!("{SKILL_GUIDE}");
        return ExitCode::SUCCESS;
    }
    let Some(cmd) = cli.command else {
        let _ = Cli::command().print_help();
        eprintln!();
        return ExitCode::from(2);
    };
    match run(cmd) {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn out_json<T: Serialize>(v: &T) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string_pretty(v).map_err(|e| format!("json: {e}"))?
    );
    Ok(())
}

fn print_surface(r: &SurfaceReceipt) {
    println!(
        "surfaced {}  branch={}  base={}  verified={}  ref={}  files={}",
        r.meta.lane,
        r.meta.branch,
        short_sha(&r.meta.base_sha),
        short_sha(&r.surfaced.verified_sha),
        r.surfaced.verified_ref,
        r.files_changed
    );
}

fn run(cmd: Commands) -> Result<ExitCode, String> {
    match cmd {
        Commands::Doctor { json } => {
            let rep = run_doctor();
            if json {
                out_json(&rep)?;
            } else {
                for c in &rep.checks {
                    println!("{:<5} {:<15} {}", c.status, c.name, c.detail);
                }
            }
            Ok(if rep.ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
        Commands::Skill => {
            print!("{SKILL_GUIDE}");
            Ok(ExitCode::SUCCESS)
        }
        Commands::Workflows {
            tube,
            role,
            for_paths,
            diff,
            exact,
            json,
        } => {
            let mut paths = for_paths;
            if let Some(ref rev) = diff {
                let cwd = env::current_dir().map_err(|e| format!("cwd: {e}"))?;
                paths.extend(diff_paths(&cwd, rev)?);
            }
            let (floors, rec_tube) = (path_floors(&paths), recommended_tube(&paths));
            let (active_tube, resolved) =
                resolve_tube_workflows(tube.as_deref(), role, &[], &paths, exact)?;
            if json {
                let avail: Vec<_> = CATALOG
                    .iter()
                    .map(|(n, s)| serde_json::json!({"name": n, "summary": s}))
                    .collect();
                out_json(&serde_json::json!({
                    "tubes": TUBES, "available": avail, "paths": paths, "floors": floors,
                    "recommended_tube": rec_tube, "tube": active_tube, "role": role, "resolved": resolved
                }))?;
            } else {
                for t in TUBES {
                    println!(
                        "tube {} {:<12} {:<28} [{}]",
                        t.code, t.name, t.tier, t.skills
                    );
                }
                println!();
                for (n, s) in CATALOG {
                    println!("{n:<22} {s}");
                }
                if !paths.is_empty() || tube.is_some() {
                    println!(
                        "\nrecommended_tube: {rec_tube}  resolved: {}",
                        resolved.join(", ")
                    );
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Imbue {
            harness,
            wf,
            cwd,
            task,
            bundle_out,
            print_argv,
            json,
        } => {
            let dir = match cwd {
                Some(p) => p,
                None => env::current_dir().map_err(|e| format!("cwd: {e}"))?,
            };
            let explicit = parse_workflow_csv(&wf.workflows);
            let resolved = resolve_tube_workflows(
                wf.tube.as_deref(),
                wf.role,
                &explicit,
                &wf.for_paths,
                wf.exact,
            )?;
            let home = resolve_gp_home();
            let plan = prepare_imbue(
                &home,
                harness,
                &resolved,
                &dir,
                &wf,
                task.as_deref(),
                bundle_out.as_deref(),
            )?;
            if json || print_argv {
                out_json(&plan)?;
            } else {
                exec_in_place(&plan.argv, &plan.cwd)?;
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Open(a) => {
            let home = resolve_gp_home();
            let r = open_lane(&home, &a)?;
            if a.json {
                out_json(&r)?;
            } else {
                let t = r.meta.tube.as_deref().unwrap_or("-");
                println!(
                    "opened {}  tube={t}  stage={}  branch={}  workflows={}  worktree={}",
                    r.meta.lane,
                    r.meta.stage,
                    r.meta.branch,
                    r.meta.workflows.join(","),
                    r.worktree
                );
                if let Some(ref argv) = r.argv {
                    println!("argv: {}", argv.join(" "));
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Stage(a) => {
            let st = stage_lane(&a)?;
            if a.json {
                out_json(&st)?;
            } else {
                println!(
                    "staged {} -> {}  tree={}  role={}",
                    a.lane,
                    st.stage,
                    short_sha(&st.tree_sha),
                    st.role.map_or("-", Role::as_str)
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Board { repo, all, json } => {
            let rows = list_board(repo.as_deref(), all)?;
            if json {
                out_json(&rows)?;
            } else if rows.is_empty() {
                println!("no lanes");
            } else {
                println!(
                    "{:<14} {:<12} {:<10} {:<10} {:<16} {:<7} {:<16} {:<16} {:<22} STATUS",
                    "LANE",
                    "REPO",
                    "TUBE",
                    "STAGE",
                    "BRANCH",
                    "HARNESS",
                    "REV",
                    "SRC/TEST",
                    "RELEASE"
                );
                for row in rows {
                    let rs = Path::new(&row.meta.repo)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&row.meta.repo);
                    let rev = format!(
                        "{}..{}",
                        short_sha(&row.meta.base_sha),
                        short_sha(&row.head_sha)
                    );
                    let m = &row.mass;
                    let d = format!(
                        "+{}/-{} +{}/-{}",
                        m.src_added, m.src_deleted, m.test_added, m.test_deleted
                    );
                    let t = row.meta.tube.as_deref().unwrap_or("-");
                    let h = row.meta.harness.map_or("-", Harness::as_str);
                    let release = row.release.as_ref().map_or_else(
                        || "-".to_string(),
                        |r| format!("{}:{}", r.effective_tube, r.release_valve.as_str()),
                    );
                    println!(
                        "{:<14} {:<12} {:<10} {:<10} {:<16} {:<7} {:<16} {:<16} {release:<22} {}",
                        row.meta.lane,
                        rs,
                        t,
                        row.meta.stage,
                        row.meta.branch,
                        h,
                        rev,
                        d,
                        row.status
                    );
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Close(a) => {
            let r = close_lane(&a)?;
            if a.json {
                out_json(&r)?;
            } else {
                let rev = format!(
                    "{}..{}",
                    short_sha(&r.meta.base_sha),
                    short_sha(&r.head_sha)
                );
                let m = &r.mass;
                let trashed = r
                    .trashed_to
                    .as_deref()
                    .map_or_else(String::new, |p| format!("  trashed={p}"));
                let release = r.release.as_ref().map_or_else(String::new, |x| {
                    format!(
                        "  effective_tube={}  release_valve={}",
                        x.effective_tube,
                        x.release_valve.as_str()
                    )
                });
                println!(
                    "closed {}  {rev}  tree={}  files={}  binary={}  src=+{}/-{}  test=+{}/-{}  hygiene={}  gate={}{release}{trashed}",
                    r.meta.lane,
                    short_sha(&r.tree_sha),
                    m.files_changed,
                    m.binary_files,
                    m.src_added,
                    m.src_deleted,
                    m.test_added,
                    m.test_deleted,
                    if r.hygiene_ok { "ok" } else { "fail" },
                    r.gate_status
                );
                if let Some(s) = &r.surface {
                    print_surface(s);
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Surface(a) => {
            let r = surface_lane(&a)?;
            if a.json {
                out_json(&r)?;
            } else {
                print_surface(&r);
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Trash { action, json } => match action {
            TrashAction::List => {
                let items = list_trash()?;
                if json {
                    out_json(&items)?;
                } else if items.is_empty() {
                    println!("trash empty");
                } else {
                    for it in items {
                        println!(
                            "{:<24} {:<24} {:>10}B  {}",
                            it.repo_key, it.name, it.bytes, it.path
                        );
                    }
                }
                Ok(ExitCode::SUCCESS)
            }
            TrashAction::Empty => {
                let removed = empty_trash()?;
                if json {
                    out_json(&serde_json::json!({ "removed": removed }))?;
                } else {
                    println!("emptied trash ({removed} worktrees removed)");
                }
                Ok(ExitCode::SUCCESS)
            }
        },
        Commands::Hygiene {
            repo,
            base,
            strict_mass,
            json,
        } => {
            let rep = run_hygiene(&repo, base.as_deref(), strict_mass)?;
            if json {
                out_json(&rep)?;
            } else {
                let m = &rep.mass;
                println!(
                    "hygiene: {}  files={}  src=+{}/-{}  test=+{}/-{}  ratio={:.2}",
                    if rep.ok { "ok" } else { "fail" },
                    m.files_changed,
                    m.src_added,
                    m.src_deleted,
                    m.test_added,
                    m.test_deleted,
                    rep.test_to_src_ratio
                );
                for f in &rep.findings {
                    println!("  - {f}");
                }
                if let Some(ref w) = rep.mass_warning {
                    println!("  ! {w}");
                }
            }
            Ok(if rep.ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
    }
}
