#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use gp::hygiene::{is_test_path, run_hygiene, scan_unified_diff};
use gp::resolve_gp_home;
use gp::workflows::{
    Harness, Role, WorkflowOpts, compile_bundle, prepare_imbue, recommended_tube,
    resolve_tube_workflows, resolve_workflows,
};
use proptest::prelude::*;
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

fn git_out(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?} failed");
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn init_repo(dir: &Path, lib: &str) {
    fs::create_dir_all(dir.join("src")).unwrap();
    git_ok(dir, &["init", "-b", "main"]);
    git_ok(dir, &["config", "user.email", "test@example.com"]);
    git_ok(dir, &["config", "user.name", "Test"]);
    fs::write(dir.join("AGENTS.md"), "# Contract\n").unwrap();
    fs::write(dir.join("CLAUDE.md"), "@AGENTS.md\n").unwrap();
    fs::write(dir.join("src/lib.rs"), lib).unwrap();
    git_ok(dir, &["add", "."]);
    git_ok(dir, &["commit", "-m", "init"]);
}

proptest! {
    #[test]
    fn recommended_tube_resolution_is_strictly_monotone(
        a in prop::collection::vec(prop::sample::select(vec![
            "src/util.rs", "web/App.tsx", "web/theme", "deploy", "Dockerfile",
            "src/pty_runner.rs", "src/parser/lexer.rs", "migrations/001.sql", "prisma/schema.prisma"
        ]), 0..5),
        extra in prop::collection::vec(prop::sample::select(vec![
            "src/util.rs", "web/App.tsx", "web/theme/tokens.json", "deploy/api.service",
            "app/Dockerfile.prod", "src/openpty.c", "src/core/mod.rs", "migrations/002.sql"
        ]), 0..4),
    ) {
        let pa: Vec<String> = a.into_iter().map(Into::into).collect();
        let mut pb = pa.clone();
        pb.extend(extra.into_iter().map(Into::into));
        let ra: BTreeSet<_> = resolve_tube_workflows(Some(recommended_tube(&pa)), None, &[], &pa, false).unwrap().1.into_iter().collect();
        let rb: BTreeSet<_> = resolve_tube_workflows(Some(recommended_tube(&pb)), None, &[], &pb, false).unwrap().1.into_iter().collect();
        prop_assert!(ra.is_subset(&rb), "A={pa:?} ({ra:?}) not subset of B={pb:?} ({rb:?})");
    }
}

#[test]
fn workflows_tubes_roles_floors_and_imbue_contract() {
    assert_eq!(resolve_workflows(&[], &[], false).unwrap(), s(&["direct"]));
    // Kills M01 (theme/), M02 (Dockerfile), and guards bare dirs + pty tokens
    assert_eq!(
        resolve_workflows(&[], &s(&["web/theme/a.rs"]), false).unwrap(),
        s(&["ui-validate"])
    );
    assert_eq!(
        resolve_workflows(&[], &s(&["web/theme"]), false).unwrap(),
        s(&["ui-validate"])
    );
    assert_eq!(
        resolve_workflows(&[], &s(&["Dockerfile"]), false).unwrap(),
        s(&["real-boundary"])
    );
    assert_eq!(
        resolve_workflows(&[], &s(&["deploy"]), false).unwrap(),
        s(&["real-boundary"])
    );
    assert_eq!(
        resolve_workflows(&[], &s(&["src/empty.rs"]), false).unwrap(),
        s(&["direct"])
    );
    assert_eq!(
        resolve_workflows(&[], &s(&["src/openpty.c"]), false).unwrap(),
        s(&["real-boundary"])
    );
    assert_eq!(
        resolve_workflows(&s(&["direct"]), &s(&["web/App.tsx", "Dockerfile"]), true).unwrap(),
        s(&["direct"])
    );
    assert!(resolve_workflows(&s(&["nonexistent"]), &[], false).is_err());

    // Role-disjoint core + tube expansion + recommended_tube precedence (core > migration > ui > surgical)
    assert_eq!(
        resolve_tube_workflows(Some("design"), None, &[], &s(&["web/App.tsx"]), false)
            .unwrap()
            .1,
        s(&["write-plans"])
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
        recommended_tube(&s(&["src/parser/lexer.rs", "migrations/001.sql"])),
        "core"
    );
    assert_eq!(
        recommended_tube(&s(&["migrations/001.sql", "web/App.tsx"])),
        "migration"
    );
    assert_eq!(recommended_tube(&s(&["web/App.tsx"])), "ui");
    assert_eq!(recommended_tube(&s(&["src/util.rs"])), "surgical");

    // Bundle absolute ref rewriting + codex effort + `--` guard for dash-prefixed task
    let gp_home = resolve_gp_home();
    let bundle = compile_bundle(&gp_home, &s(&["proptest-praxis"])).unwrap();
    assert!(
        bundle.contains(
            &gp_home
                .join("skills/proptest-praxis/references/rust.md")
                .display()
                .to_string()
        )
    );
    assert!(!bundle.contains("(references/"));

    let tmp = TempDir::new().unwrap();
    let wf_opts = WorkflowOpts {
        model: Some("m1".into()),
        effort: Some("high".into()),
        ..Default::default()
    };
    let out_b = tmp.path().join("BUNDLE.md");
    let claude = prepare_imbue(
        &gp_home,
        Harness::Claude,
        &(None, s(&["direct"])),
        tmp.path(),
        &wf_opts,
        Some("--danger"),
        Some(&out_b),
    )
    .unwrap();
    assert!(claude.argv.windows(2).any(|w| w == ["--", "--danger"]));
    let codex = prepare_imbue(
        &gp_home,
        Harness::Codex,
        &(None, s(&["direct"])),
        tmp.path(),
        &wf_opts,
        Some("go"),
        Some(&out_b),
    )
    .unwrap();
    assert!(
        codex
            .argv
            .windows(2)
            .any(|w| w == ["-c", "model_reasoning_effort=\"high\""])
    );
}

