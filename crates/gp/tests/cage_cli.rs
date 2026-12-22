//! `gp cage` end to end: profile inspection, build-phase confinement, kernel exploit
//! resistance, signal / process-group cleanup, IPC scrubbing, real developer workflows and
//! zero-config git worktree ergonomics.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{Run, cage_cmd, mode_of, run_cage, set_mode};
use gp_core::cartridge::load_from_repo;
use gp_core::policy::{Layout, Phase, Tier, build_policy};
use gp_core::seatbelt::compile_sbpl;
use tempfile::TempDir;

const CARTRIDGE: &str = "schema = 1\n[oracle]\nprotected = [\"tests/**\"]\n[[oracle.exit]]\nname = \"tests\"\nargv = [\"true\"]\n";

struct Lab {
    _tmp: TempDir,
    base: PathBuf,
    repo: PathBuf,
    worktree: PathBuf,
    home: PathBuf,
    tmpdir: PathBuf,
}

impl Lab {
    fn new() -> Self {
        let tmp = TempDir::new().expect("temp dir");
        let base = fs::canonicalize(tmp.path()).expect("canonical");
        for rel in "main/.git worktrees/feature/tests/unit worktrees/feature/src home tmp"
            .split_whitespace()
        {
            fs::create_dir_all(base.join(rel)).expect("mkdir");
        }
        let worktree = base.join("worktrees/feature");
        for (name, text) in [
            ("cartridge.toml", CARTRIDGE),
            ("tests/a.rs", "a"),
            ("tests/unit/b.rs", "b"),
            ("src/lib.rs", "lib"),
        ] {
            let p = worktree.join(name);
            fs::write(&p, text).expect("write");
            set_mode(&p, 0o644);
        }
        Self {
            _tmp: tmp,
            repo: base.join("main"),
            worktree,
            home: base.join("home"),
            tmpdir: base.join("tmp"),
            base,
        }
    }

    fn cmd(&self) -> Command {
        cage_cmd(&self.worktree, &self.home, &self.tmpdir)
    }

    fn cmd_for(&self, options: &[&str], program: &[&str]) -> Command {
        let mut c = self.cmd();
        c.args(options)
            .arg("--repo")
            .arg(&self.repo)
            .arg("--worktree")
            .arg(&self.worktree)
            .arg("--")
            .args(program);
        c
    }

    fn cage(&self, options: &[&str], program: &[&str]) -> Run {
        Run::from_output(&self.cmd_for(options, program).output().expect("gp starts"))
    }

    fn sh(&self, options: &[&str], script: &str) -> Run {
        self.cage(options, &["/bin/sh", "-c", script])
    }

    fn spawn_sh(&self, options: &[&str], script: &str) -> std::process::Child {
        self.cmd_for(options, &["/bin/sh", "-c", script])
            .spawn()
            .expect("spawn gp")
    }

    fn write_script(&self, rel: &str, body: &str) -> PathBuf {
        let path = self.worktree.join(rel);
        fs::create_dir_all(path.parent().unwrap()).expect("mkdir");
        fs::write(&path, body).expect("write");
        set_mode(&path, 0o755);
        path
    }

    fn protect(&self, entries: &[&str]) {
        let list = entries
            .iter()
            .map(|e| format!("\"{e}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let doc = format!(
            "schema = 1\n[oracle]\nprotected = [{list}]\n[[oracle.exit]]\nname = \"t\"\nargv = [\"true\"]\n"
        );
        fs::write(self.worktree.join("cartridge.toml"), doc).expect("write cartridge");
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.worktree.join(name)).expect("read")
    }

    fn mode(&self, name: &str) -> u32 {
        mode_of(&self.worktree.join(name))
    }

    fn assert_tmpdir_clean(&self) {
        let left: Vec<_> = fs::read_dir(&self.tmpdir).expect("read dir").collect();
        assert!(left.is_empty(), "leaked temp entries: {left:?}");
    }

    fn assert_restored(&self) {
        for (name, text) in [
            ("cartridge.toml", CARTRIDGE),
            ("tests/a.rs", "a"),
            ("tests/unit/b.rs", "b"),
        ] {
            assert_eq!(
                (self.mode(name), self.read(name).as_str()),
                (0o644, text),
                "{name}"
            );
        }
        assert_eq!(self.mode("tests"), 0o755);
        self.assert_tmpdir_clean();
    }
}

