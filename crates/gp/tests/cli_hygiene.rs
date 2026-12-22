//! The `gp` command-line contract: exit codes, output streams and refusals.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::gp;
use proptest::prelude::*;

#[test]
fn version_and_help_flags_exit_0_on_stdout() {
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
    for flag in ["--help", "-h"] {
        let run = gp(&[flag]);
        assert_eq!(run.code, Some(0), "{flag}: {run:?}");
        assert!(run.stdout.contains("Usage: gp"), "{flag}: {run:?}");
        assert!(run.stdout.contains("--version"), "{flag}: {run:?}");
        assert_eq!(run.stderr, "", "{flag}");
    }
}

#[test]
fn unknown_subcommands_and_flags_exit_2_and_name_the_offender() {
    for token in ["frobnicate", "--frobnicate"] {
        let run = gp(&[token]);
        assert_eq!(run.code, Some(2), "{run:?}");
        assert_eq!(run.stdout, "", "{run:?}");
        assert!(run.stderr.contains(token), "{run:?}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: if std::env::var_os("PROPTEST_CASES").is_some() {
            ProptestConfig::default().cases
        } else {
            48
        },
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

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
