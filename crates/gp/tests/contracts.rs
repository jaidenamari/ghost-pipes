#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use gp::board::CloseReceipt;
use gp::hygiene::{is_test_path, run_hygiene, scan_unified_diff};
use gp::workflows::{
    CATALOG, Harness, Role, TUBES, WorkflowOpts, compile_bundle, prepare_imbue, recommended_tube,
    resolve_tube_workflows, resolve_workflows,
};
use gp::{EMBEDDED_ASSETS, resolve_gp_home};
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
            "src/WinPtyHost.cs", "src/parser.rs", "migrations/001.sql", "prisma/schema.prisma"
        ]), 0..5),
        extra in prop::collection::vec(prop::sample::select(vec![
            "src/util.rs", "web/App.tsx", "web/theme/tokens.json", "deploy/api.service",
            "app/Dockerfile.prod", "src/ConptyConnection.cpp", "src/core/mod.rs", "migrations/002.sql",
            ".github/workflows/ci.yml"
        ]), 0..4),
    ) {
        let pa: Vec<String> = a.into_iter().map(Into::into).collect();
        let mut pb = pa.clone();
        pb.extend(extra.into_iter().map(Into::into));
        // `direct` stands for an empty shelf, so it is a subset of everything.
        let skills = |p: &[String]| -> BTreeSet<_> {
            let (_, wf) = resolve_tube_workflows(Some(recommended_tube(p)), None, &[], p, false).unwrap();
            wf.into_iter().filter(|w| w != "direct").collect()
        };
        let (ra, rb) = (skills(&pa), skills(&pb));
        prop_assert!(ra.is_subset(&rb), "A={pa:?} ({ra:?}) not subset of B={pb:?} ({rb:?})");
    }
}

#[test]
fn workflows_tubes_roles_floors_and_imbue_contract() {
    assert_eq!(resolve_workflows(&[], &[], false).unwrap(), s(&["direct"]));
    // Kills R1-M01 (theme/), R1-M02 (Dockerfile), R2-M8 (ptyprocess/PtyHost), Fault 10 (CamelCase PTY), Q6e (src/parser.rs)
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
    for pty_p in [
        "src/ConptyConnection.cpp",
        "src/WinPtyHost.cs",
        "src/IPtyForkOptions.ts",
        "src/ptyprocess.py",
    ] {
        assert_eq!(
            resolve_workflows(&[], &s(&[pty_p]), false).unwrap(),
            s(&["real-boundary"]),
            "{pty_p}"
        );
        assert_eq!(recommended_tube(&s(&[pty_p])), "core", "{pty_p}");
    }
    assert_eq!(
        resolve_workflows(&[], &s(&["src/empty.rs", "src/cryptography.rs"]), false).unwrap(),
        s(&["direct"])
    );
    assert_eq!(
        resolve_workflows(&s(&["direct"]), &s(&["web/App.tsx", "Dockerfile"]), true).unwrap(),
        s(&["direct"])
    );
    assert!(resolve_workflows(&s(&["nonexistent"]), &[], false).is_err());

    for (tube, path, want) in [
        ("surgical", "src/util.rs", &["direct"][..]),
        ("surgical", "web/App.tsx", &["ui-validate"]),
        ("ui", "web/App.tsx", &["ui-validate"]),
        (
            "migration",
            "db/1.sql",
            &["real-boundary", "root-and-branch"],
        ),
    ] {
        let (_, wf) = resolve_tube_workflows(Some(tube), None, &[], &s(&[path]), false).unwrap();
        assert_eq!(wf, s(want), "{tube} {path}");
    }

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
    assert_eq!(recommended_tube(&s(&["src/parser.rs"])), "core");
    assert_eq!(
        recommended_tube(&s(&["migrations/001.sql", "web/App.tsx"])),
        "migration"
    );
    assert_eq!(recommended_tube(&s(&["web/App.tsx"])), "ui");
    assert_eq!(recommended_tube(&s(&["src/util.rs"])), "surgical");
    for ci in [
        ".github/workflows/release.yml",
        ".github/actions/sign/action.yml",
        ".gitlab-ci.yml",
        "Jenkinsfile",
        "ci/Jenkinsfile.release",
        ".circleci/config.yml",
        ".buildkite/pipeline.yml",
        "azure-pipelines.yml",
        "bitbucket-pipelines.yml",
        ".travis.yml",
    ] {
        assert_eq!(recommended_tube(&s(&[ci, "web/App.tsx"])), "core", "{ci}");
    }
    let not_ci = s(&[".github/ISSUE_TEMPLATE/bug.md", "docs/workflows/ci.md"]);
    assert_eq!(recommended_tube(&not_ci), "surgical");

    let gp_home = resolve_gp_home();
    for (tube, demanded) in [
        (Some("migration"), true),
        (Some("ui"), false),
        (None, false),
    ] {
        let bundle = compile_bundle(&gp_home, tube, &s(&["direct"])).unwrap();
        assert_eq!(bundle.contains("up -> down -> up"), demanded, "{tube:?}");
    }
    let bundle = compile_bundle(&gp_home, None, &s(&["proptest-praxis"])).unwrap();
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
    let imbue = |h, dir: &Path, task| {
        prepare_imbue(
            &gp_home,
            h,
            &(None, s(&["direct"])),
            dir,
            &wf_opts,
            task,
            Some(&out_b),
        )
        .unwrap()
    };
    let claude = imbue(Harness::Claude, tmp.path(), Some("--danger"));
    assert!(claude.argv.windows(2).any(|w| w == ["--", "--danger"]));
    // Claude variadic `--add-dir` must precede `--append-system-prompt-file` and guard normal tasks with `--`.
    let claude_plain = prepare_imbue(
        &gp_home,
        Harness::Claude,
        &(None, s(&["direct"])),
        tmp.path(),
        &WorkflowOpts::default(),
        Some("Fix billing"),
        Some(&out_b),
    )
    .unwrap();
    let add_dir_pos = claude_plain
        .argv
        .iter()
        .position(|a| a == "--add-dir")
        .unwrap();
    let prompt_file_pos = claude_plain
        .argv
        .iter()
        .position(|a| a == "--append-system-prompt-file")
        .unwrap();
    assert!(add_dir_pos < prompt_file_pos);
    assert!(
        claude_plain
            .argv
            .windows(2)
            .any(|w| w == ["--", "Fix billing"])
    );
    let omp = imbue(Harness::Omp, tmp.path(), Some("-task"));
    assert!(omp.argv.windows(2).any(|w| w == ["--", "-task"]));
    assert!(
        omp.argv
            .windows(2)
            .any(|w| w[0] == "--cwd" && Path::new(&w[1]).is_absolute())
    );
    assert!(omp.argv.windows(2).any(|w| w == ["--thinking", "high"]));
    let codex = imbue(Harness::Codex, tmp.path(), Some("go"));
    assert!(
        codex
            .argv
            .windows(2)
            .any(|w| w == ["-c", "model_reasoning_effort=\"high\""])
    );

    // Agy pre-trusts resolved canonical cwd via --add-dir without duplicating skills dir
    let (work_real, work_link) = (tmp.path().join("work-real"), tmp.path().join("work-link"));
    fs::create_dir_all(&work_real).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&work_real, &work_link).unwrap();
    let cwd_in = if work_link.exists() {
        &work_link
    } else {
        &work_real
    };
    let canon = |p: &Path| fs::canonicalize(p).unwrap().display().to_string();
    let add_dirs = |p: &gp::workflows::ImbuePlan| -> Vec<String> {
        p.argv
            .windows(2)
            .filter(|w| w[0] == "--add-dir")
            .map(|w| w[1].clone())
            .collect()
    };
    let (cwork, cskills) = (canon(&work_real), canon(&gp_home.join("skills")));
    let agy = imbue(Harness::Agy, cwd_in, Some("go"));
    assert_eq!(add_dirs(&agy), vec![cwork, cskills.clone()]);
    let agy_same = imbue(Harness::Agy, &gp_home.join("skills"), None);
    assert_eq!(add_dirs(&agy_same), vec![cskills]);
}

