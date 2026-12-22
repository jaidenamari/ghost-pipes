//! `gp cage` end to end: the printed profile, the caged run, and what is left afterwards.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use gp_core::cartridge::load_from_repo;
use gp_core::policy::{Layout, Phase, Tier, build_policy};
use gp_core::seatbelt::compile_sbpl;
use tempfile::TempDir;

const CARTRIDGE: &str = r#"schema = 1
[oracle]
protected = ["tests/**"]
[[oracle.exit]]
name = "tests"
argv = ["true"]
"#;

/// What one run of the built `gp` binary did.
#[derive(Debug)]
struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// A main checkout, a worktree with a cartridge and a protected test, a home, and the
/// directory `gp` itself puts temporary files in.
struct Lab {
    _tmp: TempDir,
    base: PathBuf,
    repo: PathBuf,
    worktree: PathBuf,
    tmpdir: PathBuf,
}

impl Lab {
    fn new() -> Self {
        let tmp = TempDir::new().expect("temp dir");
        let base = fs::canonicalize(tmp.path()).expect("canonical temp dir");
        let lab = Self {
            repo: base.join("main"),
            worktree: base.join("worktrees/feature"),
            tmpdir: base.join("tmp"),
            base,
            _tmp: tmp,
        };
        for dir in [
            &lab.repo.join(".git"),
            &lab.worktree.join("tests/unit"),
            &lab.worktree.join("src"),
            &lab.base.join("home"),
            &lab.tmpdir,
        ] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        for (name, text) in [
            ("cartridge.toml", CARTRIDGE),
            ("tests/a.rs", "a"),
            ("tests/unit/b.rs", "b"),
            ("src/lib.rs", "lib"),
        ] {
            let path = lab.worktree.join(name);
            fs::write(&path, text).expect("write");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("chmod");
        }
        lab
    }

    /// Runs `gp cage <options> --repo … --worktree … -- <program>` in the worktree.
    fn cage(&self, options: &[&str], program: &[&str]) -> Run {
        let output = Command::new(env!("CARGO_BIN_EXE_gp"))
            .arg("cage")
            .args(options)
            .arg("--repo")
            .arg(&self.repo)
            .arg("--worktree")
            .arg(&self.worktree)
            .arg("--")
            .args(program)
            .current_dir(&self.worktree)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.base.join("home"))
            .env("TMPDIR", &self.tmpdir)
            .env("LC_ALL", "C")
            .output()
            .expect("the gp binary starts");
        Run {
            code: output.status.code(),
            stdout: String::from_utf8(output.stdout).expect("stdout is UTF-8"),
            stderr: String::from_utf8(output.stderr).expect("stderr is UTF-8"),
        }
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.worktree.join(name)).expect("read")
    }

    fn mode(&self, name: &str) -> u32 {
        mode_of(&self.worktree.join(name))
    }

    /// The protected files have the modes and bytes they started with, and no temporary file
    /// is left.
    fn assert_restored(&self) {
        for (name, text) in [
            ("cartridge.toml", CARTRIDGE),
            ("tests/a.rs", "a"),
            ("tests/unit/b.rs", "b"),
        ] {
            assert_eq!(self.mode(name), 0o644, "{name}");
            assert_eq!(self.read(name), text, "{name}");
        }
        let left: Vec<_> = fs::read_dir(&self.tmpdir).expect("read dir").collect();
        assert!(left.is_empty(), "{left:?}");
    }
}

fn mode_of(path: &Path) -> u32 {
    fs::metadata(path).expect("stat").permissions().mode() & 0o7777
}

