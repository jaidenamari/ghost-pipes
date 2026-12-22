//! One caged run: the scratch directory, the seal, the sandboxed program and its signals.
//!
//! Everything set up here is undone when [`run`] returns, whichever way it returns. A signal
//! that would end `gp` is forwarded to the child's process group instead, so that `gp`
//! outlives it and still cleans up.

use std::fs;
use std::io::{self, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::{Path, PathBuf};
use std::process::{self, ExitCode, ExitStatus};
use std::thread;
use std::time::Duration;

use gp_core::cartridge::Cartridge;
use gp_core::policy::{Layout, Phase, Tier};
use gp_core::seal::{SealManifest, seal_paths, unseal_paths};
use rustix::process::{Pid, Signal, kill_process_group};
use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};
use signal_hook::iterator::Signals;

use crate::{CageArgs, SANDBOX_EXEC, profile_of};

/// How long to sleep between two looks at the program and at the signals received.
const POLL_INTERVAL: Duration = Duration::from_millis(10);

const SCRUBBED_ENV: [&str; 4] = ["SSH_AUTH_SOCK", "TMUX", "GIT_DIR", "GIT_WORK_TREE"];

/// Runs `args.program` under `/usr/bin/sandbox-exec -p` and returns its exit code.
pub(super) fn run(
    args: &CageArgs,
    mut layout: Layout,
    cartridge: Option<&Cartridge>,
) -> Result<ExitCode, String> {
    let _scratch = if args.tier == Tier::Tier0 {
        None
    } else {
        let scratch = ScratchDir::create(&layout)?;
        layout.scratch_dir = Some(scratch.0.clone());
        Some(scratch)
    };
    let (policy, profile) = profile_of(args, &layout, cartridge)?;

    let mut command = process::Command::new(SANDBOX_EXEC);
    command
        .arg("-p")
        .arg(&profile)
        .arg("--")
        .args(&args.program)
        .current_dir(&layout.worktree)
        .process_group(0);

    for name in SCRUBBED_ENV {
        command.env_remove(name);
    }
    for (key, _) in std::env::vars_os() {
        let name = key.as_encoded_bytes();
        if name.starts_with(b"DYLD_") || name.starts_with(b"LD_") {
            command.env_remove(key);
        }
    }
    if let Some(scratch_dir) = &policy.scratch_write {
        command.env("TMPDIR", scratch_dir);
        command.env("TMPPREFIX", scratch_dir.join("zsh"));
    }

    // Signals are caught before anything is sealed: from here on none of them ends `gp`.
    let mut signals = Signals::new([SIGHUP, SIGINT, SIGQUIT, SIGTERM])
        .map_err(|err| format!("cannot catch signals: {err}"))?;
    let _seal = match args.phase {
        Phase::Build => {
            let protected = cartridge.map_or(&[][..], |cartridge| &cartridge.protected_paths);
            let manifest =
                seal_paths(&layout.worktree, protected).map_err(|err| err.to_string())?;
            Some(Seal(manifest))
        }
        Phase::Default => None,
    };

    let mut child = command
        .spawn()
        .map_err(|err| format!("failed to run {SANDBOX_EXEC}: {err}"))?;
    let pgid = Pid::from_child(&child);
    loop {
        for signal in signals.pending().filter_map(Signal::from_named_raw) {
            // The process group may be gone already; the wait below finds that out.
            let _ = kill_process_group(pgid, signal);
        }
        match child.try_wait() {
            Ok(Some(status)) => return Ok(exit_code(status)),
            Ok(None) => thread::sleep(POLL_INTERVAL),
            Err(err) => return Err(format!("cannot wait for the program: {err}")),
        }
    }
}

/// The program's own exit code, or 128 + *n* when signal *n* ended it.
fn exit_code(status: ExitStatus) -> ExitCode {
    status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal))
        .and_then(|code| u8::try_from(code & 0xff).ok())
        .map_or(ExitCode::FAILURE, ExitCode::from)
}

/// Lifts the seal when dropped.
struct Seal(SealManifest);

impl Drop for Seal {
    fn drop(&mut self) {
        if let Err(err) = unseal_paths(&self.0) {
            let _ = writeln!(
                io::stderr(),
                "gp cage: failed to restore sealed modes: {err}"
            );
        }
    }
}

/// A temporary scratch directory removed on drop, restoring directory permissions if needed.
struct ScratchDir(PathBuf);

impl ScratchDir {
    fn create(layout: &Layout) -> Result<Self, String> {
        let parent = scratch_parent(layout);
        let dir = tempfile::Builder::new()
            .prefix("gp-scratch-")
            .tempdir_in(&parent)
            .map_err(|err| {
                format!(
                    "cannot create scratch directory in `{}`: {err}",
                    parent.display()
                )
            })?;
        Ok(Self(dir.keep()))
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.0).is_err() {
            make_dirs_writable(&self.0);
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// Chooses the parent for a scratch directory, falling back to `/tmp` when `$TMPDIR` lies
/// inside the repo, worktree or home directory.
fn scratch_parent(layout: &Layout) -> PathBuf {
    let default_tmp = std::env::temp_dir();
    let Ok(tmp_c) = fs::canonicalize(&default_tmp) else {
        return PathBuf::from("/tmp");
    };
    let forbidden = [&layout.repo_root, &layout.worktree, &layout.home_dir];
    let overlaps_forbidden = forbidden
        .iter()
        .any(|dir| fs::canonicalize(dir).is_ok_and(|c| tmp_c.starts_with(&c)));
    if overlaps_forbidden {
        PathBuf::from("/tmp")
    } else {
        tmp_c
    }
}

/// Gives the owner every permission on `root` and on each directory below it.
fn make_dirs_writable(root: &Path) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                stack.push(entry.path());
            }
        }
    }
}