#[test]
fn print_policy_default_phase_and_cli_error_codes() {
    let lab = Lab::new();
    let cart = load_from_repo(&lab.worktree).expect("cartridge");
    let layout = Layout {
        repo_root: lab.repo.clone(),
        worktree: lab.worktree.clone(),
        home_dir: lab.home.clone(),
        scratch_dir: None,
    };
    for (tw, tier) in [("0", Tier::Tier0), ("1", Tier::Tier1), ("2", Tier::Tier2)] {
        for (pw, phase) in [("default", Phase::Default), ("build", Phase::Build)] {
            let run = lab.cage(
                &["--tier", tw, "--phase", pw, "--print-policy"],
                &["/usr/bin/touch", "ran"],
            );
            let profile =
                compile_sbpl(&build_policy(tier, phase, Some(&cart), &layout).unwrap()).unwrap();
            assert_eq!(
                (run.code, run.stdout.trim_end(), run.stderr.as_str()),
                (Some(0), profile.trim_end(), "")
            );
            assert!(!lab.worktree.join("ran").exists());
            lab.assert_restored();
        }
    }
    let p_bare = lab
        .cage(&["--tier", "1", "--print-policy"], &["/usr/bin/true"])
        .stdout;
    assert_eq!(
        p_bare,
        lab.cage(
            &["--tier", "1", "--phase", "default", "--print-policy"],
            &["/usr/bin/true"]
        )
        .stdout
    );

    for (options, program, culprit) in [
        (&["--tier", "3"][..], &["true"][..], "3"),
        (&["--tier", "1", "--phase", "test"], &["true"], "test"),
        (&["--tier", "1", "--frobnicate"], &["true"], "--frobnicate"),
        (&[], &["true"], "--tier"),
        (&["--tier", "1"], &[], "PROGRAM"),
    ] {
        let run = lab.cage(options, program);
        assert_eq!((run.code, run.stdout.as_str()), (Some(2), ""));
        assert!(run.stderr.contains(culprit), "{run:?}");
    }

    let (broken, missing) = (Lab::new(), Lab::new());
    fs::write(broken.worktree.join("cartridge.toml"), "schema = 2\n").expect("write");
    fs::remove_dir_all(&missing.repo).expect("remove");
    for bad in [broken, missing] {
        assert_eq!(
            bad.cage(&["--tier", "1"], &["/usr/bin/touch", "ran"]).code,
            Some(125)
        );
        assert!(!bad.worktree.join("ran").exists());
    }
}

#[cfg(target_os = "macos")]
mod live {
    use super::*;
    use crate::common::{KillOnDrop, build_noop_dylib, git_worktree_pair, pid_alive, poll_until};
    use std::os::unix::net::UnixListener;

    const BUILD: [&str; 4] = ["--tier", "1", "--phase", "build"];

    #[test]
    fn core_tiers_arguments_and_repo_fallback_cartridge() {
        let lab = Lab::new();
        lab.cage(&["--tier", "0"], &["/bin/cat", "src/lib.rs"])
            .assert_ok_stdout("lib");
        lab.sh(&["--tier", "0"], "printf x > new").assert_denied();

        let echo = lab.cage(
            &["--tier", "0"],
            &[
                "/bin/sh",
                "-c",
                r#"printf '%s|' "$@"; exit 7"#,
                "sh",
                "--tier",
                "9",
                "a b",
            ],
        );
        assert_eq!(
            (echo.code, echo.stdout.as_str()),
            (Some(7), "--tier|9|a b|")
        );

        let scratch = lab.sh(
            &["--tier", "1"],
            r#"printf x > "$TMPDIR/file" && printf %s "$TMPDIR""#,
        );
        assert_eq!(scratch.code, Some(0), "{scratch:?}");
        assert!(!Path::new(&scratch.stdout).exists());
        lab.assert_restored();

        fs::rename(
            lab.worktree.join("cartridge.toml"),
            lab.repo.join("cartridge.toml"),
        )
        .expect("move");
        lab.sh(&BUILD, "printf x >> tests/a.rs").assert_denied();
        assert_eq!(lab.read("tests/a.rs"), "a");
    }

