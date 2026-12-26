pub mod board;
pub mod hygiene;
pub mod workflows;

use std::path::{Path, PathBuf};
use std::process::Command;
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

#[must_use]
pub fn resolve_gp_home() -> PathBuf {
    if let Ok(v) = env::var("GP_HOME")
        && !v.trim().is_empty()
    {
        return absolutize(Path::new(&v)).unwrap_or_else(|_| PathBuf::from(v));
    }
    if let Some(h) = env::var_os("HOME").map(PathBuf::from) {
        let shared = h.join(".local/share/ghost-pipes");
        if shared.join("baseline/WORKER.md").is_file() {
            return fs::canonicalize(&shared).unwrap_or(shared);
        }
    }
    let m = Path::new(env!("CARGO_MANIFEST_DIR"));
    let fallback = m.parent().and_then(Path::parent).unwrap_or(m).to_path_buf();
    fs::canonicalize(&fallback).unwrap_or(fallback)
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
