pub mod board;
pub mod hygiene;
pub mod workflows;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs};

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoIdentity {
    pub common_git_dir: PathBuf,
    pub repo_name: String,
    pub board_key: String,
}

#[derive(Debug, Clone, Default)]
pub struct WorktreeStatus {
    pub dirty_non_ignored: Vec<String>,
    pub untracked: Vec<String>,
    pub ignored: Vec<String>,
}

pub fn absolutize(path: &Path) -> Result<PathBuf, String> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .map_err(|e| format!("cwd: {e}"))?
            .join(path)
    };
    Ok(fs::canonicalize(&abs).unwrap_or(abs))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedHome {
    pub path: PathBuf,
    pub source: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct DoctorCheck {
    pub name: String,
    pub status: &'static str,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    pub ok: bool,
    pub checks: Vec<DoctorCheck>,
}

pub const EMBEDDED_ASSETS: &[(&str, &str)] = &[
    (
        "baseline/WORKER.md",
        include_str!("../../../baseline/WORKER.md"),
    ),
    (
        "templates/AGENTS.md",
        include_str!("../../../templates/AGENTS.md"),
    ),
    (
        "skills/mutation-challenger/SKILL.md",
        include_str!("../../../skills/mutation-challenger/SKILL.md"),
    ),
    (
        "skills/mutation-challenger/references/methods.md",
        include_str!("../../../skills/mutation-challenger/references/methods.md"),
    ),
    (
        "skills/perf-audit/SKILL.md",
        include_str!("../../../skills/perf-audit/SKILL.md"),
    ),
    (
        "skills/proptest-praxis/SKILL.md",
        include_str!("../../../skills/proptest-praxis/SKILL.md"),
    ),
    (
        "skills/proptest-praxis/references/domain-lenses.md",
        include_str!("../../../skills/proptest-praxis/references/domain-lenses.md"),
    ),
    (
        "skills/proptest-praxis/references/go.md",
        include_str!("../../../skills/proptest-praxis/references/go.md"),
    ),
    (
        "skills/proptest-praxis/references/methods.md",
        include_str!("../../../skills/proptest-praxis/references/methods.md"),
    ),
    (
        "skills/proptest-praxis/references/python.md",
        include_str!("../../../skills/proptest-praxis/references/python.md"),
    ),
    (
        "skills/proptest-praxis/references/rust-driver.md",
        include_str!("../../../skills/proptest-praxis/references/rust-driver.md"),
    ),
    (
        "skills/proptest-praxis/references/rust.md",
        include_str!("../../../skills/proptest-praxis/references/rust.md"),
    ),
    (
        "skills/real-boundary/SKILL.md",
        include_str!("../../../skills/real-boundary/SKILL.md"),
    ),
    (
        "skills/root-and-branch/SKILL.md",
        include_str!("../../../skills/root-and-branch/SKILL.md"),
    ),
    (
        "skills/root-and-branch/references/methods.md",
        include_str!("../../../skills/root-and-branch/references/methods.md"),
    ),
    (
        "skills/security-audit/SKILL.md",
        include_str!("../../../skills/security-audit/SKILL.md"),
    ),
    (
        "skills/ui-validate/SKILL.md",
        include_str!("../../../skills/ui-validate/SKILL.md"),
    ),
    (
        "skills/write-plans/SKILL.md",
        include_str!("../../../skills/write-plans/SKILL.md"),
    ),
    (
        "skills/write-plans/references/methods.md",
        include_str!("../../../skills/write-plans/references/methods.md"),
    ),
];

#[must_use]
pub fn embedded_assets_stamp() -> String {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for (path, body) in EMBEDDED_ASSETS {
        for b in path.bytes().chain([0]).chain(body.bytes()).chain([0]) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!(
        "{}-{:012x}",
        env!("CARGO_PKG_VERSION"),
        h & 0x0000_ffff_ffff_ffff
    )
}

fn data_home_dir() -> Option<PathBuf> {
    if let Ok(v) = env::var("XDG_DATA_HOME")
        && !v.trim().is_empty()
    {
        return Some(absolutize(Path::new(&v)).unwrap_or_else(|_| PathBuf::from(v)));
    }
    env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))
}

pub fn materialize_embedded_assets(dir: &Path) -> Result<(), String> {
    let marker = dir.join(".complete");
    if marker.is_file()
        && EMBEDDED_ASSETS
            .iter()
            .all(|(rel, _)| dir.join(rel).is_file())
    {
        return Ok(());
    }
    for (rel, body) in EMBEDDED_ASSETS {
        atomic_write(&dir.join(rel), body.as_bytes())?;
    }
    atomic_write(&marker, format!("{}\n", embedded_assets_stamp()).as_bytes())
}

