#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use gp::hygiene::{is_test_path, run_hygiene, scan_unified_diff};
use gp::resolve_gp_home;
use gp::workflows::{Harness, WorkflowOpts, compile_bundle, prepare_imbue, resolve_workflows};
use tempfile::TempDir;

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| (*x).to_string()).collect()
}

fn init_git_repo(dir: &Path) {
    let run = |args: &[&str]| {
        let st = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .status()
            .unwrap();
        assert!(st.success(), "git {args:?} failed");
    };
    run(&["init", "-b", "main"]);
    run(&["config", "user.email", "test@example.com"]);
    run(&["config", "user.name", "Test"]);
    fs::write(dir.join("AGENTS.md"), "# Contract\n").unwrap();
    fs::write(dir.join("CLAUDE.md"), "@AGENTS.md\n").unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/lib.rs"), "pub fn ok() -> bool { true }\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-m", "init"]);
}

#[test]
fn monotonic_workflow_floor_and_imbue_contract() {
    assert_eq!(resolve_workflows(&[], &[], false).unwrap(), s(&["direct"]));
    assert_eq!(
        resolve_workflows(&s(&["direct"]), &s(&["web/App.tsx"]), false).unwrap(),
        s(&["ui-validate"])
    );
    assert_eq!(
        resolve_workflows(
            &s(&["root-and-branch"]),
            &s(&["src/site/home.rs", "deploy/run.sh"]),
            false
        )
        .unwrap(),
        s(&["root-and-branch", "ui-validate", "real-boundary"])
    );
    assert_eq!(
        resolve_workflows(&[], &s(&["src/empty.rs"]), false).unwrap(),
        s(&["direct"])
    );
    assert_eq!(
        resolve_workflows(&[], &s(&["src/pty_runner.rs", "docker-compose.yml"]), false).unwrap(),
        s(&["real-boundary"])
    );
    assert_eq!(
        resolve_workflows(
            &s(&["direct"]),
            &s(&["web/App.tsx", "deploy/api.service"]),
            true
        )
        .unwrap(),
        s(&["direct"])
    );
    assert!(resolve_workflows(&s(&["nonexistent"]), &[], false).is_err());

    let gp_home = resolve_gp_home();
    let bundle = compile_bundle(&gp_home, &s(&["proptest-praxis"])).unwrap();
    let expected_ref = gp_home
        .join("skills/proptest-praxis/references/rust.md")
        .display()
        .to_string();
    assert!(bundle.contains("Universal Worker Laws"));
    assert!(bundle.contains(&expected_ref));
    assert!(!bundle.contains("(references/"));

    let tmp = TempDir::new().unwrap();
    let wf_opts = WorkflowOpts {
        model: Some("m1".into()),
        effort: Some("high".into()),
        ..Default::default()
    };
    let out_bundle = tmp.path().join("BUNDLE.md");
    let omp = prepare_imbue(
        &gp_home,
        Harness::Omp,
        &s(&["root-and-branch"]),
        tmp.path(),
        &wf_opts,
        Some("fix bug"),
        Some(&out_bundle),
    )
    .unwrap();
    assert!(omp.argv.contains(&"--no-skills".to_string()));
    assert!(omp.argv.contains(&"--thinking".to_string()));
    assert!(!omp.argv.contains(&"--no-session".to_string()));

    let claude = prepare_imbue(
        &gp_home,
        Harness::Claude,
        &s(&["direct"]),
        tmp.path(),
        &wf_opts,
        None,
        Some(&out_bundle),
    )
    .unwrap();
    assert!(
        claude
            .argv
            .contains(&"--disable-slash-commands".to_string())
    );
    assert!(
        claude
            .argv
            .contains(&"--append-system-prompt-file".to_string())
    );
}