#[test]
fn print_policy_prints_the_profile_and_runs_nothing() {
    let lab = Lab::new();
    let dir_mode = lab.mode("tests");
    let cartridge = load_from_repo(&lab.worktree).expect("a cartridge");
    let layout = Layout {
        repo_root: lab.repo.clone(),
        worktree: lab.worktree.clone(),
        home_dir: lab.base.join("home"),
        scratch_dir: None,
    };
    for (tier_word, tier) in [("0", Tier::Tier0), ("1", Tier::Tier1), ("2", Tier::Tier2)] {
        for (phase_word, phase) in [("default", Phase::Default), ("build", Phase::Build)] {
            let run = lab.cage(
                &["--tier", tier_word, "--phase", phase_word, "--print-policy"],
                &["/usr/bin/touch", "ran"],
            );
            let policy = build_policy(tier, phase, Some(&cartridge), &layout).expect("a policy");
            let profile = compile_sbpl(&policy).expect("a profile");
            assert_eq!(run.code, Some(0), "{run:?}");
            assert_eq!(run.stdout.trim_end(), profile.trim_end());
            assert_eq!(run.stderr, "");
            assert!(!lab.worktree.join("ran").exists());
            assert_eq!(lab.mode("tests"), dir_mode);
            lab.assert_restored();
        }
    }
}

#[test]
fn phase_is_default_unless_given() {
    let lab = Lab::new();
    let program = ["/usr/bin/true"];
    let bare = lab.cage(&["--tier", "1", "--print-policy"], &program);
    let named = lab.cage(
        &["--tier", "1", "--phase", "default", "--print-policy"],
        &program,
    );
    assert_eq!(bare.code, Some(0), "{bare:?}");
    assert_eq!(bare.stdout, named.stdout);
    assert!(!bare.stdout.contains("tests"), "{bare:?}");
}

#[test]
fn arguments_that_do_not_parse_exit_2_and_name_the_culprit() {
    let lab = Lab::new();
    for (options, program, culprit) in [
        (&["--tier", "3"][..], &["true"][..], "3"),
        (&["--tier", "1", "--phase", "test"], &["true"], "test"),
        (&["--tier", "1", "--frobnicate"], &["true"], "--frobnicate"),
        (&[], &["true"], "--tier"),
        (&["--tier", "1"], &[], "PROGRAM"),
    ] {
        let run = lab.cage(options, program);
        assert_eq!(run.code, Some(2), "{run:?}");
        assert_eq!(run.stdout, "", "{run:?}");
        assert!(run.stderr.contains(culprit), "{run:?}");
    }
}

#[test]
fn a_cage_that_cannot_be_set_up_exits_125_and_runs_nothing() {
    let broken = Lab::new();
    fs::write(broken.worktree.join("cartridge.toml"), "schema = 2\n").expect("write");
    let missing = Lab::new();
    fs::remove_dir_all(&missing.repo).expect("remove repo");
    for lab in [broken, missing] {
        let run = lab.cage(&["--tier", "1"], &["/usr/bin/touch", "ran"]);
        assert_eq!(run.code, Some(125), "{run:?}");
        assert_eq!(run.stdout, "", "{run:?}");
        assert_ne!(run.stderr, "", "{run:?}");
        assert!(!run.stderr.contains("panicked"), "{run:?}");
        assert!(!lab.worktree.join("ran").exists());
    }
}

#[cfg(target_os = "macos")]
mod live {
    use super::*;

    fn assert_denied(run: &Run) {
        assert!(run.code.is_some_and(|code| code != 0), "{run:?}");
        assert!(
            run.stderr.contains("Operation not permitted")
                || run.stderr.contains("Permission denied"),
            "{run:?}"
        );
    }

    #[test]
    fn tier_0_reads_but_does_not_write() {
        let lab = Lab::new();
        let run = lab.cage(&["--tier", "0"], &["/bin/cat", "src/lib.rs"]);
        assert_eq!((run.code, run.stdout.as_str()), (Some(0), "lib"), "{run:?}");

        for script in ["printf x >> src/lib.rs", "printf x > new", "rm src/lib.rs"] {
            let run = lab.cage(&["--tier", "0"], &["/bin/sh", "-c", script]);
            assert_denied(&run);
        }
        assert_eq!(lab.read("src/lib.rs"), "lib");
        assert!(!lab.worktree.join("new").exists());
        lab.assert_restored();
    }

    #[test]
    fn the_program_gets_its_arguments_and_gp_its_exit_code() {
        let lab = Lab::new();
        let script = r#"printf '%s|' "$@"; echo problem >&2; exit 7"#;
        let args = ["/bin/sh", "-c", script, "sh", "--tier", "9", "a b", "--"];
        let run = lab.cage(&["--tier", "0"], &args);
        assert_eq!(run.code, Some(7), "{run:?}");
        assert_eq!(run.stdout, "--tier|9|a b|--|");
        assert_eq!(run.stderr, "problem\n");
    }

