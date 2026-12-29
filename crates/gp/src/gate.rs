//! `gp gate`: net working-tree changes against a base commit, checked fence by fence.

use std::collections::HashSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::deslop::{self, Scratch, capture, failed, git};
use crate::{GateArgs, GateReport, Role, Violation, ViolationKind};
use crate::{count_substantive_code_lines, is_test_path};

struct Change {
    path: String,
    renamed_from: Option<String>,
    is_new: bool,
}

#[derive(Default)]
struct Diff {
    changes: Vec<Change>,
    added: usize,
    deleted: usize,
}

pub fn run_gate(args: &GateArgs) -> Result<GateReport, String> {
    let top = capture(git(&args.cwd).args(["rev-parse", "--show-toplevel"]))?;
    let root = PathBuf::from(top.trim_end_matches('\n'));
    let commit = format!("{}^{{commit}}", args.base);
    let base_sha = capture(git(&root).args(["rev-parse", "--verify", &commit]))?;
    let base_sha = base_sha.trim().to_owned();
    let diff = live_diff(&root, &base_sha)?;

    let mut violations = fence_violations(args, &root, &diff);
    let deslop_status = if args.skip_deslop {
        "skipped"
    } else if let Some(bin) = deslop::locate(args.deslop_bin.as_deref())? {
        let found = deslop::regressions(&bin, &root, &base_sha)?;
        let status = if found.is_empty() { "passed" } else { "failed" };
        violations.extend(found);
        status
    } else {
        "unavailable"
    };
    let mut cmd_exit = None;
    if let Some(cmd) = args.cmd.as_deref().filter(|_| violations.is_empty()) {
        let mut shell = Command::new("sh");
        // The command's stdout goes to stderr: ours carries the report.
        shell.args(["-c", cmd]).current_dir(&root);
        shell.stdout(Stdio::from(std::io::stderr()));
        let code = shell.status().map_err(failed("sh"))?.code().unwrap_or(-1);
        cmd_exit = Some(code);
        if code != 0 {
            let message = format!("`{cmd}` exited with {code}");
            violations.push(violation(ViolationKind::CommandFailed, None, message));
        }
    }
    Ok(GateReport {
        ok: violations.is_empty(),
        role: args.role,
        base: args.base.clone(),
        base_sha,
        changed_files: diff.changes.len(),
        added_lines: diff.added,
        deleted_lines: diff.deleted,
        deslop_status: deslop_status.to_owned(),
        cmd_exit,
        violations,
    })
}

fn violation(kind: ViolationKind, path: Option<&str>, message: String) -> Violation {
    let path = path.map(str::to_owned);
    Violation {
        kind,
        path,
        message,
    }
}

/// Role, micro-file, and blast-radius fences, in report order.
fn fence_violations(args: &GateArgs, root: &Path, diff: &Diff) -> Vec<Violation> {
    let mut found = Vec::new();
    let (is_offender, rule): (fn(&str) -> bool, _) = match args.role {
        Role::Full => (|_| false, ""),
        Role::Builder => (is_test_path, "builder changed a test path"),
        Role::Oracle => (|path| !is_test_path(path), "oracle changed a non-test path"),
    };
    for change in &diff.changes {
        let mut sides = change.renamed_from.iter().chain([&change.path]);
        if let Some(path) = sides.find(|path| is_offender(path)) {
            let rule = rule.to_owned();
            found.push(violation(ViolationKind::RoleFence, Some(path), rule));
        }
    }
    let min = args.min_code_lines * usize::from(!args.allow_micro);
    let new_files = diff.changes.iter().filter(|change| change.is_new);
    for Change { path, .. } in new_files.filter(|_| min > 0) {
        let lines = micro_candidate_lines(root, path);
        if lines > 0 && lines < min {
            let message = format!("new file has {lines} code lines, minimum is {min}");
            found.push(violation(ViolationKind::MicroFile, Some(path), message));
        }
    }
    let (files, added) = (diff.changes.len(), diff.added);
    if args.max_files > 0 && files > args.max_files {
        let message = format!("{files} files changed, maximum is {}", args.max_files);
        found.push(violation(ViolationKind::MaxFiles, None, message));
    }
    if args.max_lines > 0 && added > args.max_lines {
        let message = format!("{added} lines added, maximum is {}", args.max_lines);
        found.push(violation(ViolationKind::MaxLines, None, message));
    }
    found
}

/// Code lines of a new file subject to the micro-file fence, or 0 when it is exempt.
fn micro_candidate_lines(root: &Path, path: &str) -> usize {
    let name = file_name(path);
    let is_exempt = matches!(name, "mod.rs" | "lib.rs")
        || matches!(name, "index.ts" | "index.tsx" | "index.js" | "index.mjs")
        || name.strip_suffix(".d.ts").is_some()
        || is_test_path(path);
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    if is_exempt {
        return 0;
    }
    read_text(root, path).map_or(0, |text| count_substantive_code_lines(ext, &text))
}

fn file_name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