#[test]
fn hygiene_classifier_mass_accounting_and_worktree_close_guard() {
    let bare_todo = concat!("// TO", "DO: handle edge");
    let ok_todo = concat!("// TO", "DO(#42): tracked");
    let changelog = concat!("// previ", "ously, this returned 0");
    let test_sleep = concat!("    std::thread::sl", "eep(dur);");
    let diff = format!(
        "+++ b/src/core.rs\n+{bare_todo}\n+{ok_todo}\n+{changelog}\n+{test_sleep}\n\
         +++ b/tests/api_test.rs\n+{test_sleep}\n\
         +++ b/docs/notes.md\n+{bare_todo}\n"
    );
    let mut findings = Vec::new();
    scan_unified_diff(&diff, &mut findings);
    assert_eq!(findings.len(), 3, "findings={findings:?}");
    assert!(findings.iter().any(|f| f.contains("bare TODO/FIXME")));
    assert!(findings.iter().any(|f| f.contains("changelog narration")));
    assert!(
        findings
            .iter()
            .any(|f| f.contains("tests/api_test.rs: sleep-poll"))
    );
    assert!(is_test_path("crates/gp/tests/a.rs") && is_test_path("web/app.spec.ts"));
    assert!(!is_test_path("src/backoff.rs"));

    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("repo");
    let state = tmp.path().join("gp-state");
    fs::create_dir_all(&repo).unwrap();
    init_git_repo(&repo);

    fs::write(repo.join("CLAUDE.md"), "# wrong\n").unwrap();
    fs::write(repo.join("scratch.bak"), "tmp\n").unwrap();
    let bad = run_hygiene(&repo, None, false).unwrap();
    assert!(!bad.ok);
    assert!(bad.findings.iter().any(|f| f.contains("@AGENTS.md")));
    assert!(bad.findings.iter().any(|f| f.contains("scratch.bak")));

    fs::write(repo.join("CLAUDE.md"), "@AGENTS.md\n").unwrap();
    fs::remove_file(repo.join("scratch.bak")).unwrap();
    fs::create_dir_all(repo.join("tests")).unwrap();
    let big_test = "// line\n".repeat(50);
    fs::write(repo.join("tests/heavy_test.rs"), &big_test).unwrap();
    let st = Command::new("git")
        .args([
            "-C",
            &repo.display().to_string(),
            "add",
            "tests/heavy_test.rs",
        ])
        .status()
        .unwrap();
    assert!(st.success());
    let loose = run_hygiene(&repo, None, false).unwrap();
    assert!(loose.ok && loose.mass_warning.is_some() && loose.mass.test_added == 50);
    let strict = run_hygiene(&repo, None, true).unwrap();
    assert!(!strict.ok);

    let st_rm = Command::new("git")
        .args(["-C", &repo.display().to_string(), "reset", "--hard", "HEAD"])
        .status()
        .unwrap();
    assert!(st_rm.success());

    // Isolate ~/.gp state dir via subprocess for clean parallel-safe env isolation
    let gp_bin = env!("CARGO_BIN_EXE_gp");
    let run_gp = |args: &[&str]| {
        Command::new(gp_bin)
            .args(args)
            .env("GP_STATE_DIR", &state)
            .output()
            .unwrap()
    };

    let open_out = run_gp(&[
        "open",
        "lane-a",
        "--repo",
        &repo.display().to_string(),
        "--workflow",
        "root-and-branch",
        "--harness",
        "claude",
        "--json",
    ]);
    assert!(
        open_out.status.success(),
        "{}",
        String::from_utf8_lossy(&open_out.stderr)
    );
    let opened: serde_json::Value = serde_json::from_slice(&open_out.stdout).unwrap();
    let wt = PathBuf::from(opened["worktree"].as_str().unwrap());
    assert!(wt.is_dir());
    assert!(opened["argv"].is_array());

    // Dirty worktree refuses --remove-worktree
    fs::write(wt.join("src/dirty.rs"), "pub fn x() {}\n").unwrap();
    let dirty_close = run_gp(&[
        "close",
        "lane-a",
        "--repo",
        &repo.display().to_string(),
        "--remove-worktree",
    ]);
    assert!(!dirty_close.status.success());
    assert!(wt.is_dir());

    // Committed but unmerged refuses --remove-worktree
    for args in [
        &["add", "src/dirty.rs"][..],
        &["commit", "-m", "unmerged work"][..],
    ] {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&wt)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let unmerged_close = run_gp(&[
        "close",
        "lane-a",
        "--repo",
        &repo.display().to_string(),
        "--remove-worktree",
    ]);
    assert!(!unmerged_close.status.success());
    assert!(wt.is_dir());

    // Board shows open lane with live src diff
    let board_out = run_gp(&["board", "--repo", &repo.display().to_string(), "--json"]);
    assert!(board_out.status.success());
    let rows: serde_json::Value = serde_json::from_slice(&board_out.stdout).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["src_added"].as_u64(), Some(1));

    // Merge into main, then close --remove-worktree succeeds and writes receipt.json
    assert!(
        Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["merge", "--ff-only", "gp/lane-a"])
            .status()
            .unwrap()
            .success()
    );
    let ok_close = run_gp(&[
        "close",
        "lane-a",
        "--repo",
        &repo.display().to_string(),
        "--gate",
        "true",
        "--remove-worktree",
        "--json",
    ]);
    assert!(
        ok_close.status.success(),
        "{}",
        String::from_utf8_lossy(&ok_close.stderr)
    );
    let receipt: serde_json::Value = serde_json::from_slice(&ok_close.stdout).unwrap();
    assert_eq!(receipt["hygiene_ok"].as_bool(), Some(true));
    assert_eq!(receipt["gate_exit"].as_i64(), Some(0));
    assert!(!wt.exists());
}

