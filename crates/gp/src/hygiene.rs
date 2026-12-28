use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{
    checkout_root, diff_changed_paths, git, git_bytes, git_ok, git_status_z, has_ext, verify_commit,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiffMass {
    pub files_changed: usize,
    /// Files git reports as `-\t-`: changed content that no line count reflects.
    #[serde(default)]
    pub binary_files: usize,
    pub src_added: usize,
    pub src_deleted: usize,
    pub test_added: usize,
    pub test_deleted: usize,
}

impl DiffMass {
    #[must_use]
    pub const fn lines_changed(&self) -> usize {
        self.src_added + self.src_deleted + self.test_added + self.test_deleted
    }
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
    if has_ext(
        &lc,
        &[
            "md", "markdown", "txt", "rst", "adoc", "html", "png", "svg", "pdf",
        ],
    ) {
        return false;
    }
    let mut parts = lc.split('/').rev();
    let file = parts.next().unwrap_or("");
    if parts.any(|d| {
        matches!(
            d,
            "test" | "tests" | "__tests__" | "spec" | "specs" | "e2e" | "benches"
        )
    }) {
        return true;
    }
    let stem = file.split('.').next().unwrap_or("");
    stem.starts_with("test_")
        || stem.ends_with("_test")
        || stem.ends_with("_tests")
        || stem.ends_with("_spec")
        || file.contains(".test.")
        || file.contains(".spec.")
}

fn is_doc_exempt(path: &str) -> bool {
    has_ext(path, &["md", "mdx", "txt", "lock"])
}

fn supports_dash_comment(path: &str) -> bool {
    has_ext(
        path,
        &[
            "sql", "lua", "hs", "lhs", "elm", "ada", "adb", "ads", "vhd", "vhdl",
        ],
    )
}

fn rejects_hash_comment(path: &str) -> bool {
    has_ext(
        path,
        &[
            "rs", "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "html", "htm", "css",
            "scss", "less", "c", "h", "cc", "cpp", "cxx", "hpp", "go", "java", "kt", "kts",
            "swift", "cs", "dart", "zig", "json", "jsonc",
        ],
    )
}

fn resolve_base(repo: &Path, base: Option<&str>) -> Result<Option<String>, String> {
    if let Some(b) = base {
        return verify_commit(repo, b).map(|_| Some(b.to_string()));
    }
    Ok(verify_commit(repo, "HEAD").ok().map(|_| "HEAD".to_string()))
}

#[must_use]
pub fn compute_numstat(repo: &Path, base: Option<&str>) -> DiffMass {
    let mut mass = DiffMass::default();
    let Ok(Some(rev)) = resolve_base(repo, base) else {
        return mass;
    };
    let Ok(raw) = git_bytes(
        repo,
        &[
            "-c",
            "core.quotepath=false",
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "-M",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--numstat",
            "-z",
            &rev,
        ],
    ) else {
        return mass;
    };
    let mut parts = raw.split(|&b| b == 0);
    while let Some(rec) = parts.next() {
        if rec.is_empty() {
            continue;
        }
        let s = String::from_utf8_lossy(rec);
        let mut cols = s.splitn(3, '\t');
        let (Some(a), Some(d), Some(rest)) = (cols.next(), cols.next(), cols.next()) else {
            continue;
        };
        let path = if rest.is_empty() {
            // Rename format under `--numstat -z`: "<add>\t<del>\t\0<old>\0<new>\0"
            let _old = parts.next();
            parts
                .next()
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default()
        } else {
            rest.to_string()
        };
        if path.is_empty() {
            continue;
        }
        mass.files_changed += 1;
        mass.binary_files += usize::from(a == "-");
        let (add, del) = (a.parse().unwrap_or(0), d.parse().unwrap_or(0));
        if is_test_path(&path) {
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
    let root = checkout_root(repo_dir)?;
    let mut findings = Vec::new();
    let claude = root.join("CLAUDE.md");
    if root.join("AGENTS.md").is_file() {
        let claude_tracked = git_ok(&root, &["ls-files", "--error-unmatch", "CLAUDE.md"]);
        let claude_ignored = !claude_tracked && git_ok(&root, &["check-ignore", "-q", "CLAUDE.md"]);
        if !claude_ignored {
            if claude.is_file() {
                let txt =
                    fs::read_to_string(&claude).map_err(|e| format!("read CLAUDE.md: {e}"))?;
                if txt.trim() != "@AGENTS.md" {
                    findings.push(
                        "CLAUDE.md must be exactly '@AGENTS.md' when AGENTS.md exists".into(),
                    );
                }
            } else {
                findings.push(
                    "CLAUDE.md is missing (must be '@AGENTS.md' when AGENTS.md exists)".into(),
                );
            }
        }
    }

    let resolved_base = resolve_base(&root, base)?;
    let mass = compute_numstat(&root, resolved_base.as_deref());
    let status = git_status_z(&root)?;

    let mut scratch_candidates = status.dirty_non_ignored.clone();
    if let Some(ref rev) = resolved_base {
        let diff = git(
            &root,
            &[
                "-c",
                "core.quotepath=false",
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "-M",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                "--unified=0",
                "--no-color",
                rev,
            ],
        )?;
        scan_unified_diff(&diff, &mut findings);
        for p in diff_changed_paths(&root, rev)? {
            if !scratch_candidates.contains(&p) {
                scratch_candidates.push(p);
            }
        }
    }

    for p in &status.untracked {
        if is_doc_exempt(p) {
            continue;
        }
        if let Ok(content) = fs::read_to_string(root.join(p)) {
            for line in content.lines() {
                scan_added_line(p, line, &mut findings);
            }
        }
    }

    for p in scratch_candidates {
        if has_ext(&p, &["bak", "orig", "tmp"]) && fs::symlink_metadata(root.join(&p)).is_ok() {
            findings.push(format!("scratch file: {p}"));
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
            file = rest.trim_end_matches('\t').into();
            continue;
        }
        if line.starts_with("+++ ")
            || !line.starts_with('+')
            || file.is_empty()
            || is_doc_exempt(&file)
        {
            continue;
        }
        scan_added_line(&file, &line[1..], findings);
    }
}

fn scan_added_line(file: &str, added: &str, findings: &mut Vec<String>) {
    if let Some(c) = extract_comment(file, added)
        && has_bare_todo(c)
    {
        findings.push(format!(
            "{file}: bare TODO/FIXME without #<issue>: {}",
            added.trim()
        ));
    }
}

fn extract_comment<'a>(file: &str, line: &'a str) -> Option<&'a str> {
    let dash_comments = supports_dash_comment(file);
    let hash_comments = !rejects_hash_comment(file);
    let t = line.trim_start();
    if !t.starts_with("#[") && !t.starts_with("#!") {
        for pfx in ["//", "/*", "<!--"] {
            if let Some(rest) = t.strip_prefix(pfx) {
                return Some(rest);
            }
        }
        if t == "*" || t.starts_with("* ") || t.starts_with("*\t") {
            return Some(&t[1..]);
        }
        if hash_comments && let Some(rest) = t.strip_prefix('#') {
            return Some(rest);
        }
        if dash_comments && let Some(rest) = t.strip_prefix("--") {
            return Some(rest);
        }
    }
    let (mut sq, mut dq, mut bt, mut esc, b) = (false, false, false, false, line.as_bytes());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if esc {
            esc = false;
        } else if c == b'\\' && (sq || dq || bt) {
            esc = true;
        } else if c == b'"' && !sq && !bt {
            dq = !dq;
        } else if c == b'`' && !sq && !dq {
            if bt {
                bt = false;
            } else if has_closing_quote(b, i + 1, b'`') {
                bt = true;
            }
        } else if c == b'\'' && !dq && !bt {
            if sq {
                sq = false;
            } else if !is_rust_lifetime(b, i) && has_closing_quote(b, i + 1, b'\'') {
                sq = true;
            }
        } else if !sq && !dq && !bt {
            if b[i..].starts_with(b"//") || b[i..].starts_with(b"/*") {
                return Some(&line[i + 2..]);
            }
            if b[i..].starts_with(b"<!--") {
                return Some(&line[i + 4..]);
            }
            if dash_comments && b[i..].starts_with(b"--") && i > 0 && b[i - 1].is_ascii_whitespace()
            {
                return Some(&line[i + 2..]);
            }
            if hash_comments
                && c == b'#'
                && i > 0
                && b[i - 1].is_ascii_whitespace()
                && !matches!(b.get(i + 1), Some(b'[' | b'!'))
            {
                return Some(&line[i + 1..]);
            }
        }
        i += 1;
    }
    None
}

fn is_rust_lifetime(b: &[u8], i: usize) -> bool {
    let after = &b[i + 1..];
    let len = after
        .iter()
        .take_while(|&&ch| ch.is_ascii_alphanumeric() || ch == b'_')
        .count();
    len > 0 && after[0].is_ascii_alphabetic() && after.get(len) != Some(&b'\'')
}

fn has_closing_quote(b: &[u8], mut i: usize, quote: u8) -> bool {
    let mut esc = false;
    while i < b.len() {
        if esc {
            esc = false;
        } else if b[i] == b'\\' {
            esc = true;
        } else if b[i] == quote {
            return true;
        }
        i += 1;
    }
    false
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
