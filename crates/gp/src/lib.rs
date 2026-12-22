//! The `gp` command line, as a library so that it can be driven in-process.
//!
//! Slice `M1.1` delivers only the skeleton: `gp --version`, `gp --help`, and a hard
//! refusal of anything else. Later slices add subcommands to [`Cli`].

use std::ffi::OsString;
use std::process::ExitCode;

use clap::Parser;

/// Ghost Pipes: a standalone CLI spine for multi-agent engineering loops.
#[derive(Debug, Parser)]
#[command(name = "gp", version, about, long_about = None)]
pub struct Cli {}

/// Runs `gp` with `args` (the first one is the program name) and returns its exit code.
///
/// The contract, pinned by `tests/cli_hygiene.rs`:
///
/// - `--version` and `-V` print exactly `gp <crate version>` and a newline on stdout,
///   nothing on stderr, and exit 0.
/// - `--help` and `-h` print a usage text on stdout, nothing on stderr, and exit 0.
/// - An unknown subcommand or flag prints nothing on stdout, names the offending token
///   on stderr, and exits 2.
/// - No argument vector makes `gp` panic.
pub fn run<I, T>(args: I) -> ExitCode
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    drop(args.into_iter());
    todo!("M1 builder")
}
