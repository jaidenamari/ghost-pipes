//! One caged run: the temporary files, the seal, the sandboxed program and its signals.
//!
//! Everything set up here is undone when [`run`] returns, whichever way it returns. A signal
//! that would end `gp` is passed on to the program instead, so that `gp` outlives it and
//! still cleans up.

use std::fs;
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{self, ExitCode, ExitStatus};
use std::thread;
use std::time::Duration;

use gp_core::cartridge::Cartridge;
use gp_core::policy::{Phase, Tier};
use gp_core::seal::{SealManifest, seal_paths, unseal_paths};
use rustix::process::{Pid, Signal, kill_process};
use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};
use signal_hook::iterator::Signals;

use crate::{CageArgs, SANDBOX_EXEC, profile_of};

/// How long to sleep between two looks at the program and at the signals received.
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Runs `args.program` under `/usr/bin/sandbox-exec` and returns its exit code.
pub(crate) fn run(
    args: &CageArgs,
    cartridge: Option<&Cartridge>,
    home_dir: PathBuf,
) -> Result<ExitCode, String> {
    let temp = TempDir::create()?;
    let scratch_dir = (args.tier != Tier::Tier0).then(|| temp.0.join("scratch"));
    if let Some(dir) = &scratch_dir {
        fs::create_dir(dir).map_err(|err| format!("cannot create `{}`: {err}", dir.display()))?;
    }
    let (policy, profile) = profile_of(args, cartridge, home_dir, scratch_dir)?;
    let profile_path = temp.0.join("profile.sb");
    fs::write(&profile_path, profile)
        .map_err(|err| format!("cannot write `{}`: {err}", profile_path.display()))?;

    let mut command = process::Command::new(SANDBOX_EXEC);
    command
        .arg("-f")
        .arg(&profile_path)
        .arg("--")
        .args(&args.program);
    if let Some(scratch) = &policy.scratch_write {
        command.env("TMPDIR", scratch);
    }

    // Signals are caught before anything is sealed: from here on none of them ends `gp`.
    let mut signals = Signals::new([SIGHUP, SIGINT, SIGQUIT, SIGTERM])
        .map_err(|err| format!("cannot catch signals: {err}"))?;
    let _seal = match args.phase {
        Phase::Build => {
            let protected = cartridge.map_or(&[][..], |cartridge| &cartridge.protected_paths);
            let manifest = seal_paths(&args.worktree, protected).map_err(|err| err.to_string())?;
            Some(Seal(manifest))
        }
        Phase::Default => None,
    };

    let mut child = command
        .spawn()
        .map_err(|err| format!("failed to run {SANDBOX_EXEC}: {err}"))?;
    loop {
        for signal in signals.pending().filter_map(Signal::from_named_raw) {
            // The program may be gone already; the wait below finds that out.
            let _ = kill_process(Pid::from_child(&child), signal);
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

/// A directory of its own in the system's temporary directory, open to its owner only and
/// removed with everything in it when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn create() -> Result<Self, String> {
        let parent = std::env::temp_dir();
        let pid = process::id();
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        let mut attempt = 0_u32;
        loop {
            let path = parent.join(format!("gp-cage-{pid}-{attempt}"));
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => attempt += 1,
                Err(err) => return Err(format!("cannot create `{}`: {err}", path.display())),
            }
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.0).is_err() {
            // The program may have left directories that cannot be emptied as they are.
            make_dirs_writable(&self.0);
            let _ = fs::remove_dir_all(&self.0);
        }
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