fn is_lockfile(path: &str) -> bool {
    let name = file_name(path).to_ascii_lowercase();
    matches!(
        name.as_str(),
        "cargo.lock" | "package-lock.json" | "pnpm-lock.yaml" | "yarn.lock"
    ) || matches!(
        name.as_str(),
        "bun.lock" | "bun.lockb" | "uv.lock" | "poetry.lock" | "go.sum"
    )
}

/// UTF-8 content of a regular file; symlinks are not followed out of the worktree.
fn read_text(root: &Path, path: &str) -> Option<String> {
    let path = root.join(path);
    fs::symlink_metadata(&path)
        .ok()
        .filter(fs::Metadata::is_file)?;
    fs::read_to_string(path).ok()
}

/// Net difference between `base` and the files on disk, whatever the index says in between.
fn live_diff(root: &Path, base: &str) -> Result<Diff, String> {
    let scratch = Scratch::new()?;
    let index = scratch.0.join("index");
    copy_index(root, &index)?;
    // `git diff` rewrites the index it refreshes, so it only ever sees the throwaway copy.
    let shadow = |args: &[&str]| {
        let mut command = git(root);
        command.env("GIT_INDEX_FILE", &index).args(args);
        command
    };
    let others = capture(&mut shadow(&[
        "ls-files",
        "--others",
        "--exclude-standard",
        "-z",
    ]))?;
    let mut dropped = shadow(&["diff", "--cached", "--name-only", "--no-renames"]);
    let dropped = capture(dropped.args(["--diff-filter=D", "-z", base]))?;
    let dropped: HashSet<&str> = dropped.split_terminator('\0').collect();
    let (kept, untracked): (Vec<_>, Vec<_>) = others
        .split_terminator('\0')
        .partition(|path| dropped.contains(path));
    if !kept.is_empty() {
        // On disk but dropped from the index: restore the `base` entries, or git would report a
        // deletion plus an untracked file.
        let kept: HashSet<&str> = kept.into_iter().collect();
        let is_kept = |entry: &str| {
            entry
                .split_once('\t')
                .is_some_and(|(_, p)| kept.contains(p))
        };
        let tree = capture(&mut shadow(&["ls-tree", "-r", "-z", base]))?;
        let entries = tree.split_terminator('\0').filter(|entry| is_kept(entry));
        let entries: String = entries.flat_map(|entry| [entry, "\0"]).collect();
        let info = scratch.0.join("info");
        fs::write(&info, entries).map_err(failed(info.display()))?;
        let info = File::open(&info).map_err(failed(info.display()))?;
        capture(shadow(&["update-index", "-z", "--index-info"]).stdin(info))?;
    }
    let diff_base = |format| {
        // Without the refresh, files staged and then reverted on disk still show up as modified.
        let mut command = shadow(&["-c", "diff.autoRefreshIndex=true", "diff", format]);
        capture(command.args(["-z", "-M", "--no-ext-diff", base]))
    };

    let mut diff = Diff::default();
    let names = diff_base("--name-status")?;
    let mut fields = names.split_terminator('\0');
    while let (Some(status), Some(first)) = (fields.next(), fields.next()) {
        let is_rename = status.starts_with('R');
        let renamed_to = is_rename.then(|| fields.next()).flatten();
        diff.changes.push(Change {
            path: renamed_to.unwrap_or(first).to_owned(),
            renamed_from: renamed_to.map(|_| first.to_owned()),
            is_new: status == "A",
        });
    }
    let counts = diff_base("--numstat")?;
    let mut fields = counts.split_terminator('\0');
    while let Some(record) = fields.next() {
        let mut columns = record.splitn(3, '\t');
        let mut count = || columns.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        let (added, deleted): (usize, usize) = (count(), count());
        // A rename leaves the path column empty and appends `old` and `new` as two more fields.
        let path = columns
            .next()
            .filter(|path| !path.is_empty())
            .or_else(|| fields.nth(1));
        if !path.is_some_and(is_lockfile) {
            diff.added += added;
            diff.deleted += deleted;
        }
    }
    for path in untracked {
        if !is_lockfile(path) {
            diff.added += read_text(root, path).map_or(0, |text| text.lines().count());
        }
        let path = path.to_owned();
        diff.changes.push(Change {
            path,
            renamed_from: None,
            is_new: true,
        });
    }
    Ok(diff)
}

/// Copy the index with its mtime, which git needs to notice same-second edits of equal size.
fn copy_index(root: &Path, copy: &Path) -> Result<(), String> {
    let real = capture(git(root).args(["rev-parse", "--git-path", "index"]))?;
    let real = root.join(real.trim_end_matches('\n'));
    if !real.is_file() {
        return Ok(());
    }
    let modified = fs::metadata(&real).and_then(|meta| meta.modified());
    let copied = modified.and_then(|time| {
        fs::copy(&real, copy)?;
        File::options().write(true).open(copy)?.set_modified(time)
    });
    copied.map_err(failed(real.display()))
}