#[must_use]
pub fn resolve_gp_home_info() -> ResolvedHome {
    if let Ok(v) = env::var("GP_HOME")
        && !v.trim().is_empty()
    {
        let p = absolutize(Path::new(&v)).unwrap_or_else(|_| PathBuf::from(v));
        return ResolvedHome {
            path: p,
            source: "GP_HOME",
        };
    }
    let stamp = embedded_assets_stamp();
    if let Some(data) = data_home_dir() {
        let shared = data.join("ghost-pipes");
        if shared.join("baseline/WORKER.md").is_file() {
            return ResolvedHome {
                path: fs::canonicalize(&shared).unwrap_or(shared),
                source: "user-override",
            };
        }
        let target = shared.join("assets").join(&stamp);
        if materialize_embedded_assets(&target).is_ok() {
            return ResolvedHome {
                path: fs::canonicalize(&target).unwrap_or(target),
                source: "embedded",
            };
        }
    }
    if let Ok(state) = gp_state_dir() {
        let target = state.join("assets").join(&stamp);
        if materialize_embedded_assets(&target).is_ok() {
            return ResolvedHome {
                path: fs::canonicalize(&target).unwrap_or(target),
                source: "embedded-state",
            };
        }
    }
    let m = Path::new(env!("CARGO_MANIFEST_DIR"));
    let fallback = m.parent().and_then(Path::parent).unwrap_or(m).to_path_buf();
    ResolvedHome {
        path: fs::canonicalize(&fallback).unwrap_or(fallback),
        source: "repo-fallback",
    }
}

#[must_use]
pub fn resolve_gp_home() -> PathBuf {
    resolve_gp_home_info().path
}

fn probe_writable_dir(dir: &Path) -> Result<(), String> {
    if dir.exists() && !dir.is_dir() {
        return Err(format!("{} exists and is not a directory", dir.display()));
    }
    fs::create_dir_all(dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let probe = dir.join(format!(".gp-doctor.{}.{ns}", std::process::id()));
    fs::write(&probe, b"ok").map_err(|e| format!("write {}: {e}", probe.display()))?;
    let _ = fs::remove_file(&probe);
    Ok(())
}

fn find_on_path(bin: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let cand = dir.join(bin);
        let Ok(meta) = fs::metadata(&cand) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 == 0 {
                continue;
            }
        }
        return Some(cand);
    }
    None
}

#[must_use]
pub fn run_doctor() -> DoctorReport {
    let mut checks = Vec::new();
    match Command::new("git").arg("--version").output() {
        Ok(out) if out.status.success() => checks.push(DoctorCheck {
            name: "git".into(),
            status: "ok",
            detail: String::from_utf8_lossy(&out.stdout).trim().into(),
        }),
        Ok(out) => checks.push(DoctorCheck {
            name: "git".into(),
            status: "fail",
            detail: format!("git --version exited {}", out.status),
        }),
        Err(e) => checks.push(DoctorCheck {
            name: "git".into(),
            status: "fail",
            detail: format!("git not runnable: {e}"),
        }),
    }

    let resolved = resolve_gp_home_info();
    let skills: Vec<&str> = workflows::CATALOG
        .iter()
        .map(|(n, _)| *n)
        .filter(|n| *n != "direct")
        .collect();
    let mut missing = Vec::new();
    if !resolved.path.join("baseline/WORKER.md").is_file() {
        missing.push("baseline/WORKER.md".to_string());
    }
    for s in &skills {
        if !resolved
            .path
            .join("skills")
            .join(s)
            .join("SKILL.md")
            .is_file()
        {
            missing.push(format!("skills/{s}/SKILL.md"));
        }
    }
    if missing.is_empty() {
        checks.push(DoctorCheck {
            name: "assets".into(),
            status: "ok",
            detail: format!(
                "{} ({}, {}/{} skills)",
                resolved.path.display(),
                resolved.source,
                skills.len(),
                skills.len()
            ),
        });
    } else {
        checks.push(DoctorCheck {
            name: "assets".into(),
            status: "fail",
            detail: format!(
                "{} ({}, missing: {})",
                resolved.path.display(),
                resolved.source,
                missing.join(", ")
            ),
        });
    }

    match gp_state_dir() {
        Ok(state) => {
            let mut errs = Vec::new();
            for sub in [None, Some("worktrees"), Some("trash")] {
                let target = sub.map_or_else(|| state.clone(), |s| state.join(s));
                let check_dir = if sub.is_none() || target.exists() {
                    probe_writable_dir(&target)
                } else {
                    Ok(())
                };
                if let Err(e) = check_dir {
                    errs.push(e);
                }
            }
            if errs.is_empty() {
                checks.push(DoctorCheck {
                    name: "state".into(),
                    status: "ok",
                    detail: format!("{} (state, worktrees, trash writable)", state.display()),
                });
            } else {
                checks.push(DoctorCheck {
                    name: "state".into(),
                    status: "fail",
                    detail: errs.join("; "),
                });
            }
        }
        Err(e) => checks.push(DoctorCheck {
            name: "state".into(),
            status: "fail",
            detail: e,
        }),
    }

    for h in ["claude", "codex", "omp", "agy"] {
        match find_on_path(h) {
            Some(p) => checks.push(DoctorCheck {
                name: format!("harness:{h}"),
                status: "ok",
                detail: p.display().to_string(),
            }),
            None => checks.push(DoctorCheck {
                name: format!("harness:{h}"),
                status: "warn",
                detail: "not found on PATH".into(),
            }),
        }
    }

    let ok = checks.iter().all(|c| c.status != "fail");
    DoctorReport { ok, checks }
}

