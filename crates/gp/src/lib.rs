//! The `gp` command line, as a library so that it can be driven in-process.
//!
//! [`Cli`] declares every argument `gp` accepts. Anything it does not declare is refused:
//! see [`run`] for the exit codes and output streams.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use gp_core::cartridge::{Cartridge, LoadError, load_from_repo};
use gp_core::policy::{Layout, Phase, Policy, Tier, build_policy};
use gp_core::seatbelt::compile_sbpl;

#[cfg(unix)]
mod caged;

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";
const SETUP_EXIT_CODE: u8 = 125;

/// Ghost Pipes: a standalone CLI spine for multi-agent engineering loops.
#[derive(Debug, Parser)]
#[command(name = "gp", version, about, long_about = None)]
pub struct Cli {
    /// What to do. Nothing, when absent.
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// The subcommands of `gp`.
#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// Run a program that can only write where its tier allows.
    Cage(CageArgs),
}

/// The arguments of `gp cage`.
#[derive(Debug, clap::Args)]
pub struct CageArgs {
    /// What the program may write: 0 nothing, 1 the worktree, 2 the worktree and the repo.
    #[arg(long, value_name = "0|1|2", value_parser = parse_tier)]
    pub tier: Tier,
    /// `build` also makes cartridge.toml and protected paths read-only.
    #[arg(long, value_name = "default|build", default_value = "default", value_parser = parse_phase)]
    pub phase: Phase,
    /// The main checkout. Defaults to the git repository owning the worktree.
    #[arg(long, value_name = "REPO_ROOT")]
    pub repo: Option<PathBuf>,
    /// The worktree the program works in. Defaults to the enclosing git worktree or `.`.
    #[arg(long, value_name = "WORKTREE_DIR")]
    pub worktree: Option<PathBuf>,
    /// Additional worktree-relative path or glob to seal in `build` phase (repeatable).
    #[arg(long, value_name = "PATH_OR_GLOB")]
    pub protect: Vec<String>,
    /// Print the sandbox profile and exit, without running the program.
    #[arg(long)]
    pub print_policy: bool,
    /// The program and its arguments, passed on as they are.
    #[arg(last = true, required = true, value_name = "PROGRAM")]
    pub program: Vec<OsString>,
}

fn parse_tier(word: &str) -> Result<Tier, String> {
    match word {
        "0" => Ok(Tier::Tier0),
        "1" => Ok(Tier::Tier1),
        "2" => Ok(Tier::Tier2),
        _ => Err("expected 0, 1 or 2".to_owned()),
    }
}

fn parse_phase(word: &str) -> Result<Phase, String> {
    match word {
        "default" => Ok(Phase::Default),
        "build" => Ok(Phase::Build),
        _ => Err("expected default or build".to_owned()),
    }
}

/// Runs `gp` with `args` (the first one is the program name) and returns its exit code.
///
/// The contract:
///
/// - `--version` and `-V` print exactly `gp <crate version>` and a newline on stdout,
///   nothing on stderr, and exit 0.
/// - `--help` and `-h` print a usage text on stdout, nothing on stderr, and exit 0.
/// - An unknown subcommand or flag prints nothing on stdout, names the offending token
///   on stderr, and exits 2.
/// - `cage` runs a program as [`cage`] describes.
/// - No argument vector makes `gp` panic.
pub fn run<I, T>(args: I) -> ExitCode
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    match Cli::try_parse_from(args) {
        Ok(Cli { command: None }) => ExitCode::SUCCESS,
        Ok(Cli {
            command: Some(Command::Cage(args)),
        }) => cage(&args),
        Err(err) => {
            if err.use_stderr() {
                let _ = write!(std::io::stderr(), "{}", err.render());
            } else {
                let _ = write!(std::io::stdout(), "{}", err.render());
            }
            ExitCode::from(u8::try_from(err.exit_code()).unwrap_or(2))
        }
    }
}

/// Runs `args.program` inside the resolved worktree, under the policy of its tier and phase.
///
/// - When `--worktree` is omitted, it defaults to the enclosing git worktree toplevel or `.`.
/// - When `--repo` is omitted, it is derived from `<worktree>/.git` (falling back to the worktree).
/// - The cartridge is the worktree's `cartridge.toml`, else the repo's, else none. Any
///   `--protect` entries are unioned with `[oracle].protected`. The home directory is `$HOME`.
/// - `--print-policy` prints the compiled profile, without a scratch directory, and exits 0.
///   Nothing is sealed, created or run.
/// - On Tier 1 and 2 the program's `TMPDIR` is a fresh scratch directory and `TMPPREFIX` points
///   inside it. Inherited IPC and dynamic loader variables are scrubbed.
/// - In the build phase the protected paths are sealed while the program runs.
/// - `SIGHUP`, `SIGINT`, `SIGQUIT` and `SIGTERM` do not end `gp`: they are passed on to the
///   child's process group, and `gp` waits for it to exit so cleanup always runs.
/// - However the program ends, sealed modes are restored and the scratch directory is removed.
/// - The exit code is the program's own, or 128 + *n* when signal *n* ended it. When the cage
///   cannot be set up, or the platform has no `/usr/bin/sandbox-exec`, the program is not run,
///   the reason goes to stderr, and the exit code is 125.
#[must_use]
pub fn cage(args: &CageArgs) -> ExitCode {
    match cage_inner(args) {
        Ok(code) => code,
        Err(message) => {
            let _ = writeln!(io::stderr(), "gp cage: {message}");
            ExitCode::from(SETUP_EXIT_CODE)
        }
    }
}

