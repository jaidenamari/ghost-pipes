#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use gp::hygiene::{is_test_path, run_hygiene, scan_unified_diff};
use gp::resolve_gp_home;
use gp::workflows::{
    Harness, Role, WorkflowOpts, compile_bundle, prepare_imbue, recommended_tube,
    resolve_tube_workflows, resolve_workflows,
};
use tempfile::TempDir;

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| (*x).to_string()).collect()
}

fn git_ok(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?} failed");
}

fn init_git_repo(dir: &Path) {
    git_ok(dir, &["init", "-b", "main"]);
    git_ok(dir, &["config", "user.email", "test@example.com"]);
    git_ok(dir, &["config", "user.name", "Test"]);
    fs::write(dir.join("AGENTS.md"), "# Contract\n").unwrap();
    fs::write(dir.join("CLAUDE.md"), "@AGENTS.md\n").unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/lib.rs"), "pub fn ok() -> bool { true }\n").unwrap();
    git_ok(dir, &["add", "."]);
    git_ok(dir, &["commit", "-m", "init"]);
}

#[test]
fn monotonic_workflow_floor_tubes_roles_and_imbue_contract() {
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
        resolve_workflows(
            &s(&["direct"]),
            &s(&["web/App.tsx", "deploy/api.service"]),
            true
        )
        .unwrap(),
        s(&["direct"])
    );
    assert!(resolve_workflows(&s(&["nonexistent"]), &[], false).is_err());

    // 6 Control Tubes, role-scoped core imbuing, and recommended_tube precedence
    assert_eq!(
        resolve_tube_workflows(Some("design"), None, &[], &s(&["web/App.tsx"]), false).unwrap(),
        (Some("design".into()), s(&["write-plans"]))
    );
    assert_eq!(
        resolve_tube_workflows(
            Some("core"),
            Some(Role::Author),
            &[],
            &s(&["web/App.tsx"]),
            false
        )
        .unwrap()
        .1,
        s(&["write-plans"])
    );
    assert_eq!(
        resolve_tube_workflows(
            Some("core"),
            Some(Role::Oracle),
            &[],
            &s(&["web/App.tsx"]),
            false
        )
        .unwrap()
        .1,
        s(&["proptest-praxis"])
    );
    assert_eq!(
        resolve_tube_workflows(
            Some("core"),
            Some(Role::Builder),
            &[],
            &s(&["web/App.tsx"]),
            false
        )
        .unwrap()
        .1,
        s(&["proptest-praxis", "root-and-branch", "ui-validate"])
    );
    assert_eq!(
        resolve_tube_workflows(
            Some("core"),
            Some(Role::Critic),
            &[],
            &s(&["deploy/x.service"]),
            false
        )
        .unwrap()
        .1,
        s(&["mutation-challenger", "real-boundary"])
    );
    assert_eq!(
        resolve_tube_workflows(Some("core"), None, &[], &[], false)
            .unwrap()
            .1,
        s(&[
            "write-plans",
            "proptest-praxis",
            "mutation-challenger",
            "root-and-branch"
        ])
    );
    assert_eq!(
        resolve_tube_workflows(None, None, &s(&["migration"]), &[], false).unwrap(),
        (
            Some("migration".into()),
            s(&["real-boundary", "root-and-branch"])
        )
    );
    assert_eq!(
        recommended_tube(&s(&["migrations/001.sql", "src/core/x.rs", "web/App.tsx"])),
        "migration"
    );
    assert_eq!(
        recommended_tube(&s(&["src/core/parser.rs", "web/App.tsx"])),
        "core"
    );
    assert_eq!(recommended_tube(&s(&["web/App.tsx"])), "ui");
    assert_eq!(recommended_tube(&s(&["src/util.rs"])), "surgical");
    assert_eq!(
        resolve_workflows(&[], &s(&["prisma/schema.prisma"]), false).unwrap(),
        s(&["real-boundary"])
    );

    let gp_home = resolve_gp_home();
    let bundle = compile_bundle(&gp_home, &s(&["proptest-praxis"])).unwrap();
    let expected_ref = gp_home
        .join("skills/proptest-praxis/references/rust.md")
        .display()
        .to_string();
    assert!(
        bundle.contains("Universal Worker Laws")
            && bundle.contains(&expected_ref)
            && !bundle.contains("(references/")
    );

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
        &(Some("surgical".into()), s(&["root-and-branch"])),
        tmp.path(),
        &wf_opts,
        Some("fix bug"),
        Some(&out_bundle),
    )
    .unwrap();
    assert!(
        omp.argv.contains(&"--no-skills".to_string())
            && omp.argv.contains(&"--thinking".to_string())
    );
    assert!(!omp.argv.contains(&"--no-session".to_string()));

    let claude = prepare_imbue(
        &gp_home,
        Harness::Claude,
        &(None, s(&["direct"])),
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
fn hygiene_narration_stage_stamps_and_exit_lock_guards() {
    let bare_todo = concat!("// TO", "DO: handle edge");
    let ok_todo = concat!("// TO", "DO(#42): tracked");
    let nar1 = concat!("// previ", "ously, this returned 0");
    let nar2 = concat!("// now", " uses fast path");
    let nar3 = concat!("// no", " longer needed");
    let nar4 = concat!("// added", " for retry logic");
    let test_sleep = concat!("    std::thread::sl", "eep(dur);");
    let diff = format!(
        "+++ b/src/core.rs\n+{bare_todo}\n+{ok_todo}\n+{nar1}\n+{nar2}\n+{nar3}\n+{nar4}\n+{test_sleep}\n\
         +<title>Ghost Pipes — v2</title>\n\
         +++ b/tests/api_test.rs\n+{test_sleep}\n+++ b/docs/notes.md\n+{bare_todo}\n"
    );
    let mut findings = Vec::new();
    scan_unified_diff(&diff, &mut findings);
    assert_eq!(findings.len(), 6, "findings={findings:?}");
    assert!(
        is_test_path("crates/gp/tests/a.rs")
            && is_test_path("web/app.spec.ts")
            && !is_test_path("src/backoff.rs")
    );

    let tmp = TempDir::new().unwrap();
    let (repo, state) = (tmp.path().join("repo"), tmp.path().join("gp-state"));
    fs::create_dir_all(&repo).unwrap();
    init_git_repo(&repo);

    fs::write(repo.join("CLAUDE.md"), "# wrong\n").unwrap();
    fs::write(repo.join("scratch.bak"), "tmp\n").unwrap();
    let bad = run_hygiene(&repo, None, false).unwrap();
    assert!(!bad.ok && bad.findings.len() == 2);
    fs::write(repo.join("CLAUDE.md"), "@AGENTS.md\n").unwrap();
    fs::remove_file(repo.join("scratch.bak")).unwrap();

    fs::create_dir_all(repo.join("tests")).unwrap();
    fs::write(repo.join("tests/heavy_test.rs"), "// line\n".repeat(50)).unwrap();
    git_ok(&repo, &["add", "tests/heavy_test.rs"]);
    let loose = run_hygiene(&repo, None, false).unwrap();
    assert!(loose.ok && loose.mass_warning.is_some() && loose.mass.test_added == 50);
    assert!(!run_hygiene(&repo, None, true).unwrap().ok);
    git_ok(&repo, &["reset", "--hard", "HEAD"]);

    let gp_bin = env!("CARGO_BIN_EXE_gp");
    let repo_s = repo.display().to_string();
    let run_gp = |args: &[&str]| {
        Command::new(gp_bin)
            .args(args)
            .env("GP_STATE_DIR", &state)
            .output()
            .unwrap()
    };

    // Open surgical lane, stamp stage, verify Exit Lock refuses failed gate, hygiene, dirty & unmerged
    let open = run_gp(&[
        "open",
        "lane-a",
        "--repo",
        &repo_s,
        "--tube",
        "surgical",
        "--harness",
        "claude",
        "--json",
    ]);
    assert!(
        open.status.success(),
        "{}",
        String::from_utf8_lossy(&open.stderr)
    );
    let wt = PathBuf::from(
        serde_json::from_slice::<serde_json::Value>(&open.stdout).unwrap()["worktree"]
            .as_str()
            .unwrap(),
    );

    let stg = run_gp(&[
        "stage", "lane-a", "build", "--repo", &repo_s, "--role", "builder", "--note", "impl",
        "--json",
    ]);
    assert!(stg.status.success());
    let stg_j: serde_json::Value = serde_json::from_slice(&stg.stdout).unwrap();
    assert_eq!(stg_j["stage"].as_str(), Some("build"));
    assert!(stg_j["tree_sha"].as_str().is_some_and(|h| h.len() == 40));

    // Exit Lock refuses failed gate and keeps lane open
    assert!(
        !run_gp(&["close", "lane-a", "--repo", &repo_s, "--gate", "false"])
            .status
            .success()
    );
    let rows: serde_json::Value =
        serde_json::from_slice(&run_gp(&["board", "--repo", &repo_s, "--json"]).stdout).unwrap();
    assert_eq!(rows[0]["status"].as_str(), Some("open"));
    assert_eq!(rows[0]["tube"].as_str(), Some("surgical"));
    assert_eq!(rows[0]["stage"].as_str(), Some("build"));

    // Exit Lock refuses hygiene failure
    fs::write(wt.join("src/dirty.rs"), format!("{bare_todo}\n")).unwrap();
    git_ok(&wt, &["add", "src/dirty.rs"]);
    assert!(
        !run_gp(&["close", "lane-a", "--repo", &repo_s])
            .status
            .success()
    );

    // Clean code, still dirty -> --remove-worktree refused; commit unmerged -> refused; merge -> passes!
    fs::write(wt.join("src/dirty.rs"), "pub fn x() {}\n").unwrap();
    assert!(
        !run_gp(&["close", "lane-a", "--repo", &repo_s, "--remove-worktree"])
            .status
            .success()
    );
    git_ok(&wt, &["add", "src/dirty.rs"]);
    git_ok(&wt, &["commit", "-m", "clean work"]);
    assert!(
        !run_gp(&["close", "lane-a", "--repo", &repo_s, "--remove-worktree"])
            .status
            .success()
    );
    git_ok(&repo, &["merge", "--ff-only", "gp/lane-a"]);

    let ok_close = run_gp(&[
        "close",
        "lane-a",
        "--repo",
        &repo_s,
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
    assert_eq!(receipt["gate_status"].as_str(), Some("passed"));
    assert!(receipt["tree_sha"].as_str().is_some_and(|h| h.len() == 40));
    assert!(!wt.exists());

    // Read-only tube (`design`) refuses non-doc code edits, allows docs-only edits
    let ro = run_gp(&[
        "open", "spec-a", "--repo", &repo_s, "--tube", "design", "--json",
    ]);
    assert!(ro.status.success());
    let ro_wt = PathBuf::from(
        serde_json::from_slice::<serde_json::Value>(&ro.stdout).unwrap()["worktree"]
            .as_str()
            .unwrap(),
    );
    fs::write(ro_wt.join("src/lib.rs"), "pub fn ok() -> bool { false }\n").unwrap();
    let ro_bad = run_gp(&["close", "spec-a", "--repo", &repo_s]);
    assert!(!ro_bad.status.success());
    assert!(String::from_utf8_lossy(&ro_bad.stderr).contains("read-only tube"));

    git_ok(&ro_wt, &["checkout", "--", "src/lib.rs"]);
    fs::create_dir_all(ro_wt.join("docs")).unwrap();
    fs::write(ro_wt.join("docs/spec.md"), "# Spec\n").unwrap();
    let ro_ok = run_gp(&["close", "spec-a", "--repo", &repo_s, "--json"]);
    assert!(
        ro_ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ro_ok.stderr)
    );
    let ro_rec: serde_json::Value = serde_json::from_slice(&ro_ok.stdout).unwrap();
    assert_eq!(ro_rec["gate_status"].as_str(), Some("skipped"));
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
        "#!/usr/bin/env python3\nimport os, sys\n\
         assert os.isatty(0), 'stdin not a tty'\n\
         assert os.tcgetpgrp(0) == os.getpgrp(), f'pgrp mismatch: {os.tcgetpgrp(0)} != {os.getpgrp()}'\n\
         sys.stdout.write('READY\\n'); sys.stdout.flush()\n\
         line = sys.stdin.readline().strip()\n\
         sys.stdout.write(f'GOT:{line}\\n'); sys.stdout.flush()\n",
    ).unwrap();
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
buf, sent = b"", False
for _ in range(200):
    r, _, _ = select.select([master], [], [], 5.0)
    if not r: break
    try: chunk = os.read(master, 4096)
    except OSError: break
    if not chunk: break
    buf += chunk
    if not sent and b"READY" in buf:
        os.write(master, b"hello-pty\n"); sent = True
_, status = os.waitpid(pid, os.WUNTRACED)
os.close(master)
assert not os.WIFSTOPPED(status), f"child stopped: {os.WSTOPSIG(status)}"
assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, f"status={status} buf={buf!r}"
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
        "PTY failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
