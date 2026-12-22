//! The `gp` command-line contract: exit codes, output streams and refusals.
//!
//! `gp --version` exits 0 and prints the crate version; `gp --help` exits 0; an unknown
//! subcommand or flag exits 2 and says which token it did not know.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use assert_cmd::Command;
use proptest::prelude::*;

/// What one run of the built `gp` binary did.
#[derive(Debug)]
struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn gp(args: &[&str]) -> Run {
    let output = Command::new(env!("CARGO_BIN_EXE_gp"))
        .args(args)
        .output()
        .expect("the gp binary starts");
    Run {
        code: output.status.code(),
        stdout: String::from_utf8(output.stdout).expect("stdout is UTF-8"),
        stderr: String::from_utf8(output.stderr).expect("stderr is UTF-8"),
    }
}

#[test]
fn version_flag_exits_0_and_prints_the_crate_version() {
    for flag in ["--version", "-V"] {
        let run = gp(&[flag]);
        assert_eq!(run.code, Some(0), "{flag}: {run:?}");
        assert_eq!(
            run.stdout,
            concat!("gp ", env!("CARGO_PKG_VERSION"), "\n"),
            "{flag}"
        );
        assert_eq!(run.stderr, "", "{flag}");
    }
}

#[test]
fn help_flag_exits_0_and_prints_usage_on_stdout() {
    for flag in ["--help", "-h"] {
        let run = gp(&[flag]);
        assert_eq!(run.code, Some(0), "{flag}: {run:?}");
        assert!(run.stdout.contains("Usage: gp"), "{flag}: {run:?}");
        assert!(run.stdout.contains("--version"), "{flag}: {run:?}");
        assert_eq!(run.stderr, "", "{flag}");
    }
}

#[test]
fn unknown_subcommand_exits_2_and_names_it() {
    let run = gp(&["frobnicate"]);
    assert_eq!(run.code, Some(2), "{run:?}");
    assert_eq!(run.stdout, "", "{run:?}");
    assert!(run.stderr.contains("frobnicate"), "{run:?}");
}

#[test]
fn unknown_flag_exits_2_and_names_it() {
    let run = gp(&["--frobnicate"]);
    assert_eq!(run.code, Some(2), "{run:?}");
    assert_eq!(run.stdout, "", "{run:?}");
    assert!(run.stderr.contains("--frobnicate"), "{run:?}");
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, ..ProptestConfig::default() })]

    /// No word and no long flag starting with `zz` will ever be given a meaning, so each
    /// one is an unknown token for good: refused with exit 2, named on stderr, no panic.
    #[test]
    fn any_unknown_token_exits_2_and_is_named(
        word in "zz[a-z0-9]{1,12}",
        as_flag in any::<bool>(),
        trailing in proptest::collection::vec("[a-z0-9]{0,8}", 0..3),
    ) {
        let token = if as_flag { format!("--{word}") } else { word };
        let mut args = vec![token.as_str()];
        args.extend(trailing.iter().map(String::as_str));
        let run = gp(&args);
        prop_assert_eq!(run.code, Some(2), "{:?}", run);
        prop_assert_eq!(&run.stdout, "", "{:?}", run);
        prop_assert!(run.stderr.contains(&token), "{:?}", run);
        prop_assert!(!run.stderr.contains("panicked"), "{:?}", run);
    }
}
