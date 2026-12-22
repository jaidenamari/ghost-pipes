//! Helpers shared by the write-scope tests: content digests, and shell scripts run with or
//! without a sandbox profile.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use gp_core::cartridge::{Cartridge, ExitOracle};
use sha2::{Digest as _, Sha256};

pub(crate) type Digest = [u8; 32];

pub(crate) fn sha256(bytes: &[u8]) -> Digest {
    Sha256::digest(bytes).into()
}

/// The digest of the file at `path`, or `None` when nothing is there.
pub(crate) fn file_digest(path: &Path) -> Option<Digest> {
    match fs::read(path) {
        Ok(bytes) => Some(sha256(&bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => panic!("read {}: {err}", path.display()),
    }
}

/// Everything below `root`, except what is below a path of `skip`: a file by the digest of its
/// bytes, a symlink by the digest of its target, a directory by the digest of nothing.
pub(crate) fn tree_digests(root: &Path, skip: &[&Path]) -> BTreeMap<PathBuf, Digest> {
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).expect("read dir") {
            let path = entry.expect("dir entry").path();
            if skip.contains(&path.as_path()) {
                continue;
            }
            let kind = fs::symlink_metadata(&path).expect("lstat").file_type();
            let digest = if kind.is_symlink() {
                let target = fs::read_link(&path).expect("read link");
                sha256(target.as_os_str().as_encoded_bytes())
            } else if kind.is_dir() {
                pending.push(path.clone());
                sha256(b"")
            } else {
                sha256(&fs::read(&path).expect("read file"))
            };
            found.insert(path, digest);
        }
    }
    found
}

/// A valid cartridge with these protected entries.
pub(crate) fn cartridge(protected: &[String]) -> Cartridge {
    Cartridge {
        worktree_links: Vec::new(),
        dev_surface: None,
        tubes: BTreeMap::new(),
        inspectors: Vec::new(),
        protected_paths: protected.to_vec(),
        exit_oracle: vec![ExitOracle {
            name: "tests".to_owned(),
            argv: vec!["true".to_owned()],
            artifacts: Vec::new(),
        }],
        artifacts: None,
    }
}

/// What one shell script did.
#[derive(Debug)]
pub(crate) struct Outcome {
    pub(crate) code: Option<i32>,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

impl Outcome {
    pub(crate) fn succeeded(&self) -> bool {
        self.code == Some(0)
    }

    /// Whether the script failed, and failed because of `EPERM` or `EACCES`.
    pub(crate) fn was_denied(&self) -> bool {
        self.code.is_some_and(|code| code != 0)
            && (self.stderr.contains("Operation not permitted")
                || self.stderr.contains("Permission denied"))
    }
}

/// A place to run `/bin/sh` scripts in: a working directory and the directories a program
/// learns from its environment. Nothing else of the caller's environment is passed on but
/// `PATH`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Shell<'a> {
    pub(crate) cwd: &'a Path,
    pub(crate) home: &'a Path,
    pub(crate) tmpdir: &'a Path,
}

impl Shell<'_> {
    /// Runs `script` with `args` as `$1`, `$2`, …, under the sandbox profile file `profile`
    /// if there is one.
    pub(crate) fn run(
        &self,
        profile: Option<&Path>,
        script: &str,
        args: &[impl AsRef<OsStr>],
    ) -> Outcome {
        let mut command = match profile {
            Some(profile) => {
                let mut command = Command::new("/usr/bin/sandbox-exec");
                command.arg("-f").arg(profile).arg("/bin/sh");
                command
            }
            None => Command::new("/bin/sh"),
        };
        let output = command
            .args(["-c", script, "sh"])
            .args(args)
            .current_dir(self.cwd)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").expect("PATH is set"))
            .env("HOME", self.home)
            .env("TMPDIR", self.tmpdir)
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("the shell starts");
        Outcome {
            code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}
