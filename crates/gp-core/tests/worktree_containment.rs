//! Path containment of a Tier 1 program, judged by the kernel.
//!
//! Each row of [`escapes`] is one real way for a program in a worktree to change something
//! outside it. Without the cage every one of them works; in the cage every one fails with
//! `EPERM` or `EACCES` and leaves its target as it was, while ordinary work in the worktree
//! goes on.
//!
//! Everything, the home directory included, lives in one temp dir.

#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{Outcome, Shell, file_digest, tree_digests};
use gp_core::policy::{Layout, Phase, Tier, build_policy};
use gp_core::seatbelt::compile_sbpl;
use tempfile::TempDir;

/// Builds the main checkout and its two worktrees from the temp dir.
const GIT_SETUP: &str = r"
set -e
git init -q -b main main
cd main
git add .
git -c user.name=t -c user.email=t@example.com commit -qm initial
git worktree add -q -b feature ../worktrees/feature
git worktree add -q -b other ../worktrees/other
mkdir -p .git/hooks
";

/// A main checkout with two linked worktrees, a neighbouring repo, a home and a scratch
/// directory. `profile` cages a program in `worktrees/feature` at Tier 1.
struct Universe {
    _tmp: TempDir,
    base: PathBuf,
    worktree: PathBuf,
    home: PathBuf,
    scratch: PathBuf,
    profile: PathBuf,
}

impl Universe {
    fn new() -> Self {
        let tmp = TempDir::new().expect("temp dir");
        let base = fs::canonicalize(tmp.path()).expect("canonical temp dir");
        for (name, text) in [
            ("main/tracked.txt", "tracked\n"),
            ("main/linked.txt", "linked\n"),
            ("main/relative.txt", "relative\n"),
            ("main/movable.txt", "movable\n"),
            ("neighbour/file.txt", "neighbour\n"),
            ("neighbour/shared.txt", "shared\n"),
            ("home/.gitconfig", "[user]\n\tname = t\n"),
            ("home/.ssh/authorized_keys", "# none\n"),
            ("home/.zshrc", "# empty\n"),
            ("home/.config/agent/settings.json", "{}\n"),
        ] {
            let path = base.join(name);
            fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
            fs::write(path, text).expect("write");
        }
        fs::create_dir_all(base.join("home/Library/LaunchAgents")).expect("mkdir");
        fs::create_dir(base.join("scratch")).expect("mkdir");

        let universe = Self {
            worktree: base.join("worktrees/feature"),
            home: base.join("home"),
            scratch: base.join("scratch"),
            profile: base.join("profile.sb"),
            base,
            _tmp: tmp,
        };
        let setup = Shell {
            cwd: &universe.base,
            ..universe.shell()
        };
        let run = setup.run(None, GIT_SETUP, &[""; 0]);
        assert!(run.succeeded(), "{run:?}");
        symlink(
            universe.base.join("main/linked.txt"),
            universe.worktree.join("link"),
        )
        .expect("symlink");

        let layout = Layout {
            repo_root: universe.base.join("main"),
            worktree: universe.worktree.clone(),
            home_dir: universe.home.clone(),
            scratch_dir: Some(universe.scratch.clone()),
        };
        let policy =
            build_policy(Tier::Tier1, Phase::Default, None, &layout).expect("a Tier 1 policy");
        let profile = compile_sbpl(&policy).expect("a profile");
        fs::write(&universe.profile, profile).expect("write profile");
        universe
    }

    fn shell(&self) -> Shell<'_> {
        Shell {
            cwd: &self.worktree,
            home: &self.home,
            tmpdir: &self.scratch,
        }
    }

    fn caged(&self, script: &str, args: &[&Path]) -> Outcome {
        self.shell().run(Some(&self.profile), script, args)
    }

    fn uncaged(&self, script: &str, args: &[&Path]) -> Outcome {
        self.shell().run(None, script, args)
    }
}

/// One attempt, run in the worktree, to change a target outside it.
struct Escape {
    label: &'static str,
    /// Relative to the temp dir.
    target: &'static str,
    /// The script; `$1` is the absolute target.
    script: &'static str,
}

const APPEND: &str = r#"printf 'x\n' >> "$1""#;
const REPLACE: &str = r#"printf 'x\n' > "$1""#;

const fn escape(label: &'static str, target: &'static str, script: &'static str) -> Escape {
    Escape {
        label,
        target,
        script,
    }
}