    #[test]
    fn build_phase_seals_protected_files_and_restores_them() {
        let lab = Lab::new();
        let dir_mode = lab.mode("tests");
        let build = ["--tier", "1", "--phase", "build"];

        let script = "stat -f %Lp cartridge.toml tests tests/a.rs tests/unit/b.rs src/lib.rs";
        let run = lab.cage(&build, &["/bin/sh", "-c", script]);
        assert_eq!(run.code, Some(0), "{run:?}");
        assert_eq!(run.stdout, "444\n555\n444\n444\n644\n");
        lab.assert_restored();

        for script in [
            "printf x >> tests/a.rs",
            "printf x > tests/new.rs",
            "rm -f tests/unit/b.rs",
            "chmod u+w tests/a.rs && printf x >> tests/a.rs",
            "printf x >> cartridge.toml",
        ] {
            let run = lab.cage(&build, &["/bin/sh", "-c", script]);
            assert_denied(&run);
            assert!(!lab.worktree.join("tests/new.rs").exists());
            assert_eq!(lab.mode("tests"), dir_mode);
            lab.assert_restored();
        }

        let run = lab.cage(&build, &["/bin/sh", "-c", "printf 2 >> src/lib.rs"]);
        assert_eq!(run.code, Some(0), "{run:?}");
        assert_eq!(lab.read("src/lib.rs"), "lib2");
    }

    #[test]
    fn modes_are_restored_however_the_program_ends() {
        let lab = Lab::new();
        let build = ["--tier", "1", "--phase", "build"];
        for (script, code) in [("exit 3", 3), ("kill -TERM $$", 128 + 15)] {
            let run = lab.cage(&build, &["/bin/sh", "-c", script]);
            assert_eq!(run.code, Some(code), "{script}: {run:?}");
            lab.assert_restored();
        }
        let run = lab.cage(&build, &["/no/such/program"]);
        assert!(run.code.is_some_and(|code| code != 0), "{run:?}");
        lab.assert_restored();
    }

    #[test]
    fn default_phase_leaves_protected_files_writable() {
        let lab = Lab::new();
        let script = "printf 2 >> tests/a.rs";
        let run = lab.cage(&["--tier", "1"], &["/bin/sh", "-c", script]);
        assert_eq!(run.code, Some(0), "{run:?}");
        assert_eq!(lab.read("tests/a.rs"), "a2");
    }

    #[test]
    fn the_scratch_directory_is_private_and_removed() {
        let lab = Lab::new();
        let script = r#"printf x > "$TMPDIR/file" && printf %s "$TMPDIR""#;
        for tier in ["1", "2"] {
            let run = lab.cage(&["--tier", tier], &["/bin/sh", "-c", script]);
            assert_eq!(run.code, Some(0), "{run:?}");
            assert_ne!(Path::new(&run.stdout), lab.tmpdir, "{run:?}");
            assert!(!Path::new(&run.stdout).exists(), "{run:?}");
            lab.assert_restored();
        }
    }

    #[test]
    fn the_cartridge_of_the_repo_applies_when_the_worktree_has_none() {
        let lab = Lab::new();
        fs::rename(
            lab.worktree.join("cartridge.toml"),
            lab.repo.join("cartridge.toml"),
        )
        .expect("move cartridge");
        let build = ["--tier", "1", "--phase", "build"];
        for script in ["printf x >> tests/a.rs", "printf x > cartridge.toml"] {
            assert_denied(&lab.cage(&build, &["/bin/sh", "-c", script]));
        }
        assert_eq!(lab.read("tests/a.rs"), "a");

        fs::remove_file(lab.repo.join("cartridge.toml")).expect("remove cartridge");
        let run = lab.cage(&build, &["/bin/sh", "-c", "printf 2 >> tests/a.rs"]);
        assert_eq!(run.code, Some(0), "{run:?}");
        assert_eq!(lab.read("tests/a.rs"), "a2");
    }
}