pub fn gp_state_dir() -> Result<PathBuf, String> {
    if let Ok(v) = env::var("GP_STATE_DIR")
        && !v.trim().is_empty()
    {
        return absolutize(Path::new(&v));
    }
    let home = env::var_os("HOME").ok_or_else(|| "cannot resolve HOME for ~/.gp".to_string())?;
    absolutize(&PathBuf::from(home).join(".gp"))
}

#[must_use]
pub fn has_ext(path: &str, exts: &[&str]) -> bool {
    let ext = Path::new(path).extension().and_then(|e| e.to_str());
    ext.is_some_and(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).map_err(|e| format!("mkdir {}: {e}", p.display()))?;
    }
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("file");
    let tmp = path.with_file_name(format!(".{name}.tmp.{}.{ns}", std::process::id()));
    fs::write(&tmp, data).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("rename {}: {e}", path.display())
    })
}

pub fn write_json<T: Serialize>(path: &Path, val: &T) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(val).map_err(|e| format!("json: {e}"))?;
    atomic_write(path, &bytes)
}

#[must_use]
pub fn fnv1a_hex8(s: &str) -> String {
    let mut h = 0x811c_9dc5_u32;
    for b in s.bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    format!("{h:08x}")
}

#[must_use]
pub fn fnv1a64_hex12(s: &str) -> String {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for b in s.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:012x}", h & 0x0000_ffff_ffff_ffff)
}

#[must_use]
pub fn utc_now_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let z = i64::try_from(secs / 86_400).unwrap_or(0) + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, mon) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let (yr, rem) = (yoe + era * 400 + i64::from(mon <= 2), secs % 86_400);
    let (hr, mn, sc) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    format!("{yr:04}-{mon:02}-{day:02}T{hr:02}:{mn:02}:{sc:02}Z")
}

pub fn git_bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output();
    let out = out.map_err(|e| format!("git {}: {e}", args.join(" ")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("git {} failed: {}", args.join(" "), err.trim()));
    }
    Ok(out.stdout)
}

pub fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let bytes = git_bytes(dir, args)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn git_stdin(dir: &Path, args: &[&str], input: &[u8]) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("git {}: {e}", args.join(" "));
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(fail)?;
    // An early git exit breaks the pipe, so its own stderr outranks the write error.
    let wrote = child
        .stdin
        .take()
        .map_or(Ok(()), |mut p| p.write_all(input));
    let out = child.wait_with_output().map_err(fail)?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("git {} failed: {}", args.join(" "), err.trim()));
    }
    wrote.map_err(fail)
}

#[must_use]
pub fn git_ok(dir: &Path, args: &[&str]) -> bool {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output();
    out.is_ok_and(|o| o.status.success())
}

pub fn verify_commit(dir: &Path, rev: &str) -> Result<String, String> {
    let spec = format!("{rev}^{{commit}}");
    Ok(git(dir, &["rev-parse", "--verify", &spec])?
        .trim()
        .to_string())
}