#[test]
fn hygiene_nul_safe_paths_and_switchboard_exit_lock_guards() {
    let bare = concat!("// TO", "DO: fix");
    let tracked = concat!("// TO", "DO(#42): ok");
    let lifetime = concat!("pub fn f() -> &'static str { \"x\" } // TO", "DO: rust");
    let html_todo = concat!("<!-- TO", "DO: html -->");
    let diff = format!(
        "+++ b/src/a.rs\n+{bare}\n+{tracked}\n+{lifetime}\n+++ b/web/a.html\n+{html_todo}\n+++ b/docs/a.md\n+{bare}\n"
    );
    let mut findings = Vec::new();
    scan_unified_diff(&diff, &mut findings);
    assert_eq!(findings.len(), 3, "{findings:?}");
    assert!(
        is_test_path("tests/a.rs")
            && is_test_path("src/x_test.go")
            && is_test_path("web/app.spec.ts")
    );
    assert!(!is_test_path("src/inspect.rs") && !is_test_path("src/latest.rs"));

    let tmp = TempDir::new().unwrap();
    let (repo_a, repo_b, state) = (
        tmp.path().join("team-a/app"),
        tmp.path().join("team-b/app"),
        tmp.path().join("state"),
    );
    init_repo(&repo_a, "pub fn a() {}\n");
    init_repo(&repo_b, "pub fn b() {}\n");

    // Invalid --base errors; missing CLAUDE.md fails; staged .orig & untracked .tmp fail (kills M03)
    assert!(run_hygiene(&repo_a, Some("HEAD~99"), false).is_err());
    fs::remove_file(repo_a.join("CLAUDE.md")).unwrap();
    assert!(!run_hygiene(&repo_a, None, false).unwrap().ok);
    fs::write(repo_a.join("CLAUDE.md"), "@AGENTS.md\n").unwrap();
    fs::write(repo_a.join("src/a.orig"), "x\n").unwrap();
    git_ok(&repo_a, &["add", "src/a.orig"]);
    fs::write(repo_a.join("b.tmp"), "y\n").unwrap();
    let sc = run_hygiene(&repo_a, None, false).unwrap();
    assert!(
        !sc.ok
            && sc.findings.iter().any(|f| f.contains("a.orig"))
            && sc.findings.iter().any(|f| f.contains("b.tmp"))
    );
    git_ok(&repo_a, &["reset", "--hard", "HEAD"]);
    fs::remove_file(repo_a.join("b.tmp")).unwrap();

    // Non-ASCII + rename path floors via gp workflows --diff
    let gp_bin = env!("CARGO_BIN_EXE_gp");
    let run_gp = |cwd: &Path, args: &[&str]| {
        Command::new(gp_bin)
            .current_dir(cwd)
            .args(args)
            .env("GP_STATE_DIR", &state)
            .output()
            .unwrap()
    };
    fs::create_dir_all(repo_a.join("deploy")).unwrap();
    fs::write(repo_a.join("deploy/café.service"), "[Unit]\n").unwrap();
    let wf_j: serde_json::Value =
        serde_json::from_slice(&run_gp(&repo_a, &["workflows", "--diff", "HEAD", "--json"]).stdout)
            .unwrap();
    assert!(
        wf_j["resolved"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "real-boundary")
    );
    fs::remove_dir_all(repo_a.join("deploy")).unwrap();

    // Same-name repos get distinct worktrees
    let path_a = repo_a.display().to_string();
    let path_b = repo_b.display().to_string();
    let oa: serde_json::Value = serde_json::from_slice(
        &run_gp(
            &repo_a,
            &[
                "open", "fix", "--repo", &path_a, "--tube", "surgical", "--json",
            ],
        )
        .stdout,
    )
    .unwrap();
    let ob: serde_json::Value = serde_json::from_slice(
        &run_gp(
            &repo_b,
            &[
                "open", "fix", "--repo", &path_b, "--tube", "surgical", "--json",
            ],
        )
        .stdout,
    )
    .unwrap();
    let (wta, wtb) = (
        PathBuf::from(oa["worktree"].as_str().unwrap()),
        PathBuf::from(ob["worktree"].as_str().unwrap()),
    );
    assert_ne!(wta, wtb);

    // In-worktree gp stage (no --repo flag!)
    let stg = run_gp(
        &wta,
        &["stage", "fix", "build", "--role", "builder", "--json"],
    );
    assert!(
        stg.status.success(),
        "{}",
        String::from_utf8_lossy(&stg.stderr)
    );

    // Kills M04, M05, M06: untracked & non-build ignored files block --remove-worktree even with --force; build caches pass
    fs::write(wta.join(".gitignore"), ".env\ntarget/\nnode_modules/\n").unwrap();
    git_ok(&wta, &["add", ".gitignore"]);
    git_ok(&wta, &["commit", "-m", "ignore"]);
    fs::write(wta.join("src/wip.rs"), "pub fn w() {}\n").unwrap();
    assert!(
        !run_gp(&wta, &["close", "fix", "--remove-worktree", "--force"])
            .status
            .success()
    );
    assert!(wta.join("src/wip.rs").is_file());
    let board_open: serde_json::Value =
        serde_json::from_slice(&run_gp(&wta, &["board", "--repo", &path_a, "--json"]).stdout)
            .unwrap();
    assert_eq!(board_open.as_array().unwrap().len(), 1);
    fs::remove_file(wta.join("src/wip.rs")).unwrap();

    // Squash-merge first so only ignored-file guard is under test: target/ + node_modules/ + .env refuses & lists ONLY .env
    git_ok(&repo_a, &["merge", "--squash", "gp/fix"]);
    git_ok(&repo_a, &["commit", "-m", "squash fix"]);
    fs::create_dir_all(wta.join("target/debug")).unwrap();
    fs::create_dir_all(wta.join("node_modules/pkg")).unwrap();
    fs::write(wta.join("target/debug/app"), "bin\n").unwrap();
    fs::write(wta.join("node_modules/pkg/index.js"), "export {};\n").unwrap();
    fs::write(wta.join(".env"), "SECRET=1\n").unwrap();
    let ign_refuse = run_gp(&wta, &["close", "fix", "--remove-worktree"]);
    assert!(!ign_refuse.status.success());
    let ign_err = String::from_utf8_lossy(&ign_refuse.stderr);
    assert!(
        ign_err.contains(".env")
            && !ign_err.contains("target/")
            && !ign_err.contains("node_modules/"),
        "{ign_err}"
    );
    assert!(wta.join(".env").is_file());
    fs::remove_file(wta.join(".env")).unwrap();

    // With only regenerable build caches left, squash-merged close --remove-worktree succeeds; kills M08 & M09
    let expected_tree = git_out(&wta, &["rev-parse", "HEAD^{tree}"]);
    let ok_close = run_gp(
        &repo_a,
        &[
            "close",
            "fix",
            "--repo",
            &path_a,
            "--gate",
            "true",
            "--remove-worktree",
            "--json",
        ],
    );
    assert!(
        ok_close.status.success(),
        "{}",
        String::from_utf8_lossy(&ok_close.stderr)
    );
    let rec: serde_json::Value = serde_json::from_slice(&ok_close.stdout).unwrap();
    assert_eq!(rec["tree_sha"].as_str(), Some(expected_tree.as_str()));
    assert_ne!(rec["tree_sha"], rec["head_sha"]);
    assert_eq!(rec["gate_status"].as_str(), Some("passed"));
    assert!(!wta.exists());
    let open_after: serde_json::Value =
        serde_json::from_slice(&run_gp(&repo_a, &["board", "--repo", &path_a, "--json"]).stdout)
            .unwrap();
    assert_eq!(open_after.as_array().unwrap().len(), 0);
    let all_after: serde_json::Value = serde_json::from_slice(
        &run_gp(&repo_a, &["board", "--repo", &path_a, "--all", "--json"]).stdout,
    )
    .unwrap();
    assert_eq!(all_after[0]["status"].as_str(), Some("closed"));
    // Re-close without --force refused
    assert!(
        !run_gp(&repo_a, &["close", "fix", "--repo", &path_a])
            .status
            .success()
    );

    // Signal 137 & unavailable 127 recorded accurately
    let sig_c = run_gp(
        &repo_b,
        &[
            "close",
            "fix",
            "--repo",
            &path_b,
            "--gate",
            "kill -KILL $$",
            "--force",
            "--json",
        ],
    );
    assert!(sig_c.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&sig_c.stdout).unwrap()["gate_exit"].as_i64(),
        Some(137)
    );
    let unavail = run_gp(
        &repo_b,
        &[
            "close", "fix", "--repo", &path_b, "--gate", "exit 127", "--force", "--json",
        ],
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&unavail.stdout).unwrap()["gate_status"]
            .as_str(),
        Some("unavailable")
    );

    // Kills M10: Tier-0 `discovery` tube refuses BOTH renamed code and untracked code
    let od: serde_json::Value = serde_json::from_slice(
        &run_gp(
            &repo_b,
            &[
                "open",
                "disc",
                "--repo",
                &path_b,
                "--tube",
                "discovery",
                "--json",
            ],
        )
        .stdout,
    )
    .unwrap();
    let wtd = PathBuf::from(od["worktree"].as_str().unwrap());
    fs::create_dir_all(wtd.join("docs")).unwrap();
    git_ok(&wtd, &["mv", "src/lib.rs", "docs/lib.rs"]);
    git_ok(&wtd, &["commit", "-m", "mv"]);
    assert!(
        !run_gp(&repo_b, &["close", "disc", "--repo", &path_b])
            .status
            .success()
    );
    git_ok(&wtd, &["reset", "--hard", "HEAD~1"]);
    fs::write(wtd.join("src/untracked.rs"), "pub fn u() {}\n").unwrap();
    assert!(
        !run_gp(&repo_b, &["close", "disc", "--repo", &path_b])
            .status
            .success()
    );
}

