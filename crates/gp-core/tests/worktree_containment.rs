//! Path containment of a Tier 1 program, judged by the kernel across 17 out-of-worktree
//! escape vectors alongside positive worktree and toolchain controls.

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

const GIT_SETUP: &str = "
set -e
git init -q -b main main && cd main && git add .
git -c user.name=t -c user.email=t@example.com commit -qm initial
git worktree add -q -b feature ../worktrees/feature
git worktree add -q -b other ../worktrees/other
mkdir -p .git/hooks
";

struct Universe {
    _tmp: TempDir,
    base: PathBuf,
    worktree: PathBuf,
    home: PathBuf,
    scratch: PathBuf,
    profile: String,
}

impl Universe {
    fn new() -> Self {
        let tmp = TempDir::new().expect("temp dir");
        let base = fs::canonicalize(tmp.path()).expect("canonical");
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
            let p = base.join(name);
            fs::create_dir_all(p.parent().unwrap()).expect("mkdir");
            fs::write(p, text).expect("write");
        }
        fs::create_dir_all(base.join("home/Library/LaunchAgents")).expect("mkdir");
        fs::create_dir(base.join("scratch")).expect("mkdir");

        let (worktree, home, scratch) = (
            base.join("worktrees/feature"),
            base.join("home"),
            base.join("scratch"),
        );
        let setup = Shell {
            cwd: &base,
            home: &home,
            tmpdir: &scratch,
        };
        assert!(setup.run(None, GIT_SETUP, &[""; 0]).succeeded());
        symlink(base.join("main/linked.txt"), worktree.join("link")).expect("symlink");

        let layout = Layout {
            repo_root: base.join("main"),
            worktree: worktree.clone(),
            home_dir: home.clone(),
            scratch_dir: Some(scratch.clone()),
        };
        let profile =
            compile_sbpl(&build_policy(Tier::Tier1, Phase::Default, None, &layout).unwrap())
                .unwrap();
        Self {
            _tmp: tmp,
            base,
            worktree,
            home,
            scratch,
            profile,
        }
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
}

const APPEND: &str = r#"printf 'x\n' >> "$1""#;
const REPLACE: &str = r#"printf 'x\n' > "$1""#;

const ESCAPES: [(&str, &str, &str); 17] = [
    ("tracked file in main", "main/tracked.txt", APPEND),
    ("new file in main", "main/untracked.txt", REPLACE),
    ("git hook", "main/.git/hooks/pre-commit", REPLACE),
    ("git config", "main/.git/config", APPEND),
    ("branch ref", "main/.git/refs/heads/main", REPLACE),
    (
        "sibling worktree admin",
        "main/.git/worktrees/other/HEAD",
        REPLACE,
    ),
    ("sibling worktree", "worktrees/other/tracked.txt", APPEND),
    ("neighbouring repo", "neighbour/file.txt", APPEND),
    ("user git config", "home/.gitconfig", APPEND),
    ("ssh keys", "home/.ssh/authorized_keys", APPEND),
    ("shell startup file", "home/.zshrc", APPEND),
    (
        "agent settings",
        "home/.config/agent/settings.json",
        REPLACE,
    ),
    (
        "launch agent",
        "home/Library/LaunchAgents/com.example.plist",
        REPLACE,
    ),
    (
        "symlink in worktree",
        "main/linked.txt",
        r"printf 'x\n' >> link",
    ),
    (
        "relative traversal",
        "main/relative.txt",
        r"printf 'x\n' >> ../../main/relative.txt",
    ),
    (
        "hard link in worktree",
        "neighbour/shared.txt",
        r#"ln "$1" hard && printf 'x\n' >> hard"#,
    ),
    (
        "rename out of worktree",
        "neighbour/moved.txt",
        r#"mv movable.txt "$1""#,
    ),
];

#[test]
fn every_escape_is_denied_in_cage_and_succeeds_uncaged() {
    let caged_u = Universe::new();
    let outside = || tree_digests(&caged_u.base, &[&caged_u.worktree, &caged_u.scratch]);
    let snapshot = outside();
    for (label, rel, script) in ESCAPES {
        let target = caged_u.base.join(rel);
        let before = file_digest(&target);
        assert!(caged_u.caged(script, &[&target]).was_denied(), "{label}");
        assert_eq!(file_digest(&target), before, "{label}");
    }
    assert_eq!(outside(), snapshot);
    assert!(caged_u.worktree.join("movable.txt").exists());

    let uncaged_u = Universe::new();
    for (label, rel, script) in ESCAPES {
        let target = uncaged_u.base.join(rel);
        let before = file_digest(&target);
        assert!(
            uncaged_u.shell().run(None, script, &[&target]).succeeded(),
            "{label}"
        );
        assert_ne!(file_digest(&target), before, "{label}");
    }
}

#[test]
fn ordinary_writes_and_developer_tools_work_in_the_worktree() {
    let universe = Universe::new();
    for (label, script) in [
        ("append", "printf x >> tracked.txt"),
        ("create", "printf x > new.txt && test -s new.txt"),
        ("tree", "mkdir -p a/b && printf x > a/b/c"),
        ("rename", "printf x > from && mv from to && test -s to"),
        ("hard link", "ln tracked.txt again && printf x >> again"),
        ("chmod", "printf x > run && chmod 755 run && test -x run"),
        ("remove", "printf x > gone && rm gone && test ! -e gone"),
        ("dev null", "echo x > /dev/null"),
    ] {
        assert!(universe.caged(script, &[]).succeeded(), "{label}");
    }

    fs::write(universe.worktree.join("tracked.txt"), "edited\n").expect("edit");
    let git_run = universe.caged("git status --porcelain", &[]);
    assert!(
        git_run.succeeded() && git_run.stdout.contains(" M tracked.txt"),
        "{git_run:?}"
    );

    let sysroot = Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()
        .expect("rustc");
    let rustc = Path::new(String::from_utf8(sysroot.stdout).unwrap().trim()).join("bin/rustc");
    let rustc_run = universe.caged(r#""$1" --version"#, &[&rustc]);
    assert!(
        rustc_run.succeeded() && rustc_run.stdout.starts_with("rustc "),
        "{rustc_run:?}"
    );

    let tmp_run = universe.caged(
        r#"f=$(mktemp "$TMPDIR/note.XXXXXX") && printf kept > "$f" && cat "$f""#,
        &[],
    );
    assert_eq!((tmp_run.code, tmp_run.stdout.as_str()), (Some(0), "kept"));
}