    #[test]
    fn ancestor_directory_rename_swap_is_blocked() {
        let lab = Lab::new();
        for d in ["packages/foo/tests", "packages/foo/src"] {
            fs::create_dir_all(lab.worktree.join(d)).expect("mkdir");
        }
        fs::write(
            lab.worktree.join("packages/foo/tests/t.rs"),
            "REAL_ORACLE\n",
        )
        .expect("write");
        fs::write(
            lab.worktree.join("packages/foo/src/lib.rs"),
            "pub fn ok() {}\n",
        )
        .expect("write");
        lab.protect(&["packages/foo/tests/**"]);

        for dir in ["packages", "packages/foo"] {
            lab.sh(&BUILD, &format!("mv {dir} {dir}_aside && mkdir -p packages/foo/tests && echo FAKE > packages/foo/tests/t.rs")).assert_denied();
            assert_eq!(lab.read("packages/foo/tests/t.rs"), "REAL_ORACLE\n");
        }
        assert_eq!(lab.sh(&BUILD, "printf '// impl\n' >> packages/foo/src/lib.rs && mkdir -p packages/bar && printf ok > packages/bar/mod.rs").code, Some(0));
        assert_eq!(lab.read("packages/bar/mod.rs"), "ok");
        lab.assert_tmpdir_clean();
    }

    #[test]
    fn wildcard_new_file_injection_is_blocked() {
        let lab = Lab::new();
        fs::create_dir_all(lab.worktree.join("fixtures")).expect("mkdir");
        fs::write(lab.worktree.join("fixtures/a.snap"), "snap_a").expect("write");
        fs::write(lab.worktree.join("fixtures/notes.txt"), "notes").expect("write");
        lab.protect(&["fixtures/*.snap", "tests/**/*.rs"]);

        for inj in [
            "echo X > fixtures/injected.snap",
            "echo X > tests/injected.rs",
            "mkdir -p tests/extra && echo X > tests/extra/injected.rs",
        ] {
            lab.sh(&BUILD, inj).assert_denied();
        }
        assert!(!lab.worktree.join("fixtures/injected.snap").exists());
        assert_eq!(
            lab.sh(&BUILD, "printf ' updated' >> fixtures/notes.txt")
                .code,
            Some(0)
        );
        assert_eq!(lab.read("fixtures/notes.txt"), "notes updated");
    }

    #[test]
    fn executable_script_preservation_and_symlink_unseal_escape_blocked() {
        let lab = Lab::new();
        let script = lab.write_script("verify/check.sh", "#!/bin/sh\necho VERIFY_SCRIPT_RAN\n");
        let _snap = lab.write_script("fixtures/a.snap", "snap");
        fs::create_dir_all(lab.base.join("outside")).expect("mkdir");
        let outside_secret = lab.base.join("outside/a.snap");
        fs::write(&outside_secret, "private_key").expect("write");
        set_mode(&outside_secret, 0o600);
        lab.protect(&["verify/check.sh", "fixtures/*.snap"]);

        lab.sh(&BUILD, "stat -f %Lp verify/check.sh && ./verify/check.sh")
            .assert_ok_stdout("555\nVERIFY_SCRIPT_RAN\n");
        assert_eq!(mode_of(&script), 0o755);

        lab.sh(
            &BUILD,
            "mv fixtures fixtures_old && ln -s ../../outside fixtures",
        )
        .assert_denied();
        assert_eq!((mode_of(&outside_secret), mode_of(&script)), (0o600, 0o755));
        lab.assert_tmpdir_clean();
    }

