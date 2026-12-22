//! `gp`: the Ghost Pipes command line. Everything lives in the library half of this crate.

use std::process::ExitCode;

fn main() -> ExitCode {
    gp::run(std::env::args_os())
}
