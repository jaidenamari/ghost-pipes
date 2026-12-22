//! The `gp` command line, as a library so that it can be driven in-process.
//!
//! [`Cli`] declares every argument `gp` accepts. Anything it does not declare is refused:
//! see [`run`] for the exit codes and output streams.

use std::ffi::OsString;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use gp_core::policy::{Phase, Tier};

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
    /// `build` also makes cartridge.toml and the cartridge's protected paths read-only.
    #[arg(long, value_name = "default|build", default_value = "default", value_parser = parse_phase)]
    pub phase: Phase,
    /// The main checkout.
    #[arg(long, value_name = "REPO_ROOT")]
    pub repo: PathBuf,
    /// The worktree the program works in.
    #[arg(long, value_name = "WORKTREE_DIR")]
    pub worktree: PathBuf,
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

/// Runs `args.program` in the current directory, under the policy of its tier and phase.
///
/// - The cartridge is the worktree's `cartridge.toml`, else the repo's, else none. The home
///   directory is `$HOME`.
/// - `--print-policy` prints the compiled profile, without a scratch directory, and exits 0.
///   Nothing is sealed, created or run.
/// - On Tier 1 and 2 the program's `TMPDIR` is a fresh scratch directory.
/// - In the build phase the protected paths are sealed while the program runs.
/// - However the program ends, sealed modes are restored and the profile and the scratch
///   directory are removed.
/// - The exit code is the program's own, or 128 + *n* when signal *n* ended it. When the cage
///   cannot be set up, or the platform has no `/usr/bin/sandbox-exec`, the program is not run,
///   the reason goes to stderr, and the exit code is 125.
#[must_use]
pub fn cage(args: &CageArgs) -> ExitCode {
    let _ = args;
    unimplemented!()
}