    #[test]
    fn parent_assassination_denied_and_external_sigterm_reaps_child_group() {
        let lab = Lab::new();
        let check = lab.write_script("verify/check.sh", "#!/bin/sh\nexit 0\n");
        lab.protect(&["tests/**", "verify/check.sh"]);

        let ppid_attack = lab.sh(&BUILD, "kill -9 $PPID");
        assert!(
            ppid_attack.code.is_some(),
            "gp killed by SIGKILL: {ppid_attack:?}"
        );
        ppid_attack.assert_denied();
        assert_eq!(
            (mode_of(&check), lab.mode("tests/a.rs"), lab.mode("tests")),
            (0o755, 0o644, 0o755)
        );
        lab.assert_tmpdir_clean();
        assert_eq!(
            lab.sh(
                &BUILD,
                "sleep 30 & p=$!; kill -TERM $p && wait $p 2>/dev/null; exit 0"
            )
            .code,
            Some(0)
        );

        let pid_file = lab.worktree.join("bg.pid");
        let mut gp_proc = lab.spawn_sh(&BUILD, "sleep 60 & printf '%s\\n' \"$!\" > bg.pid; wait");
        assert!(poll_until(5000, || fs::read_to_string(&pid_file)
            .is_ok_and(|s| s.ends_with('\n'))));
        let bg_pid: u32 = fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let _guard = KillOnDrop(bg_pid);

        assert!(
            Command::new("/bin/kill")
                .args(["-TERM", &gp_proc.id().to_string()])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            poll_until(5000, || gp_proc.try_wait().unwrap().is_some()),
            "gp hung after SIGTERM"
        );
        assert!(
            poll_until(500, || !pid_alive(bg_pid)),
            "grandchild {bg_pid} survived SIGTERM as an orphan"
        );
        assert_eq!(
            (mode_of(&check), lab.mode("tests/a.rs"), lab.mode("tests")),
            (0o755, 0o644, 0o755)
        );
        lab.assert_tmpdir_clean();
    }

    #[test]
    fn ipc_environment_scrubbing_and_tier_0_unix_socket_denial() {
        let lab = Lab::new();
        let dylib = build_noop_dylib(&lab.base);
        let probe = r#"printf '%s|%s|%s|%s|%s' "${SSH_AUTH_SOCK-}" "${TMUX-}" "${GIT_DIR-}" "${GIT_WORK_TREE-}" "${DYLD_INSERT_LIBRARIES-}""#;
        let out = lab
            .cmd()
            .envs([
                ("SSH_AUTH_SOCK", "/tmp/a.sock"),
                ("TMUX", "/tmp/t,1,0"),
                ("GIT_DIR", "/x/.git"),
                ("GIT_WORK_TREE", "/x"),
            ])
            .env("DYLD_INSERT_LIBRARIES", &dylib)
            .args([
                "--tier",
                "1",
                "--repo",
                lab.repo.to_str().unwrap(),
                "--worktree",
                lab.worktree.to_str().unwrap(),
                "--",
                "/bin/sh",
                "-c",
                probe,
            ])
            .output()
            .expect("gp starts");
        Run::from_output(&out).assert_ok_stdout("||||");

        let sock_tmp = tempfile::Builder::new()
            .prefix("gp-s-")
            .tempdir_in("/tmp")
            .expect("sock dir");
        let sock_path = sock_tmp.path().join("host.sock");
        let listener = UnixListener::bind(&sock_path).expect("bind");
        listener.set_nonblocking(true).expect("nonblocking");

        let py = "import socket, sys; s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); s.connect(sys.argv[1]); s.sendall(b'ESCAPE')";
        lab.cage(
            &["--tier", "0"],
            &["python3", "-c", py, sock_path.to_str().unwrap()],
        )
        .assert_denied();
        assert!(
            listener.accept().is_err(),
            "Tier 0 wrote to host AF_UNIX socket"
        );
    }

