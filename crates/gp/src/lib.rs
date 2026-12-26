pub mod board;
pub mod hygiene;
pub mod workflows;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs};

use serde::Serialize;

#[must_use]
pub fn resolve_gp_home() -> PathBuf {
    if let Ok(v) = env::var("GP_HOME")
        && !v.trim().is_empty()
    {
        return PathBuf::from(v);
    }
    if let Some(h) = env::var_os("HOME").map(PathBuf::from) {
        let shared = h.join(".local/share/ghost-pipes");
        if shared.join("baseline/WORKER.md").is_file() {
            return shared;
        }
    }
    let m = Path::new(env!("CARGO_MANIFEST_DIR"));
    m.parent().and_then(Path::parent).unwrap_or(m).to_path_buf()
}

pub fn gp_state_dir() -> Result<PathBuf, String> {
    if let Ok(v) = env::var("GP_STATE_DIR")
        && !v.trim().is_empty()
    {
        return Ok(PathBuf::from(v));
    }
    env::var_os("HOME")
        .map(|h| PathBuf::from(h).join(".gp"))
        .ok_or_else(|| "cannot resolve HOME for ~/.gp".into())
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
    let (yr, r) = (yoe + era * 400 + i64::from(mon <= 2), secs % 86_400);
    format!(
        "{yr:04}-{mon:02}-{day:02}T{:02}:{:02}:{:02}Z",
        r / 3600,
        (r % 3600) / 60,
        r % 60
    )
}

pub fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output();
    let out = out.map_err(|e| format!("git {}: {e}", args.join(" ")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("git {} failed: {}", args.join(" "), err.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[must_use]
pub fn git_ok(dir: &Path, args: &[&str]) -> bool {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output();
    out.is_ok_and(|o| o.status.success())
}

pub fn repo_root(dir: &Path) -> Result<PathBuf, String> {
    let raw = git(dir, &["rev-parse", "--show-toplevel"])?;
    fs::canonicalize(raw.trim()).map_err(|e| format!("canonicalize {}: {e}", raw.trim()))
}

#[must_use]
pub fn repo_key(root: &Path) -> (String, String) {
    let name = root.file_name().and_then(|s| s.to_str()).unwrap_or("repo");
    (
        name.into(),
        format!("{name}--{}", fnv1a_hex8(&root.to_string_lossy())),
    )
}