fn cage_inner(args: &CageArgs) -> Result<ExitCode, String> {
    if args.program.is_empty() {
        return Err("missing program to run".to_owned());
    }
    let home_dir = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or("HOME is not set")?;
    let worktree = match &args.worktree {
        Some(path) => path.clone(),
        None => discover_worktree()?,
    };
    let layout = Layout {
        repo_root: args
            .repo
            .clone()
            .unwrap_or_else(|| discover_repo(&worktree)),
        worktree,
        home_dir,
        scratch_dir: None,
    };
    let cartridge = load_cartridge(&layout, &args.protect)?;

    if args.print_policy {
        let (_, profile) = profile_of(args, &layout, cartridge.as_ref())?;
        write!(io::stdout(), "{profile}")
            .map_err(|err| format!("failed to write profile: {err}"))?;
        return Ok(ExitCode::SUCCESS);
    }
    #[cfg(unix)]
    if Path::new(SANDBOX_EXEC).is_file() {
        return caged::run(args, layout, cartridge.as_ref());
    }
    Err(format!("{SANDBOX_EXEC} is not available on this platform"))
}

fn discover_worktree() -> Result<PathBuf, String> {
    let cwd = std::env::current_dir()
        .map_err(|err| format!("cannot determine current directory: {err}"))?;
    for dir in cwd.ancestors() {
        if dir.join(".git").exists() {
            return Ok(dir.to_path_buf());
        }
    }
    Ok(cwd)
}

fn discover_repo(worktree: &Path) -> PathBuf {
    linked_checkout(worktree).unwrap_or_else(|| worktree.to_path_buf())
}

/// Git resolves `gitdir` relative to the worktree and `commondir` relative to `gitdir`.
fn linked_checkout(worktree: &Path) -> Option<PathBuf> {
    let marker = worktree.join(".git");
    if !fs::symlink_metadata(&marker).ok()?.is_file() {
        return None;
    }
    let text = fs::read_to_string(marker).ok()?;
    let gitdir = worktree.join(
        text.strip_prefix("gitdir: ")?
            .trim_end_matches(['\r', '\n']),
    );
    let common = match fs::read_to_string(gitdir.join("commondir")) {
        Ok(path) => gitdir.join(path.trim_end_matches(['\r', '\n'])),
        Err(_) => gitdir,
    };
    let common = fs::canonicalize(common).ok()?;
    let dot_git = common.ancestors().find(|p| p.ends_with(".git"))?;
    dot_git.parent().map(Path::to_path_buf)
}

/// Prefer the worktree's cartridge; CLI protections are additive.
fn load_cartridge(layout: &Layout, extra: &[String]) -> Result<Option<Cartridge>, String> {
    let mut loaded = None;
    for dir in [&layout.worktree, &layout.repo_root] {
        match load_from_repo(dir) {
            Ok(cartridge) => {
                loaded = Some(cartridge);
                break;
            }
            Err(LoadError::Read {
                kind: io::ErrorKind::NotFound,
            }) => {}
            Err(err) => return Err(err.to_string()),
        }
    }
    if !extra.is_empty() {
        let cartridge = loaded.get_or_insert_with(|| Cartridge {
            worktree_links: Vec::new(),
            dev_surface: None,
            tubes: BTreeMap::new(),
            inspectors: Vec::new(),
            protected_paths: Vec::new(),
            exit_oracle: Vec::new(),
            artifacts: None,
        });
        cartridge.protected_paths.extend_from_slice(extra);
    }
    Ok(loaded)
}

/// The policy `args` ask for, and the profile it compiles to.
fn profile_of(
    args: &CageArgs,
    layout: &Layout,
    cartridge: Option<&Cartridge>,
) -> Result<(Policy, String), String> {
    let policy =
        build_policy(args.tier, args.phase, cartridge, layout).map_err(|err| err.to_string())?;
    let profile = compile_sbpl(&policy).map_err(|err| err.to_string())?;
    Ok((policy, profile))
}