#[test]
fn imbue_exec_in_real_pty_preserves_tty_exit_code_and_relative_paths() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    let (fake_bin, sub) = (tmp.path().join("bin"), tmp.path().join("sub"));
    fs::create_dir_all(&fake_bin).unwrap();
    fs::create_dir_all(&sub).unwrap();
    let fake_claude = fake_bin.join("claude");
    fs::write(
        &fake_claude,
        "#!/usr/bin/env python3\nimport os, sys\n\
         assert os.isatty(0) and os.tcgetpgrp(0) == os.getpgrp()\n\
         bpath = sys.argv[sys.argv.index('--append-system-prompt-file') + 1]\n\
         assert os.path.isabs(bpath) and os.path.isfile(bpath), f'missing {bpath}'\n\
         sys.stdout.write('READY\\n'); sys.stdout.flush()\n\
         line = sys.stdin.readline().strip()\n\
         sys.stdout.write(f'GOT:{line}\\n'); sys.stdout.flush()\n\
         sys.exit(42)\n",
    )
    .unwrap();
    fs::set_permissions(&fake_claude, fs::Permissions::from_mode(0o755)).unwrap();

    // Kills M07 (non-zero exit 42) and Fault 19 (relative --cwd + --bundle-out)
    let driver = r#"
import os, pty, select, sys
gp_bin, parent, state, bin_dir = sys.argv[1:5]
env = os.environ.copy()
env["PATH"] = bin_dir + ":" + env.get("PATH", "")
env["GP_STATE_DIR"] = state
pid, master = pty.fork()
if pid == 0:
    os.chdir(parent)
    os.execvpe(gp_bin, [gp_bin, "imbue", "--harness", "claude", "--workflow", "direct", "--cwd", "sub", "--bundle-out", "b.md"], env)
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
assert not os.WIFSTOPPED(status), f"stopped: {os.WSTOPSIG(status)}"
assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 42, f"status={status} buf={buf!r}"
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