#[test]
fn hygiene_diff_config_renames_and_language_comments() {
    let bare = concat!("// TO", "DO: fix");
    let tracked = concat!("// TO", "DO(#42): ok");
    // Kills R2-M7 (single-char lifetime 'a with apostrophe in comment) & Fault 09 (-- in .sh vs .sql)
    let short_lt = concat!(
        "fn f<'a>(x: &'a str) -> &'a str { x } // TO",
        "DO: don't skip"
    );
    let html_todo = concat!("<!-- TO", "DO: html -->");
    let sh_flag = concat!("if rg --word-regexp TO", "DO src; then exit 1; fi");
    let sql_todo = concat!("SELECT 1 -- TO", "DO: index");
    // TS/Angular non-comment syntax must not false-positive, while closing-line comments and JSDoc still fail.
    let ts_tpl_url = concat!("const u = `https://example.com/TO", "DO`;");
    let ts_tpl_close = concat!("  `; // TO", "DO: after template");
    let ts_jsdoc = concat!("  * TO", "DO: jsdoc");
    let ng_directive = concat!("<div *ngIf=\"status === 'TO", "DO'\" #TO", "DO></div>");
    let diff = format!(
        "+++ b/src/a.rs\n+{bare}\n+{tracked}\n+{short_lt}\n+++ b/web/a.html\n+{html_todo}\n+{ng_directive}\n\
         +++ b/web/a.ts\n+{ts_tpl_url}\n+{ts_tpl_close}\n+{ts_jsdoc}\n\
         +++ b/scripts/no.sh\n+{sh_flag}\n+++ b/db/q.sql\n+{sql_todo}\n+++ b/docs/a.md\n+{bare}\n"
    );
    let mut findings = Vec::new();
    scan_unified_diff(&diff, &mut findings);
    assert_eq!(findings.len(), 6, "{findings:?}");
    assert!(
        is_test_path("tests/a.rs")
            && is_test_path("src/x_test.go")
            && is_test_path("web/app.spec.ts")
    );
    assert!(
        !is_test_path("src/inspect.rs")
            && !is_test_path("src/latest.rs")
            && !is_test_path("specs/design.md")
    );

    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("app");
    init_repo(&repo, "pub fn a() {}\n");

    // Invalid --base errors; missing CLAUDE.md fails unless explicitly gitignored; untracked .rs fails; git rm old.orig passes
    assert!(run_hygiene(&repo, Some("HEAD~99"), false).is_err());
    fs::remove_file(repo.join("CLAUDE.md")).unwrap();
    assert!(!run_hygiene(&repo, None, false).unwrap().ok);
    git_ok(&repo, &["rm", "-q", "CLAUDE.md"]);
    fs::write(repo.join(".gitignore"), "CLAUDE.md\n").unwrap();
    fs::write(repo.join("CLAUDE.md"), "# local override\n").unwrap();
    assert!(run_hygiene(&repo, None, false).unwrap().ok);
    fs::remove_file(repo.join(".gitignore")).unwrap();
    fs::write(repo.join("CLAUDE.md"), "@AGENTS.md\n").unwrap();
    git_ok(&repo, &["add", "CLAUDE.md"]);

    fs::write(repo.join("src/new.rs"), format!("{bare}\n")).unwrap();
    assert!(!run_hygiene(&repo, None, false).unwrap().ok);
    fs::remove_file(repo.join("src/new.rs")).unwrap();

    fs::write(repo.join("old.orig"), "x\n").unwrap();
    git_ok(&repo, &["add", "old.orig"]);
    git_ok(&repo, &["commit", "-m", "legacy orig"]);
    git_ok(&repo, &["rm", "old.orig"]);
    git_ok(&repo, &["commit", "-m", "delete orig"]);
    assert!(run_hygiene(&repo, Some("HEAD~1"), false).unwrap().ok);

    // Fault 07 (pure rename of old marker passes) & Fault 03 (immune to mnemonicPrefix/noprefix/external)
    fs::write(repo.join("src/legacy.rs"), format!("{bare}\n")).unwrap();
    git_ok(&repo, &["add", "src/legacy.rs"]);
    git_ok(&repo, &["commit", "-m", "legacy todo"]);
    fs::create_dir_all(repo.join("src/old")).unwrap();
    git_ok(&repo, &["mv", "src/legacy.rs", "src/old/legacy.rs"]);
    git_ok(&repo, &["commit", "-m", "pure mv"]);
    assert!(run_hygiene(&repo, Some("HEAD~1"), false).unwrap().ok);

    git_ok(&repo, &["config", "diff.mnemonicPrefix", "true"]);
    git_ok(&repo, &["config", "diff.noprefix", "true"]);
    git_ok(&repo, &["config", "diff.external", "true"]);
    fs::write(
        repo.join("src/lib.rs"),
        format!("pub fn a() {{}}\n{bare}\n"),
    )
    .unwrap();
    git_ok(&repo, &["commit", "-am", "add todo"]);
    assert!(!run_hygiene(&repo, Some("HEAD~1"), false).unwrap().ok);
}

