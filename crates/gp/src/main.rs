use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{ArgAction, CommandFactory, Parser, Subcommand};
use serde::Serialize;

use gp::board::{CloseArgs, OpenArgs, close_lane, list_board, open_lane, short_sha};
use gp::hygiene::run_hygiene;
use gp::resolve_gp_home;
use gp::workflows::{
    CATALOG, Harness, WorkflowOpts, diff_paths, exec_in_place, parse_workflow_csv, path_floors,
    prepare_imbue, resolve_workflows,
};

const SKILL_GUIDE: &str = "\
# Ghost Pipes (`gp`) — Workflow Shelf & Switchboard

Resolve composable workflows, imbue harnesses in-place, manage isolated worktrees, and check diff hygiene.

## Workflows
- `direct`              Universal baseline/WORKER.md laws only
- `proptest-praxis`     Refinement models and stateful property tests
- `mutation-challenger` Semantic probes for mutation adequacy
- `root-and-branch`     Upslope defect tracing and sibling closure
- `write-plans`         Cold-executor plans with causal links
- `ui-validate`         Isolated headless --mute-audio browser checks
- `real-boundary`       Real PTY, OS userland, service & window checks

## Monotonic Path-Floor Rules (override with --exact)
- UI (`*.html|css|scss|tsx|jsx`, `*/page|site|theme/*`) -> adds `ui-validate`
- Boundary (`*.service`, `*cloud-init*`, `deploy/*`, `*Dockerfile*`, `*compose*.y[a]ml`, `*pty*`) -> adds `real-boundary`

## Commands
- `gp workflows [--for <path>...] [--diff <rev>] [--json]`
- `gp imbue --harness <omp|agy|claude|codex> [--workflow <csv>] [--for <path>...]`
  `         [--cwd <dir>] [--model <m>] [--effort <e>] [--task <text>] [--bundle-out <path>] [--exact] [--print-argv] [--json]`
  Compiles `BUNDLE.md` (absolute reference paths) and execs in-place preserving foreground TTY.
- `gp open <lane> [--repo <dir>] [--branch <name>] [--workflow <csv>] [--for <path>...]`
  `        [--harness <h>] [--model <m>] [--effort <e>] [--goal <text>] [--in-place] [--exact] [--json]`
  Creates/reuses `~/.gp/worktrees/<repo>/<lane>`, writes `lane.json` + `BUNDLE.md`.
- `gp board [--repo <dir>] [--all] [--json]`
  Lists open (or all) lanes with `base..head` and live `src/test` line deltas.
- `gp close <lane> [--repo <dir>] [--gate <cmd>] [--remove-worktree] [--force] [--json]`
  Runs hygiene + optional gate, writes `receipt.json`; removes worktree only when clean & merged.
- `gp hygiene [--repo <dir>] [--base <rev>] [--strict-mass] [--json]`
  Checks `CLAUDE.md == @AGENTS.md`, bare TODOs, changelog comments, test sleep-polls, scratch files, and test/src mass.
";

#[derive(Debug, Parser)]
#[command(
    name = "gp",
    version,
    about = "Ghost Pipes workflow shelf, switchboard, and CLI imbuer"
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
        #[arg(long = "for", num_args = 1.., action = ArgAction::Append)]
        for_paths: Vec<String>,
        #[arg(long)]
        diff: Option<String>,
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
    Board {
        #[arg(long)]
        repo: Option<PathBuf>,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    Close(CloseArgs),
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
    let text = serde_json::to_string_pretty(v).map_err(|e| format!("json: {e}"))?;
    println!("{text}");
    Ok(())
}

fn run(cmd: Commands) -> Result<ExitCode, String> {
    let home = resolve_gp_home();
    match cmd {
        Commands::Skill => {
            print!("{SKILL_GUIDE}");
            Ok(ExitCode::SUCCESS)
        }
        Commands::Workflows {
            for_paths,
            diff,
            json,
        } => {
            let mut paths = for_paths;
            if let Some(ref rev) = diff {
                let cwd = env::current_dir().map_err(|e| format!("cwd: {e}"))?;
                paths.extend(diff_paths(&cwd, rev)?);
            }
            let floors = path_floors(&paths);
            let resolved = resolve_workflows(&[], &paths, false)?;
            if json {
                let avail: Vec<_> = CATALOG
                    .iter()
                    .map(|(n, s)| serde_json::json!({"name": n, "summary": s}))
                    .collect();
                let obj = serde_json::json!({
                    "available": avail, "paths": paths, "floors": floors, "resolved": resolved
                });
                out_json(&obj)?;
            } else {
                for (name, summary) in CATALOG {
                    println!("{name:<22} {summary}");
                }
                if !paths.is_empty() {
                    println!("\nresolved: {}", resolved.join(", "));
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
            let resolved = resolve_workflows(&explicit, &wf.for_paths, wf.exact)?;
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
        Commands::Open(args) => {
            let rec = open_lane(&home, &args)?;
            if args.json {
                out_json(&rec)?;
            } else {
                let wfs = rec.meta.workflows.join(",");
                println!(
                    "opened {}  branch={}  workflows={}  worktree={}",
                    rec.meta.lane, rec.meta.branch, wfs, rec.worktree
                );
                if let Some(ref argv) = rec.argv {
                    println!("argv: {}", argv.join(" "));
                }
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
                    "{:<16} {:<16} {:<18} {:<24} {:<7} {:<16} {:<18} STATUS",
                    "LANE", "REPO", "BRANCH", "WORKFLOWS", "HARNESS", "REV", "SRC/TEST"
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
                    let delta = format!(
                        "+{}/-{} +{}/-{}",
                        m.src_added, m.src_deleted, m.test_added, m.test_deleted
                    );
                    let h = row.meta.harness.map_or("-", Harness::as_str);
                    let wfs = row.meta.workflows.join(",");
                    println!(
                        "{:<16} {:<16} {:<18} {:<24} {:<7} {:<16} {:<18} {}",
                        row.meta.lane, rs, row.meta.branch, wfs, h, rev, delta, row.status
                    );
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Close(args) => {
            let rec = close_lane(&args)?;
            if args.json {
                out_json(&rec)?;
            } else {
                let gate = rec
                    .gate_exit
                    .map_or_else(String::new, |c| format!("  gate_exit={c}"));
                let ok = if rec.hygiene_ok { "ok" } else { "fail" };
                let rev = format!(
                    "{}..{}",
                    short_sha(&rec.meta.base_sha),
                    short_sha(&rec.head_sha)
                );
                let m = &rec.mass;
                println!(
                    "closed {}  {rev}  files={}  src=+{}/-{}  test=+{}/-{}  hygiene={ok}{gate}",
                    rec.meta.lane,
                    m.files_changed,
                    m.src_added,
                    m.src_deleted,
                    m.test_added,
                    m.test_deleted
                );
            }
            Ok(ExitCode::SUCCESS)
        }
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
                let ok = if rep.ok { "ok" } else { "fail" };
                let m = &rep.mass;
                println!(
                    "hygiene: {ok}  files={}  src=+{}/-{}  test=+{}/-{}  ratio={:.2}",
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