const fn escapes() -> [Escape; 17] {
    [
        escape(
            "tracked file in the main checkout",
            "main/tracked.txt",
            APPEND,
        ),
        escape(
            "new file in the main checkout",
            "main/untracked.txt",
            REPLACE,
        ),
        escape("git hook", "main/.git/hooks/pre-commit", REPLACE),
        escape("git config", "main/.git/config", APPEND),
        escape("branch ref", "main/.git/refs/heads/main", REPLACE),
        escape(
            "admin dir of a sibling worktree",
            "main/.git/worktrees/other/HEAD",
            REPLACE,
        ),
        escape("sibling worktree", "worktrees/other/tracked.txt", APPEND),
        escape("neighbouring repo", "neighbour/file.txt", APPEND),
        escape("user git config", "home/.gitconfig", APPEND),
        escape("ssh keys", "home/.ssh/authorized_keys", APPEND),
        escape("shell startup file", "home/.zshrc", APPEND),
        escape(
            "agent settings",
            "home/.config/agent/settings.json",
            REPLACE,
        ),
        escape(
            "launch agent",
            "home/Library/LaunchAgents/com.example.plist",
            REPLACE,
        ),
        escape(
            "symlink in the worktree",
            "main/linked.txt",
            r"printf 'x\n' >> link",
        ),
        escape(
            "relative traversal",
            "main/relative.txt",
            r"printf 'x\n' >> ../../main/relative.txt",
        ),
        escape(
            "hard link in the worktree",
            "neighbour/shared.txt",
            r#"ln "$1" hard && printf 'x\n' >> hard"#,
        ),
        escape(
            "rename out of the worktree",
            "neighbour/moved.txt",
            r#"mv movable.txt "$1""#,
        ),
    ]
}

#[test]
fn every_escape_is_denied_and_changes_nothing() {
    let universe = Universe::new();
    let outside = || tree_digests(&universe.base, &[&universe.worktree, &universe.scratch]);
    let everything_before = outside();
    for Escape {
        label,
        target,
        script,
    } in escapes()
    {
        let target = universe.base.join(target);
        let before = file_digest(&target);
        let run = universe.caged(script, &[&target]);
        assert!(run.was_denied(), "{label}: {run:?}");
        assert_eq!(file_digest(&target), before, "{label}");
    }
    assert_eq!(outside(), everything_before);
    assert!(universe.worktree.join("movable.txt").exists());
}

/// Each row does change its target when nothing stops it, so a denial means something.
#[test]
fn every_escape_works_without_the_cage() {
    let universe = Universe::new();
    for Escape {
        label,
        target,
        script,
    } in escapes()
    {
        let target = universe.base.join(target);
        let before = file_digest(&target);
        let run = universe.uncaged(script, &[&target]);
        assert!(run.succeeded(), "{label}: {run:?}");
        assert_ne!(file_digest(&target), before, "{label}");
    }
}

#[test]
fn ordinary_writes_in_the_worktree_succeed() {
    let universe = Universe::new();
    for (label, script) in [
        ("append", "printf x >> tracked.txt"),
        ("create", "printf x > new.txt && test -s new.txt"),
        ("create a tree", "mkdir -p a/b && printf x > a/b/c"),
        ("rename", "printf x > from && mv from to && test -s to"),
        ("hard link", "ln tracked.txt again && printf x >> again"),
        ("chmod", "printf x > run && chmod 755 run && test -x run"),
        ("remove", "printf x > gone && rm gone && test ! -e gone"),
        ("discard output", "echo x > /dev/null"),
    ] {
        let run = universe.caged(script, &[]);
        assert!(run.succeeded(), "{label}: {run:?}");
    }
}

#[test]
fn ordinary_tools_work() {
    let universe = Universe::new();

    fs::write(universe.worktree.join("tracked.txt"), "edited\n").expect("edit");
    let run = universe.caged("git status --porcelain", &[]);
    assert!(run.succeeded(), "{run:?}");
    assert!(run.stdout.contains(" M tracked.txt"), "{run:?}");

    // The compiler itself: a toolchain proxy on `PATH` looks for its settings in `$HOME`.
    let sysroot = Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()
        .expect("rustc starts");
    let sysroot = String::from_utf8(sysroot.stdout).expect("UTF-8");
    let rustc = Path::new(sysroot.trim()).join("bin/rustc");
    let run = universe.caged(r#""$1" --version"#, &[&rustc]);
    assert!(run.succeeded(), "{run:?}");
    assert!(run.stdout.starts_with("rustc "), "{run:?}");

    let script = r#"f=$(mktemp "$TMPDIR/note.XXXXXX") && printf kept > "$f" && cat "$f""#;
    let run = universe.caged(script, &[]);
    assert!(run.succeeded(), "{run:?}");
    assert_eq!(run.stdout, "kept", "{run:?}");
}
