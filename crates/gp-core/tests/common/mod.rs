//! Shared test helpers for `gp-core`: digests, Unix mode inspection, `proptest` case scaling,
//! cartridge fixtures and inline `/usr/bin/sandbox-exec -p` shell execution.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use gp_core::cartridge::{Cartridge, ExitOracle};
use proptest::test_runner::Config as ProptestConfig;
use sha2::{Digest as _, Sha256};

pub(crate) type Digest = [u8; 32];

pub(crate) fn sha256(bytes: &[u8]) -> Digest {
    Sha256::digest(bytes).into()
}

pub(crate) fn file_digest(path: &Path) -> Option<Digest> {
    match fs::read(path) {
        Ok(bytes) => Some(sha256(&bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => panic!("read {}: {err}", path.display()),
    }
}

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

/// Uses `cases` by default while honoring any explicit `PROPTEST_CASES` environment override.
/// Disables failure-persistence file writes so sealed test directories stay untouched.
pub(crate) fn proptest_cases(cases: u32) -> ProptestConfig {
    let mut base = ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::default()
    };
    if std::env::var_os("PROPTEST_CASES").is_none() {
        base.cases = cases;
    }
    base
}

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

    pub(crate) fn was_denied(&self) -> bool {
        self.code.is_some_and(|code| code != 0)
            && (self.stderr.contains("Operation not permitted")
                || self.stderr.contains("Permission denied"))
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Shell<'a> {
    pub(crate) cwd: &'a Path,
    pub(crate) home: &'a Path,
    pub(crate) tmpdir: &'a Path,
}

impl Shell<'_> {
    /// Runs `script` with `args` as `$1`, `$2`, …, under inline SBPL `profile` when given.
    pub(crate) fn run(
        &self,
        profile: Option<&str>,
        script: &str,
        args: &[impl AsRef<OsStr>],
    ) -> Outcome {
        let mut command = match profile {
            Some(profile) => {
                let mut command = Command::new("/usr/bin/sandbox-exec");
                command.arg("-p").arg(profile).arg("/bin/sh");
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
            .env("TMPPREFIX", self.tmpdir.join("zsh"))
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
