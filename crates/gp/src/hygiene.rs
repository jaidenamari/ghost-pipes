use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{git, git_ok, has_ext, repo_root};

const NARRATION: &[&str] = &[
    "previously,",
    "previously ",
    "used to ",
    "now uses",
    "no longer",
    "added for",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiffMass {
    pub files_changed: usize,
    pub src_added: usize,
    pub src_deleted: usize,
    pub test_added: usize,
    pub test_deleted: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HygieneReport {
    pub repo: String,
    pub base: Option<String>,
    pub ok: bool,
    pub findings: Vec<String>,
    pub mass_warning: Option<String>,
    #[serde(flatten)]
    pub mass: DiffMass,
    pub test_to_src_ratio: f64,
}

#[must_use]
pub fn is_test_path(path: &str) -> bool {
    let lc = path.replace('\\', "/").to_ascii_lowercase();
    let mut parts = lc.split('/').rev();
    let file = parts.next().unwrap_or("");
    let name_hit = file.contains('.') && (file.contains("test") || file.contains("spec"));
    parts.any(|d| d.starts_with("test")) || name_hit
}

fn resolve_base(repo: &Path, base: Option<&str>) -> Option<String> {
    if let Some(b) = base {
        return Some(b.into());
    }
    git_ok(repo, &["rev-parse", "--verify", "HEAD"]).then(|| "HEAD".into())
}

#[must_use]
pub fn compute_numstat(repo: &Path, base: Option<&str>) -> DiffMass {
    let mut mass = DiffMass::default();
    let Some(rev) = resolve_base(repo, base) else {
        return mass;
    };
    let Ok(out) = git(repo, &["diff", "--numstat", &rev]) else {
        return mass;
    };
    for line in out.lines() {
        let mut c = line.split('\t');
        let (Some(a), Some(d), Some(path)) = (c.next(), c.next(), c.next()) else {
            continue;
        };
        mass.files_changed += 1;
        let (add, del) = (a.parse().unwrap_or(0), d.parse().unwrap_or(0));
        if is_test_path(path) {
            mass.test_added += add;
            mass.test_deleted += del;
        } else {
            mass.src_added += add;
            mass.src_deleted += del;
        }
    }
    mass
}

pub fn run_hygiene(
    repo_dir: &Path,
    base: Option<&str>,
    strict_mass: bool,
) -> Result<HygieneReport, String> {
    let root = repo_root(repo_dir)?;
    let mut findings = Vec::new();
    let claude = root.join("CLAUDE.md");
    if root.join("AGENTS.md").is_file() && claude.is_file() {
        let txt = fs::read_to_string(&claude).map_err(|e| format!("read CLAUDE.md: {e}"))?;
        if txt.trim() != "@AGENTS.md" {
            findings.push("CLAUDE.md must be exactly '@AGENTS.md' when AGENTS.md exists".into());
        }
    }
    let resolved_base = resolve_base(&root, base);
    let mass = compute_numstat(&root, resolved_base.as_deref());
    if let Some(ref rev) = resolved_base
        && let Ok(diff) = git(&root, &["diff", "--unified=0", "--no-color", rev])
    {
        scan_unified_diff(&diff, &mut findings);
    }
    if let Ok(st) = git(&root, &["status", "--porcelain", "--untracked-files=all"]) {
        for line in st.lines() {
            if let Some(p) = line.strip_prefix("?? ").map(str::trim)
                && has_ext(p, &["bak", "orig", "tmp"])
            {
                findings.push(format!("untracked scratch file: {p}"));
            }
        }
    }
    #[allow(clippy::cast_precision_loss)]
    let ratio = (mass.test_added as f64 / mass.src_added.max(1) as f64 * 100.0).round() / 100.0;
    let warn = mass.test_added > 40 && mass.test_added > 3 * mass.src_added.max(1);
    let mass_warning = warn.then(|| {
        format!(
            "test diff mass ({} added) exceeds 3x src ({} added)",
            mass.test_added, mass.src_added
        )
    });
    let ok = findings.is_empty() && !(strict_mass && mass_warning.is_some());
    Ok(HygieneReport {
        repo: root.display().to_string(),
        base: resolved_base,
        ok,
        findings,
        mass_warning,
        mass,
        test_to_src_ratio: ratio,
    })
}

pub fn scan_unified_diff(diff: &str, findings: &mut Vec<String>) {
    let mut file = String::new();
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("+++ b/") {
            file = rest.trim().into();
            continue;
        }
        if line.starts_with("+++ ")
            || !line.starts_with('+')
            || file.is_empty()
            || has_ext(&file, &["md", "mdx", "txt", "lock"])
        {
            continue;
        }
        let added = &line[1..];
        if let Some(c) = extract_comment(added) {
            if has_bare_todo(c) {
                findings.push(format!(
                    "{file}: bare TODO/FIXME without #<issue>: {}",
                    added.trim()
                ));
            }
            let lc = c.to_ascii_lowercase();
            if NARRATION.iter().any(|p| lc.contains(p)) {
                findings.push(format!(
                    "{file}: changelog narration comment: {}",
                    added.trim()
                ));
            }
        }
        if is_test_path(&file)
            && ["sleep(", "waitForTimeout(", "Bun.sleep("]
                .iter()
                .any(|p| added.contains(p))
        {
            findings.push(format!("{file}: sleep-poll in test: {}", added.trim()));
        }
    }
}

fn extract_comment(line: &str) -> Option<&str> {
    let t = line.trim_start();
    for pfx in ["//", "/*", "*", "--", "#"] {
        if let Some(rest) = t.strip_prefix(pfx) {
            return Some(rest);
        }
    }
    let (mut sq, mut dq, mut esc, b) = (false, false, false, line.as_bytes());
    for (i, &c) in b.iter().enumerate() {
        if esc {
            esc = false;
        } else if c == b'\\' && (sq || dq) {
            esc = true;
        } else if c == b'\'' && !dq {
            sq = !sq;
        } else if c == b'"' && !sq {
            dq = !dq;
        } else if !sq && !dq {
            if b[i..].starts_with(b"//") || b[i..].starts_with(b"/*") {
                return Some(&line[i + 2..]);
            }
            if c == b'#' && i > 0 && b[i - 1].is_ascii_whitespace() {
                return Some(&line[i + 1..]);
            }
        }
    }
    None
}

fn has_bare_todo(comment: &str) -> bool {
    for tag in ["TODO", "FIXME"] {
        let mut s = comment;
        while let Some(pos) = s.find(tag) {
            let (b, end) = (s.as_bytes(), pos + tag.len());
            let bound = (pos == 0 || !b[pos - 1].is_ascii_alphanumeric())
                && (end == b.len() || !b[end].is_ascii_alphanumeric());
            if bound
                && !b[end..]
                    .windows(2)
                    .any(|w| w[0] == b'#' && w[1].is_ascii_digit())
            {
                return true;
            }
            s = &s[end..];
        }
    }
    false
}