pub fn repo_identity(dir: &Path) -> Result<RepoIdentity, String> {
    let raw = git(
        dir,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let common_git_dir =
        fs::canonicalize(raw.trim()).map_err(|e| format!("canonicalize {}: {e}", raw.trim()))?;
    let fname = common_git_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("repo");
    let repo_name = if fname == ".git" {
        common_git_dir
            .parent()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .unwrap_or("repo")
            .to_string()
    } else {
        let stripped = fname.strip_suffix(".git").unwrap_or(fname);
        if stripped.is_empty() {
            "repo"
        } else {
            stripped
        }
        .to_string()
    };
    let board_key = format!(
        "{repo_name}--{}",
        fnv1a64_hex12(&common_git_dir.to_string_lossy())
    );
    Ok(RepoIdentity {
        common_git_dir,
        repo_name,
        board_key,
    })
}

pub fn checkout_root(dir: &Path) -> Result<PathBuf, String> {
    let raw = git(
        dir,
        &["rev-parse", "--path-format=absolute", "--show-toplevel"],
    )?;
    fs::canonicalize(raw.trim()).map_err(|e| format!("canonicalize {}: {e}", raw.trim()))
}

pub fn git_status_z(dir: &Path) -> Result<WorktreeStatus, String> {
    let raw = git_bytes(
        dir,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignored=matching",
        ],
    )?;
    let mut st = WorktreeStatus::default();
    let mut entries = raw.split(|&b| b == 0);
    while let Some(rec) = entries.next() {
        if rec.len() < 4 {
            continue;
        }
        let xy = &rec[..2];
        let path = String::from_utf8_lossy(&rec[3..]).into_owned();
        let renamed = matches!(xy[0], b'R' | b'C') || matches!(xy[1], b'R' | b'C');
        let orig = if renamed {
            entries
                .next()
                .filter(|b| !b.is_empty())
                .map(|b| String::from_utf8_lossy(b).into_owned())
        } else {
            None
        };
        if xy == b"!!" {
            st.ignored.push(path);
        } else if xy == b"??" {
            st.untracked.push(path.clone());
            st.dirty_non_ignored.push(path);
        } else {
            st.dirty_non_ignored.push(path);
            if let Some(old) = orig {
                st.dirty_non_ignored.push(old);
            }
        }
    }

    // Detect edits hidden by skip-worktree ('S'/'s') or assume-unchanged (lowercase tag).
    if let Ok(ls_raw) = git_bytes(dir, &["ls-files", "-v", "-z"]) {
        for rec in ls_raw.split(|&b| b == 0) {
            if rec.len() < 3 || rec[1] != b' ' {
                continue;
            }
            let tag = rec[0];
            if tag != b'S' && !tag.is_ascii_lowercase() {
                continue;
            }
            let path = String::from_utf8_lossy(&rec[2..]).into_owned();
            if st.dirty_non_ignored.contains(&path) {
                continue;
            }
            let full = dir.join(&path);
            let changed = match git(dir, &["rev-parse", &format!("HEAD:{path}")]) {
                Ok(head_oid) => {
                    if fs::symlink_metadata(&full).is_err() {
                        true
                    } else {
                        let full_s = full.display().to_string();
                        git(dir, &["hash-object", "--", &full_s])
                            .map_or(true, |work_oid| work_oid.trim() != head_oid.trim())
                    }
                }
                Err(_) => true,
            };
            if changed {
                st.dirty_non_ignored.push(path);
            }
        }
    }
    Ok(st)
}

pub fn diff_changed_paths(dir: &Path, base: &str) -> Result<Vec<String>, String> {
    let rev = verify_commit(dir, base)?;
    let raw = git_bytes(
        dir,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--name-only",
            "--no-renames",
            "-z",
            &rev,
        ],
    )?;
    let mut out = Vec::new();
    for part in raw.split(|&b| b == 0).filter(|b| !b.is_empty()) {
        let p = String::from_utf8_lossy(part).into_owned();
        if !out.contains(&p) {
            out.push(p);
        }
    }
    for p in git_status_z(dir)?.untracked {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    Ok(out)
}

pub fn write_working_tree(dir: &Path) -> Result<String, String> {
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let idx = env::temp_dir().join(format!("gp-idx-{}-{ns}", std::process::id()));
    let run_idx = |args: &[&str]| -> Result<String, String> {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .env("GIT_INDEX_FILE", &idx)
            .args(args)
            .output()
            .map_err(|e| format!("git {}: {e}", args.join(" ")))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("git {} failed: {}", args.join(" "), err.trim()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let res = run_idx(&["read-tree", "HEAD"])
        .and_then(|_| run_idx(&["add", "-A"]))
        .and_then(|_| run_idx(&["write-tree"]));
    let _ = fs::remove_file(&idx);
    res.map(|s| s.trim().to_string())
}