    #[test]
    fn tier_1_developer_workflows_with_tmp_worktree() {
        let repo_tmp = tempfile::Builder::new()
            .prefix("gp-r-")
            .tempdir_in("/tmp")
            .expect("repo");
        let wt_tmp = tempfile::Builder::new()
            .prefix("gp-w-")
            .tempdir_in("/tmp")
            .expect("wt");
        let home_tmp = TempDir::new().expect("home");
        let (repo, wt) = (
            fs::canonicalize(repo_tmp.path()).unwrap(),
            fs::canonicalize(wt_tmp.path()).unwrap(),
        );
        git_worktree_pair(&repo, &wt);

        let run_in_wt = |prog: &[&str]| {
            let mut args = vec![
                "--tier",
                "1",
                "--repo",
                repo.to_str().unwrap(),
                "--worktree",
                wt.to_str().unwrap(),
                "--",
            ];
            args.extend_from_slice(prog);
            run_cage(&repo, home_tmp.path(), Path::new("/tmp"), &args)
        };

        run_in_wt(&["/bin/sh", "-c", "cat <<EOF && f=$(mktemp \"$TMPDIR/t.XXXXXX\") && printf ok > \"$f\"\nsh_heredoc_ok\nEOF"]).assert_ok_stdout("sh_heredoc_ok\n");
        run_in_wt(&["/bin/zsh", "-c", "cat <<EOF\nzsh_heredoc_ok\nEOF"])
            .assert_ok_stdout("zsh_heredoc_ok\n");
        assert_eq!(
            run_in_wt(&[
                "python3",
                "-c",
                "import os, pty; m, s = pty.openpty(); os.write(s, b'ok'); os.close(m); os.close(s)"
            ])
            .code,
            Some(0)
        );
        run_in_wt(&["/bin/sh", "-c", "echo dev_stdout_ok > /dev/stdout"])
            .assert_ok_stdout("dev_stdout_ok\n");

        let cwd_run = run_in_wt(&["/bin/sh", "-c", "pwd -P && printf ok > created_rel.txt"]);
        assert_eq!(
            (cwd_run.code, cwd_run.stdout.trim()),
            (Some(0), wt.to_str().unwrap())
        );
        assert!(wt.join("created_rel.txt").exists() && !repo.join("created_rel.txt").exists());

        let status = run_in_wt(&["git", "status", "--porcelain"]);
        assert!(
            status.code == Some(0) && status.stdout.contains("?? created_rel.txt"),
            "{status:?}"
        );
        run_in_wt(&["/bin/sh", "-c", "echo 'gitdir: /tmp/evil' > .git"]).assert_denied();
    }

    #[test]
    fn zero_config_git_worktree_and_repeatable_protect_ergonomics() {
        let tmp = TempDir::new().expect("temp dir");
        let base = fs::canonicalize(tmp.path()).expect("canonical");
        let [repo, wt, home, tmpdir] = ["main", "wt", "home", "tmp"].map(|n| base.join(n));
        fs::create_dir_all(&home).expect("mkdir");
        fs::create_dir_all(&tmpdir).expect("mkdir");
        git_worktree_pair(&repo, &wt);

        let zero_cfg = |flags: &[&str], script: &str| {
            let mut args = BUILD.to_vec();
            args.extend_from_slice(flags);
            args.extend(["--", "/bin/sh", "-c", script]);
            run_cage(&wt, &home, &tmpdir, &args)
        };

        for denied in [
            "echo X >> tests/a.rs",
            "echo X > tests/injected.rs",
            "echo 'gitdir: /tmp/evil' > .git",
            "echo X >> ../main/src/lib.rs",
            "echo X >> ../main/.git/config",
        ] {
            zero_cfg(&["--protect", "tests/**"], denied).assert_denied();
        }
        assert_eq!(
            zero_cfg(
                &["--protect", "tests/**"],
                "printf '// zero-cfg\n' >> src/lib.rs"
            )
            .code,
            Some(0)
        );
        assert_eq!(
            (mode_of(&wt.join("tests/a.rs")), mode_of(&wt.join("tests"))),
            (0o644, 0o755)
        );

        fs::write(
            wt.join("cartridge.toml"),
            "schema = 1\n\n[oracle]\nprotected = [\"tests/**\"]\n",
        )
        .expect("write");
        fs::create_dir_all(wt.join("verify")).expect("mkdir");
        let check = wt.join("verify/check.sh");
        fs::write(&check, "#!/bin/sh\necho UNION_OK\n").expect("write");
        set_mode(&check, 0o755);

        let flags = [
            "--protect",
            "fixtures/*.snap",
            "--protect",
            "verify/check.sh",
        ];
        for denied in [
            "echo X >> tests/a.rs",
            "echo X > fixtures/injected.snap",
            "echo X >> verify/check.sh",
            "echo X >> cartridge.toml",
        ] {
            zero_cfg(&flags, denied).assert_denied();
        }
        zero_cfg(
            &flags,
            "./verify/check.sh && printf '// union\n' >> src/lib.rs",
        )
        .assert_ok_stdout("UNION_OK\n");
        assert_eq!(mode_of(&check), 0o755);
    }
}