#[test]
fn switchboard_worktree_hygiene_exit_lock_trash_and_bare_layout() {
    let tmp = TempDir::new().unwrap();
    let (repo_a, repo_b, state) = (
        tmp.path().join("team-a/app"),
        tmp.path().join("team-b/app"),
        tmp.path().join("state"),
    );
    init_repo(&repo_a, "pub fn a() {}\n");
    init_repo(&repo_b, "pub fn b() {}\n");

    let gp_bin = env!("CARGO_BIN_EXE_gp");
    let run_gp = |cwd: &Path, args: &[&str]| {
        Command::new(gp_bin)
            .current_dir(cwd)
            .args(args)
            .env("GP_STATE_DIR", &state)
            .output()
            .unwrap()
    };
    let (path_a, path_b) = (repo_a.display().to_string(), repo_b.display().to_string());

    // Same-name repos isolated; Fault 02: worktree lane marker+.orig refused, clean lane passes despite dirty main
    let oa: serde_json::Value = serde_json::from_slice(
        &run_gp(
            &repo_a,
            &[
                "open", "bad", "--repo", &path_a, "--tube", "surgical", "--json",
            ],
        )
        .stdout,
    )
    .unwrap();
    let ob: serde_json::Value = serde_json::from_slice(
        &run_gp(
            &repo_b,
            &[
                "open", "bad", "--repo", &path_b, "--tube", "surgical", "--json",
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
    fs::write(wta.join("src/todo.rs"), concat!("// TO", "DO: bad\n")).unwrap();
    fs::write(wta.join("src/todo.rs.orig"), "x\n").unwrap();
    git_ok(&wta, &["add", "."]);
    git_ok(&wta, &["commit", "-m", "bad commit"]);
    assert!(
        !run_gp(&repo_a, &["close", "bad", "--repo", &path_a])
            .status
            .success()
    );

    fs::write(repo_a.join("README.md.orig"), "main stray\n").unwrap();
    let og: serde_json::Value = serde_json::from_slice(
        &run_gp(
            &repo_a,
            &[
                "open", "good", "--repo", &path_a, "--tube", "surgical", "--json",
            ],
        )
        .stdout,
    )
    .unwrap();
    let wtg = PathBuf::from(og["worktree"].as_str().unwrap());
    fs::write(wtg.join("src/ok.rs"), "pub fn ok() {}\n").unwrap();
    git_ok(&wtg, &["add", "src/ok.rs"]);
    git_ok(&wtg, &["commit", "-m", "ok"]);
    // Kills R2-M1: unmerged commit ahead of main refuses --remove-worktree
    assert!(
        !run_gp(&wtg, &["close", "good", "--remove-worktree"])
            .status
            .success()
    );

    // Fault 01 (build/docker/.env & dist/.env), Fault 06 (skip-worktree), Fault 05 (post-gate edit), R2-M2 (force dirty tree_sha)
    fs::create_dir_all(wtg.join("build/docker")).unwrap();
    fs::write(
        wtg.join(".gitignore"),
        ".env\ndist/\ntarget/\nnode_modules/\n",
    )
    .unwrap();
    fs::write(wtg.join("build/docker/Dockerfile"), "FROM scratch\n").unwrap();
    git_ok(&wtg, &["add", "."]);
    git_ok(&wtg, &["commit", "-m", "build dir"]);
    git_ok(&repo_a, &["merge", "--squash", "gp/good"]);
    git_ok(&repo_a, &["commit", "-m", "squash good"]);
    fs::remove_file(repo_a.join("README.md.orig")).unwrap();

    fs::create_dir_all(wtg.join("target/debug")).unwrap();
    fs::write(wtg.join("target/debug/app"), "bin\n").unwrap();
    fs::write(wtg.join("build/docker/.env"), "K=1\n").unwrap();
    fs::create_dir_all(wtg.join("dist/nested")).unwrap();
    fs::write(wtg.join("dist/.env"), "D=1\n").unwrap();
    fs::write(wtg.join("dist/nested/plan.local.md"), "plan\n").unwrap();
    let r_env = run_gp(&wtg, &["close", "good", "--remove-worktree"]);
    let env_err = String::from_utf8_lossy(&r_env.stderr);
    assert!(
        !r_env.status.success()
            && env_err.contains("build/docker/.env")
            && env_err.contains("dist/.env")
            && env_err.contains("dist/nested/plan.local.md"),
        "expected exact ignored paths, got: {env_err}"
    );
    assert!(wtg.join("build/docker/.env").is_file() && wtg.join("dist/.env").is_file());
    fs::remove_file(wtg.join("build/docker/.env")).unwrap();
    fs::remove_dir_all(wtg.join("dist")).unwrap();

    git_ok(&wtg, &["update-index", "--skip-worktree", "src/ok.rs"]);
    fs::write(wtg.join("src/ok.rs"), "pub fn ok() { /* local */ }\n").unwrap();
    assert!(
        !run_gp(&wtg, &["close", "good", "--remove-worktree"])
            .status
            .success()
    );
    git_ok(&wtg, &["update-index", "--no-skip-worktree", "src/ok.rs"]);
    git_ok(&wtg, &["checkout", "--", "src/ok.rs"]);

    // Fault 05: gate mutates file -> refused without --force
    assert!(
        !run_gp(&wtg, &["close", "good", "--gate", "echo x >> src/ok.rs"])
            .status
            .success()
    );
    git_ok(&wtg, &["checkout", "--", "src/ok.rs"]);

    // Clean close + trash move + gp trash list/empty (kills R1-M08/M09)
    let expected_tree = git_out(&wtg, &["rev-parse", "HEAD^{tree}"]);
    let ok_close = run_gp(
        &repo_a,
        &[
            "close",
            "good",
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
    assert!(!wtg.exists());
    assert!(PathBuf::from(rec["trashed_to"].as_str().unwrap()).is_dir());
    let tl: serde_json::Value =
        serde_json::from_slice(&run_gp(&repo_a, &["trash", "list", "--json"]).stdout).unwrap();
    assert_eq!(tl.as_array().unwrap().len(), 1);
    let te: serde_json::Value =
        serde_json::from_slice(&run_gp(&repo_a, &["trash", "empty", "--json"]).stdout).unwrap();
    assert_eq!(te["removed"].as_u64(), Some(1));

    // Kills R2-M2 (force dirty tree_sha != HEAD^{tree}), R2-M3 (exit 126 -> unavailable), R2-M4 (signal -> failed + 137)
    fs::write(wtb.join("src/b.rs"), "pub fn dirty() {}\n").unwrap();
    let head_tree_b = git_out(&wtb, &["rev-parse", "HEAD^{tree}"]);
    let c126: serde_json::Value = serde_json::from_slice(
        &run_gp(
            &repo_b,
            &[
                "close", "bad", "--repo", &path_b, "--gate", "exit 126", "--force", "--json",
            ],
        )
        .stdout,
    )
    .unwrap();
    assert_eq!(c126["dirty"].as_bool(), Some(true));
    assert_ne!(c126["tree_sha"].as_str(), Some(head_tree_b.as_str()));
    assert_eq!(c126["gate_status"].as_str(), Some("unavailable"));
    let csig: serde_json::Value = serde_json::from_slice(
        &run_gp(
            &repo_b,
            &[
                "close",
                "bad",
                "--repo",
                &path_b,
                "--gate",
                "kill -KILL $$",
                "--force",
                "--json",
            ],
        )
        .stdout,
    )
    .unwrap();
    assert_eq!(csig["gate_status"].as_str(), Some("failed"));
    assert_eq!(csig["gate_exit"].as_i64(), Some(137));

    // Kills R1-M10 (discovery read-only) & Q1 (cannot launder open tube without --force)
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
    assert!(
        !run_gp(
            &repo_b,
            &["open", "disc", "--repo", &path_b, "--tube", "surgical"]
        )
        .status
        .success()
    );
    fs::create_dir_all(wtd.join("docs")).unwrap();
    git_ok(&wtd, &["mv", "src/lib.rs", "docs/lib.rs"]);
    git_ok(&wtd, &["commit", "-m", "mv"]);
    assert!(
        !run_gp(&repo_b, &["close", "disc", "--repo", &path_b])
            .status
            .success()
    );

    // Fault 08: bare repo (proj/.git) + worktree (proj/main) hygiene & in-place close succeed
    let bare_proj = tmp.path().join("proj");
    fs::create_dir_all(&bare_proj).unwrap();
    git_ok(
        &bare_proj,
        &[
            "clone",
            "--bare",
            &path_b,
            &bare_proj.join(".git").display().to_string(),
        ],
    );
    git_ok(
        &bare_proj.join(".git"),
        &[
            "worktree",
            "add",
            &bare_proj.join("main").display().to_string(),
            "main",
        ],
    );
    let bm = bare_proj.join("main");
    assert!(run_gp(&bm, &["hygiene"]).status.success());
    assert!(
        run_gp(&bm, &["open", "ip", "--in-place", "--tube", "surgical"])
            .status
            .success()
    );
    assert!(
        !run_gp(&bm, &["close", "ip", "--in-place", "--remove-worktree"])
            .status
            .success()
    );
    assert!(
        !run_gp(&repo_b, &["close", "disc", "--repo", &path_b, "--in-place"])
            .status
            .success()
    );
    assert!(
        run_gp(&bm, &["close", "ip", "--in-place", "--gate", "true"])
            .status
            .success()
    );
}

#[test]
fn release_valve_ratchets_on_diff_and_fails_closed() {
    let tmp = TempDir::new().unwrap();
    let (repo, state) = (tmp.path().join("app"), tmp.path().join("state"));
    init_repo(&repo, "pub fn a() {}\n");
    let run_gp = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_gp"))
            .current_dir(&repo)
            .args(args)
            .env("GP_STATE_DIR", &state)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "gp {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    let board = |lane: &str| -> serde_json::Value {
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(&run_gp(&["board", "--all", "--json"])).unwrap();
        rows.into_iter().find(|r| r["lane"] == lane).unwrap()
    };

    let wide: Vec<String> = (0..9).map(|i| format!("src/w{i}.rs")).collect();
    let wide: Vec<(&str, usize)> = wide.iter().map(|p| (p.as_str(), 1)).collect();
    let small: &[(&str, usize)] = &[("src/util.rs", 1)];
    let pass: &[&str] = &["--gate", "true"];
    let forced: &[&str] = &["--gate", "true", "--force"];
    let red: &[&str] = &["--gate", "false", "--force"];
    let committing_gate: &[&str] = &[
        "--gate",
        "echo x > src/late.rs && git add -A && git commit -qm late",
        "--force",
    ];
    // (lane, declared tube, (path, added lines; 0 = binary blob), close flags, effective_tube, release_valve)
    #[rustfmt::skip]
    #[allow(clippy::type_complexity)]
    let cases: &[(&str, &str, &[(&str, usize)], &[&str], &str, &str)] = &[
        ("at-line-cap", "surgical", &[("src/util.rs", 250)], pass, "surgical", "auto-pr"),
        ("over-line-cap", "surgical", &[("tests/util.rs", 251)], pass, "surgical", "human-review"),
        ("at-file-cap", "surgical", &wide[..8], pass, "surgical", "auto-pr"),
        ("over-file-cap", "surgical", &wide, pass, "surgical", "human-review"),
        ("to-ui", "surgical", &[("web/App.tsx", 1)], pass, "ui", "human-review"),
        ("to-migration", "surgical", &[("migrations/001.sql", 1)], pass, "migration", "human-review"),
        ("to-core", "surgical", &[("src/auth/token.rs", 1)], pass, "core", "human-review"),
        ("to-ci", "surgical", &[(".github/workflows/ci.yml", 1)], pass, "core", "human-review"),
        ("binary", "surgical", &[("assets/logo.png", 0)], pass, "surgical", "human-review"),
        ("docs-binary", "design", &[("docs/api.png", 0)], &[], "design", "read-only"),
        ("never-lowered", "core", small, pass, "core", "human-review"),
        ("no-gate", "surgical", small, &[], "surgical", "hold"),
        ("red-gate", "surgical", small, red, "surgical", "hold"),
        ("gate-commits", "surgical", small, committing_gate, "surgical", "hold"),
        ("dirty", "surgical", small, forced, "surgical", "hold"),
        ("unhygienic", "surgical", &[("src/util.orig", 1)], forced, "surgical", "hold"),
        ("docs-only", "design", &[("docs/api.html", 1)], &[], "design", "read-only"),
        ("docs-red-gate", "design", &[("docs/api.md", 1)], red, "design", "hold"),
        ("docs-leak", "design", small, forced, "surgical", "hold"),
    ];
    for (lane, tube, files, flags, effective, valve) in cases {
        let open: serde_json::Value =
            serde_json::from_str(&run_gp(&["open", lane, "--tube", tube, "--json"])).unwrap();
        let wt = PathBuf::from(open["worktree"].as_str().unwrap());
        for (path, lines) in *files {
            let p = wt.join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            let body = if *lines == 0 {
                "\0".into()
            } else {
                "x\n".repeat(*lines)
            };
            fs::write(p, body).unwrap();
        }
        if *lane != "dirty" {
            git_ok(&wt, &["add", "."]);
            git_ok(&wt, &["commit", "-qm", lane]);
        }
        let out = run_gp(&[&["close", lane], *flags].concat());
        assert!(
            out.contains(&format!(
                "effective_tube={effective}  release_valve={valve}"
            )),
            "{lane}: {out}"
        );
        let repo_board = fs::read_dir(state.join("board")).unwrap().next().unwrap();
        let receipt = repo_board.unwrap().path().join(lane).join("receipt.json");
        let mut receipt: serde_json::Value =
            serde_json::from_slice(&fs::read(receipt).unwrap()).unwrap();
        for v in [&receipt, &board(lane)] {
            assert_eq!(v["effective_tube"], *effective, "{lane}");
            assert_eq!(v["release_valve"], *valve, "{lane}");
        }
        // A commit made after close was never judged, so the board must drop the verdict.
        if *lane == "at-line-cap" {
            git_ok(&wt, &["commit", "-qm", "unjudged", "--allow-empty"]);
            assert!(board(lane)["release_valve"].is_null());
        }
        // Receipts lacking these fields must stay readable.
        for field in ["binary_files", "effective_tube", "release_valve"] {
            receipt.as_object_mut().unwrap().remove(field).unwrap();
        }
        let old: CloseReceipt = serde_json::from_value(receipt).unwrap();
        assert!(old.release.is_none());
    }
}

fn gp(repo: &Path, args: &[&str]) -> Result<String, String> {
    let o = Command::new(env!("CARGO_BIN_EXE_gp"))
        .current_dir(repo)
        .args(args)
        .env("GP_STATE_DIR", repo.with_file_name("state"))
        .output()
        .unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    if o.status.success() {
        Ok(text(&o.stdout))
    } else {
        Err(text(&o.stderr))
    }
}

fn gp_json(repo: &Path, args: &[&str]) -> serde_json::Value {
    let out = gp(repo, &[args, &["--json"]].concat()).unwrap();
    serde_json::from_str(&out).unwrap()
}

fn commit_file(dir: &Path, path: &str, body: &str) -> String {
    let p = dir.join(path);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
    git_ok(dir, &["add", "-A", "-f"]);
    git_ok(dir, &["commit", "-qm", path]);
    git_out(dir, &["rev-parse", "HEAD"])
}

#[test]
fn stacked_base_excludes_parent_commits_from_every_measurement() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("app");
    init_repo(&repo, "pub fn a() {}\n");
    git_ok(&repo, &["checkout", "-qb", "parent"]);
    // Counted against the child, this commit would both fail hygiene and raise the tube to core.
    let bare = concat!("// TO", "DO: parent debt\n");
    let parent = commit_file(&repo, "src/auth/token.rs", bare);
    git_ok(&repo, &["checkout", "-q", "main"]);

    let err = gp(&repo, &["open", "child", "--base", "nope"]).unwrap_err();
    assert!(err.contains("invalid --base 'nope'"), "{err}");
    let open = &["open", "child", "--tube", "surgical", "--base", "parent"];
    let lane = gp_json(&repo, open);
    let wt = PathBuf::from(lane["worktree"].as_str().unwrap());
    assert_eq!(lane["base_sha"], *parent);
    assert_eq!(git_out(&wt, &["rev-parse", "HEAD"]), parent);
    commit_file(&wt, "src/util.rs", "pub fn u() {}\n");

    let hygiene = gp_json(&wt, &["hygiene", "--base", &parent]);
    let board = gp_json(&repo, &["board"]);
    let receipt = gp_json(&repo, &["close", "child", "--gate", "true"]);
    for v in [&hygiene, &board[0], &receipt] {
        assert_eq!(v["files_changed"], 1);
        assert_eq!(v["src_added"], 1);
    }
    assert_eq!(receipt["effective_tube"], "surgical");
    assert_eq!(receipt["release_valve"], "auto-pr");

    // An open lane never drops a conflicting `--base`; a base the branch lacks creates nothing.
    gp(&repo, &["open", "moved", "--base", "parent"]).unwrap();
    let rebase = ["open", "moved", "--base", "main"];
    let err = gp(&repo, &rebase).unwrap_err();
    assert!(err.contains("already open"), "{err}");
    let forced = gp_json(&repo, &[&rebase[..], &["--force"]].concat());
    assert_eq!(forced["base_sha"], *git_out(&repo, &["rev-parse", "main"]));
    git_ok(&repo, &["branch", "behind", "main"]);
    let open = &["open", "late", "--branch", "behind", "--base", "parent"];
    let err = gp(&repo, open).unwrap_err();
    assert!(err.contains("not an ancestor"), "{err}");
    assert!(!wt.with_file_name("late").exists());

    // A refused `open` leaves no branch or worktree behind.
    gp(&repo, &["open", "pilot", "--in-place"]).unwrap();
    let err = gp(&repo, &["open", "pilot"]).unwrap_err();
    assert!(err.contains("already open"), "{err}");
    assert_eq!(git_out(&repo, &["branch", "--list", "gp/pilot"]), "");
    assert!(!wt.with_file_name("pilot").exists());
}

#[test]
fn surface_shows_verified_lane_as_one_unstaged_review() {
    use std::os::unix::fs::PermissionsExt;

    let modes: [(&str, &[&str]); 3] = [
        ("detached", &["--surface"]),
        ("trashed", &["--surface", "--remove-worktree"]),
        ("inplace", &["--in-place"]),
    ];
    for (lane, flags) in modes {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("app");
        init_repo(&repo, "pub fn a() {}\n");
        fs::write(repo.join(".gitignore"), "*.gen\n").unwrap();
        fs::write(repo.join("gone.txt"), "gone\n").unwrap();
        let base = commit_file(&repo, "old.txt", &"same\n".repeat(20));
        let in_place = lane == "inplace";
        let branch = format!("gp/{lane}");
        if in_place {
            git_ok(&repo, &["checkout", "-qb", &branch]);
        }
        let open: &[&str] = if in_place { &["--in-place"] } else { &[] };
        let opened = gp_json(&repo, &[&["open", lane], open].concat());
        let wt = PathBuf::from(opened["worktree"].as_str().unwrap());

        // A rename, a tracked-but-ignored file, and a pathspec-magic name each defeat a naive `add -N`.
        fs::write(wt.join("src/lib.rs"), "pub fn b() {}\n").unwrap();
        fs::write(wt.join("run.sh"), "#!/bin/sh\n").unwrap();
        fs::set_permissions(wt.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(wt.join(":(glob)[x]"), "odd\n").unwrap();
        fs::write(wt.join("forced.gen"), "kept\n").unwrap();
        git_ok(&wt, &["rm", "-q", "gone.txt"]);
        git_ok(&wt, &["mv", "old.txt", "new.txt"]);
        let verified = commit_file(&wt, "src/new.rs", "pub fn n() {}\n");

        let pin = format!("refs/gp/verified/{lane}");
        let close = [&["close", lane, "--gate", "true"], flags].concat();
        if !in_place {
            // This hook fails only after the primary tree has switched, which must still roll back.
            let hook = repo.join(".git/hooks/post-checkout");
            fs::create_dir_all(hook.parent().unwrap()).unwrap();
            fs::write(&hook, "#!/bin/sh\ntest -f .git\n").unwrap();
            fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
            let err = gp(&repo, &close).unwrap_err();
            assert!(err.contains("rolled back"), "{err}");
            for (tree, on) in [(&repo, "main"), (&wt, &branch)] {
                assert_eq!(git_out(tree, &["branch", "--show-current"]), on);
                assert_eq!(git_out(tree, &["status", "--porcelain"]), "");
            }
            assert_eq!(git_out(&repo, &["for-each-ref", &pin]), "");
            assert_eq!(gp_json(&repo, &["board"])[0]["status"], "open");
            fs::remove_file(&hook).unwrap();
        }
        let receipt = gp_json(&repo, &close);
        let mut surface = receipt["surface"].clone();
        if in_place {
            // The lane's tip is its branch, wherever the primary tree has moved since.
            git_ok(&repo, &["checkout", "-q", "main"]);
            surface = gp_json(&repo, &["surface", lane]);
        }
        assert_eq!(surface["files_changed"], 8, "{lane}");

        assert_eq!(git_out(&repo, &["branch", "--show-current"]), branch);
        assert_eq!(git_out(&repo, &["rev-parse", "HEAD"]), base);
        assert_eq!(git_out(&repo, &["rev-parse", &pin]), verified);
        assert_eq!(git_out(&repo, &["diff", "--cached", "--name-only"]), "");
        let review = git_out(&repo, &["diff", "--no-renames", "--name-status"]);
        assert_eq!(
            review.split_whitespace().collect::<Vec<_>>().join(" "),
            "A :(glob)[x] A forced.gen D gone.txt A new.txt D old.txt A run.sh M src/lib.rs A src/new.rs",
            "{lane}"
        );
        let summary = git_out(&repo, &["diff", "--summary"]);
        assert!(summary.contains("create mode 100755 run.sh"), "{summary}");

        assert_eq!(wt.exists(), lane != "trashed");
        if lane == "detached" {
            assert_eq!(git_out(&wt, &["rev-parse", "HEAD"]), verified);
        }
        let board = fs::read_dir(repo.with_file_name("state").join("board"));
        let ldir = board.unwrap().next().unwrap().unwrap().path().join(lane);
        let mut rec: serde_json::Value =
            serde_json::from_slice(&fs::read(ldir.join("lane.json")).unwrap()).unwrap();
        assert_eq!(rec["surfaced"]["verified_ref"], *pin);
        assert_eq!(rec["surfaced"]["verified_sha"], *verified);
        assert_eq!(rec["trashed_to"], receipt["trashed_to"]);

        // Losing the record to an unknown key would let this repin the ref to the bare base.
        rec["unknown_key"] = serde_json::json!({"nested": 1});
        fs::write(ldir.join("lane.json"), rec.to_string()).unwrap();
        let err = gp(&repo, &["surface", lane, "--force"]).unwrap_err();
        assert!(err.contains("already surfaced"), "{err}");
        assert_eq!(git_out(&repo, &["rev-parse", &pin]), verified);
        let row = &gp_json(&repo, &["board", "--all"])[0];
        for key in ["head_sha", "files_changed", "src_added", "release_valve"] {
            assert_eq!(row[key], receipt[key], "{lane} {key}");
        }
        if in_place {
            git_ok(&repo, &["reset", "-q", "--hard", &pin]);
            gp(&repo, &["surface", lane]).unwrap();
            assert_eq!(git_out(&repo, &["rev-parse", "HEAD"]), base);
        }

        // Committing the review reproduces the verified tree; surfacing again must not discard that commit.
        git_ok(&repo, &["commit", "-qam", "reviewed"]);
        git_ok(&repo, &["diff", "--quiet", &pin, "HEAD"]);
        if !in_place {
            let err = gp(&repo, &["surface", lane, "--force"]).unwrap_err();
            assert!(err.contains("not the lane's commit"), "{err}");
        }
        if lane == "detached" {
            git_ok(&repo, &["checkout", "-q", "main"]);
            fs::write(wt.join("wip.txt"), "wip\n").unwrap();
            let err = gp(&repo, &["open", lane]).unwrap_err();
            assert!(err.contains("uncommitted changes (wip.txt)"), "{err}");
            fs::remove_file(wt.join("wip.txt")).unwrap();
            gp(&repo, &["open", lane]).unwrap();
            assert_eq!(git_out(&wt, &["branch", "--show-current"]), branch);
        }
    }
}

#[test]
fn surface_refusals_leave_both_worktrees_and_refs_untouched() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("app");
    init_repo(&repo, "pub fn a() {}\n");
    commit_file(&repo, ".gitignore", "*.env\n");
    let opened = gp_json(&repo, &["open", "lane"]);
    let wt = PathBuf::from(opened["worktree"].as_str().unwrap());
    commit_file(&wt, "prod.env", "LANE=1\n");

    let snapshot = || {
        [&repo, &wt].map(|d| {
            let refs = git_out(d, &["for-each-ref"]);
            let head = git_out(d, &["rev-parse", "--abbrev-ref", "HEAD"]);
            (refs, head, git_out(d, &["status", "--porcelain", "-uall"]))
        })
    };
    let refuses = |args: &[&str], why: &str| {
        let before = snapshot();
        let err = gp(&repo, args).unwrap_err();
        assert!(err.contains(why), "{args:?}: {err}");
        assert_eq!(snapshot(), before, "{args:?}");
    };
    let (surface, forced) = (["surface", "lane"], ["surface", "lane", "--force"]);
    let close_surface = ["close", "lane", "--gate", "true", "--surface"];
    let remove = [&forced[..], &["--remove-worktree"]].concat();

    refuses(&surface, "lane 'lane' is open");
    for path in ["stray.txt", "src/lib.rs"] {
        fs::write(repo.join(path), "human\n").unwrap();
        refuses(&close_surface, "primary working tree");
        refuses(&forced, "primary working tree");
        assert_eq!(fs::read_to_string(repo.join(path)).unwrap(), "human\n");
        git_ok(&repo, &["stash", "-qu"]);
        git_ok(&repo, &["stash", "drop", "-q"]);
    }
    // Git status calls this tree clean, yet a plain checkout would replace the ignored file.
    fs::write(repo.join("prod.env"), "HUMAN=1\n").unwrap();
    refuses(&close_surface, "overwrite ignored file");
    let kept = fs::read_to_string(repo.join("prod.env")).unwrap();
    assert_eq!(kept, "HUMAN=1\n");
    fs::remove_file(repo.join("prod.env")).unwrap();
    fs::create_dir(repo.join("prod.env")).unwrap();
    fs::write(repo.join("prod.env/key"), "HUMAN=1\n").unwrap();
    refuses(&close_surface, "prod.env/key");
    fs::remove_dir_all(repo.join("prod.env")).unwrap();

    // Here the checkout itself fails, after the lane worktree has already let go of the branch.
    fs::write(repo.join(".git/index.lock"), "").unwrap();
    refuses(&close_surface, "rolled back");
    fs::remove_file(repo.join(".git/index.lock")).unwrap();
    let wt_s = wt.to_str().unwrap();
    git_ok(&repo, &["worktree", "lock", wt_s]);
    refuses(&close_surface, "is locked");
    let discard = ["--remove-worktree", "--discard-worktree", "--force"];
    refuses(&[&["close", "lane"], &discard[..]].concat(), "is locked");
    git_ok(&repo, &["worktree", "unlock", wt_s]);

    let red = ["close", "lane", "--gate", "false", "--force"];
    refuses(
        &[&red[..], &["--surface"]].concat(),
        "refuses a failed gate",
    );
    assert_eq!(gp_json(&repo, &["board"])[0]["status"], "open");
    gp(&repo, &red).unwrap();
    refuses(&surface, "gate failed");

    // Cleaning the tree afterwards does not launder a receipt that was closed dirty.
    fs::write(wt.join("prod.env"), "EDITED=1\n").unwrap();
    gp(&repo, &["close", "lane", "--force"]).unwrap();
    git_ok(&wt, &["checkout", "-q", "--", "."]);
    refuses(&surface, "uncommitted files");
    gp(&repo, &["close", "lane", "--force"]).unwrap();

    let gone = wt.with_file_name("gone");
    fs::rename(&wt, &gone).unwrap();
    let err = gp(&repo, &forced).unwrap_err();
    assert!(err.contains("missing on disk"), "{err}");
    fs::rename(&gone, &wt).unwrap();

    fs::write(wt.join("late.txt"), "late\n").unwrap();
    refuses(&forced, "lane worktree");
    commit_file(&wt, "late.txt", "late\n");
    refuses(&surface, "after it closed");
    fs::write(wt.join("local.env"), "K=1\n").unwrap();
    refuses(&remove, "local.env");
    fs::remove_file(wt.join("local.env")).unwrap();

    let tip = git_out(&wt, &["rev-parse", "HEAD"]);
    fs::create_dir(wt.join("sub")).unwrap();
    let link = format!("160000,{tip},sub");
    git_ok(&wt, &["update-index", "--add", "--cacheinfo", &link]);
    git_ok(&wt, &["commit", "-qm", "sub"]);
    refuses(&forced, "sub is a submodule");
    // Off its base, a lane would show that base's own commits as reversions.
    git_ok(&wt, &["reset", "-q", "--hard", &format!("{tip}~3")]);
    git_ok(&wt, &["commit", "-qm", "sibling", "--allow-empty"]);
    refuses(&forced, "not an ancestor");
    refuses(&["close", "lane", "--force"], "not an ancestor");
    git_ok(&wt, &["reset", "-q", "--hard", &tip]);

    gp(&repo, &remove).unwrap();
    assert!(!wt.exists());
}

#[test]
fn embedded_assets_cold_start_and_doctor_contract() {
    use std::os::unix::fs::PermissionsExt;

    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                out.push(
                    p.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let mut on_disk = Vec::new();
    for sub in ["baseline", "templates", "skills"] {
        walk(repo_root, &repo_root.join(sub), &mut on_disk);
    }
    on_disk.sort();
    let mut embedded: Vec<String> = EMBEDDED_ASSETS.iter().map(|(p, _)| (*p).into()).collect();
    embedded.sort();
    assert_eq!(embedded, on_disk, "EMBEDDED_ASSETS drifted from repo shelf");
    let mut catalog: Vec<String> = CATALOG
        .iter()
        .filter(|(n, _)| *n != "direct")
        .map(|(n, _)| format!("skills/{n}/SKILL.md"))
        .collect();
    catalog.sort();
    embedded.retain(|p| p.ends_with("/SKILL.md"));
    assert_eq!(catalog, embedded, "every embedded skill must be selectable");

    // Cold-start with empty HOME + XDG_DATA_HOME and no GP_HOME must materialize all skills on disk.
    let tmp = TempDir::new().unwrap();
    let (home, xdg, state, fake_bin) = (
        tmp.path().join("home"),
        tmp.path().join("xdg"),
        tmp.path().join("state"),
        tmp.path().join("bin"),
    );
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&fake_bin).unwrap();
    let fake_claude = fake_bin.join("claude");
    fs::write(&fake_claude, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&fake_claude, fs::Permissions::from_mode(0o755)).unwrap();
    let path_env = format!("{}:/usr/bin:/bin", fake_bin.display());

    let gp_bin = env!("CARGO_BIN_EXE_gp");
    let doc = Command::new(gp_bin)
        .args(["doctor", "--json"])
        .env_remove("GP_HOME")
        .env("HOME", &home)
        .env("XDG_DATA_HOME", &xdg)
        .env("GP_STATE_DIR", &state)
        .env("PATH", &path_env)
        .output()
        .unwrap();
    assert!(
        doc.status.success(),
        "doctor failed: {}",
        String::from_utf8_lossy(&doc.stderr)
    );
    let dj: serde_json::Value = serde_json::from_slice(&doc.stdout).unwrap();
    assert_eq!(dj["ok"].as_bool(), Some(true));
    let checks = dj["checks"].as_array().unwrap();
    let assets_chk = checks.iter().find(|c| c["name"] == "assets").unwrap();
    let all_skills = format!("(embedded, {0}/{0} skills)", catalog.len());
    assert!(
        assets_chk["detail"].as_str().unwrap().contains(&all_skills),
        "unexpected assets detail: {assets_chk}"
    );
    assert_eq!(
        checks
            .iter()
            .find(|c| c["name"] == "harness:claude")
            .unwrap()["status"],
        "ok"
    );
    assert_eq!(
        checks
            .iter()
            .find(|c| c["name"] == "harness:codex")
            .unwrap()["status"],
        "warn"
    );

    let imb = Command::new(gp_bin)
        .args([
            "imbue",
            "--harness",
            "claude",
            "--tube",
            "core",
            "--role",
            "oracle",
            "--workflow",
            "security-audit,perf-audit",
            "--task",
            "check",
            "--print-argv",
        ])
        .env_remove("GP_HOME")
        .env("HOME", &home)
        .env("XDG_DATA_HOME", &xdg)
        .env("GP_STATE_DIR", &state)
        .output()
        .unwrap();
    assert!(
        imb.status.success(),
        "cold imbue failed: {}",
        String::from_utf8_lossy(&imb.stderr)
    );
    let ij: serde_json::Value = serde_json::from_slice(&imb.stdout).unwrap();
    let bundle = fs::read_to_string(ij["bundle_path"].as_str().unwrap()).unwrap();
    let ref_path = xdg
        .canonicalize()
        .unwrap()
        .join("ghost-pipes/assets")
        .join(gp::embedded_assets_stamp())
        .join("skills/proptest-praxis/references/rust.md");
    assert!(ref_path.is_file(), "materialized ref missing: {ref_path:?}");
    assert!(bundle.contains(&ref_path.display().to_string()));

    // Audits arrive whole when named, and never ride along with a tube or path floor.
    assert_eq!(
        ij["workflows"],
        serde_json::json!(["proptest-praxis", "security-audit", "perf-audit"])
    );
    for audit in ["security-audit", "perf-audit"] {
        let rel = format!("skills/{audit}/SKILL.md");
        let (_, body) = EMBEDDED_ASSETS.iter().find(|(p, _)| *p == rel).unwrap();
        assert!(bundle.contains(body.trim_end()), "{audit} body missing");
        for tube in TUBES {
            let paths = s(&["web/App.tsx", "migrations/001.sql", "src/auth/token.rs"]);
            let (_, wf) =
                resolve_tube_workflows(Some(tube.name), None, &[], &paths, false).unwrap();
            assert!(
                !wf.iter().any(|w| w == audit),
                "{} pulls {audit}",
                tube.name
            );
        }
    }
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
