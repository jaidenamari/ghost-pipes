//! Shared CLI test helpers for `gp`: running the compiled binary, git worktree fixture
//! setup, bounded process polling, and Unix permission inspection.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::{Command, Output};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub(crate) struct Run {
    pub(crate) code: Option<i32>,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

impl Run {
    pub(crate) fn from_output(output: &Output) -> Self {
        Self {
            code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    pub(crate) fn assert_ok_stdout(&self, expected: &str) {
        assert_eq!(
            (self.code, self.stdout.as_str()),
            (Some(0), expected),
            "{self:?}"
        );
    }

    pub(crate) fn assert_denied(&self) {
        assert!(self.code.is_some_and(|code| code != 0), "{self:?}");
        assert!(
            self.stderr.contains("Operation not permitted")
                || self.stderr.contains("Permission denied"),
            "{self:?}"
        );
    }
}

pub(crate) fn gp(args: &[&str]) -> Run {
    let output = Command::new(env!("CARGO_BIN_EXE_gp"))
        .args(args)
        .output()
        .expect("gp starts");
    Run::from_output(&output)
}

pub(crate) fn cage_cmd(cwd: &Path, home: &Path, tmpdir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_gp"));
    cmd.arg("cage")
        .current_dir(cwd)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").expect("PATH is set"))
        .env("HOME", home)
        .env("TMPDIR", tmpdir)
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    cmd
}

pub(crate) fn run_cage(cwd: &Path, home: &Path, tmpdir: &Path, args: &[&str]) -> Run {
    let out = cage_cmd(cwd, home, tmpdir)
        .args(args)
        .output()
        .expect("gp starts");
    Run::from_output(&out)
}

#[cfg(target_os = "macos")]
pub(crate) fn build_noop_dylib(dir: &Path) -> std::path::PathBuf {
    use std::io::Write as _;
    use std::process::Stdio;
    let dylib = dir.join("noop.dylib");
    let mut cc = Command::new("/usr/bin/cc")
        .args(["-dynamiclib", "-x", "c", "-", "-o"])
        .arg(&dylib)
        .stdin(Stdio::piped())
        .spawn()
        .expect("cc");
    cc.stdin
        .take()
        .unwrap()
        .write_all(b"void gp_noop(void) {}\n")
        .unwrap();
    assert!(cc.wait().unwrap().success());
    dylib
}

#[cfg(unix)]
pub(crate) fn mode_of(path: &Path) -> u32 {
    fs::symlink_metadata(path)
        .expect("lstat")
        .permissions()
        .mode()
        & 0o7777
}

#[cfg(unix)]
pub(crate) fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
}

#[cfg(unix)]
pub(crate) struct KillOnDrop(pub(crate) u32);
#[cfg(unix)]
impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = Command::new("/bin/kill")
            .args(["-9", &self.0.to_string()])
            .output();
    }
}

#[cfg(unix)]
pub(crate) fn pid_alive(pid: u32) -> bool {
    Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .output()
        .unwrap()
        .status
        .success()
}

pub(crate) fn poll_until(ms: u64, mut pred: impl FnMut() -> bool) -> bool {
    let limit = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < limit {
        if pred() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    pred()
}

#[cfg(unix)]
pub(crate) fn git_worktree_pair(repo: &Path, wt: &Path) {
    for d in ["tests", "src", "fixtures"] {
        fs::create_dir_all(repo.join(d)).expect("mkdir");
    }
    fs::write(repo.join("tests/a.rs"), "oracle_a\n").expect("write");
    fs::write(repo.join("src/lib.rs"), "pub fn v1() {}\n").expect("write");
    fs::write(repo.join("fixtures/a.snap"), "snap_a\n").expect("write");
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .args(args)
            .current_dir(repo)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap()
            .success();
        assert!(ok);
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@e",
        "commit",
        "-qm",
        "init",
    ]);
    git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "feature",
        wt.to_str().unwrap(),
    ]);
}
