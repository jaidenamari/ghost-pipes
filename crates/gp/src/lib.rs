//! The `gp` command line, as a library so that it can be driven in-process.
//!
//! [`Cli`] declares every argument `gp` accepts. Anything it does not declare is refused:
//! see [`run`] for the exit codes and output streams.

use std::ffi::OsString;
use std::io::Write as _;
use std::process::ExitCode;

use clap::Parser;

/// Ghost Pipes: a standalone CLI spine for multi-agent engineering loops.
#[derive(Debug, Parser)]
#[command(name = "gp", version, about, long_about = None)]
pub struct Cli {}

/// Runs `gp` with `args` (the first one is the program name) and returns its exit code.
///
/// The contract:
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
    match Cli::try_parse_from(args) {
        Ok(_cli) => ExitCode::SUCCESS,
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