#[test]
fn imbue_exec_in_real_pty_preserves_foreground_tty() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    let fake_bin = tmp.path().join("bin");
    fs::create_dir_all(&fake_bin).unwrap();
    let fake_codex = fake_bin.join("codex");
    fs::write(
        &fake_codex,
        "#!/usr/bin/env python3\n\
         import os, sys\n\
         assert os.isatty(0), 'stdin not a tty'\n\
         assert os.tcgetpgrp(0) == os.getpgrp(), f'pgrp mismatch: {os.tcgetpgrp(0)} != {os.getpgrp()}'\n\
         sys.stdout.write('READY\\n')\n\
         sys.stdout.flush()\n\
         line = sys.stdin.readline().strip()\n\
         sys.stdout.write(f'GOT:{line}\\n')\n\
         sys.stdout.flush()\n",
    )
    .unwrap();
    fs::set_permissions(&fake_codex, fs::Permissions::from_mode(0o755)).unwrap();

    let driver = r#"
import os, pty, select, sys
gp_bin, cwd, state, bin_dir = sys.argv[1:5]
env = os.environ.copy()
env["PATH"] = bin_dir + ":" + env.get("PATH", "")
env["GP_STATE_DIR"] = state
pid, master = pty.fork()
if pid == 0:
    os.execvpe(gp_bin, [gp_bin, "imbue", "--harness", "codex", "--workflow", "direct", "--cwd", cwd], env)
buf = b""
sent = False
for _ in range(200):
    r, _, _ = select.select([master], [], [], 5.0)
    if not r:
        break
    try:
        chunk = os.read(master, 4096)
    except OSError:
        break
    if not chunk:
        break
    buf += chunk
    if not sent and b"READY" in buf:
        os.write(master, b"hello-pty\n")
        sent = True
_, status = os.waitpid(pid, os.WUNTRACED)
os.close(master)
assert not os.WIFSTOPPED(status), f"child stopped with signal {os.WSTOPSIG(status)}"
assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, f"bad status={status} buf={buf!r}"
assert b"GOT:hello-pty" in buf, f"missing echo in {buf!r}"
"#;

    let out = Command::new("python3")
        .args([
            "-c",
            driver,
            env!("CARGO_BIN_EXE_gp"),
            &tmp.path().display().to_string(),
            &tmp.path().join("state").display().to_string(),
            &fake_bin.display().to_string(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "PTY test failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
