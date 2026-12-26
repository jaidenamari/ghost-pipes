use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use clap::{ArgAction, Args, ValueEnum};
use serde::{Deserialize, Serialize};

use crate::{atomic_write, fnv1a_hex8, git, gp_state_dir, has_ext};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Harness {
    Omp,
    Agy,
    Claude,
    Codex,
}

impl Harness {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Omp => "omp",
            Self::Agy => "agy",
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
}

pub const CATALOG: &[(&str, &str)] = &[
    ("direct", "Universal baseline/WORKER.md laws only"),
    (
        "proptest-praxis",
        "Refinement models and stateful property tests",
    ),
    (
        "mutation-challenger",
        "Semantic probes for mutation adequacy",
    ),
    (
        "root-and-branch",
        "Upslope defect tracing and sibling closure",
    ),
    ("write-plans", "Cold-executor plans with causal links"),
    (
        "ui-validate",
        "Isolated headless --mute-audio browser checks",
    ),
    (
        "real-boundary",
        "Real PTY, OS userland, service & window checks",
    ),
];

#[derive(Debug, Clone, Default, Args)]
pub struct WorkflowOpts {
    #[arg(long = "workflow", action = ArgAction::Append)]
    pub workflows: Vec<String>,
    #[arg(long = "for", num_args = 1.., action = ArgAction::Append)]
    pub for_paths: Vec<String>,
    #[arg(long)]
    pub model: Option<String>,
    #[arg(long)]
    pub effort: Option<String>,
    #[arg(long)]
    pub exact: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImbuePlan {
    pub cwd: PathBuf,
    pub harness: Harness,
    pub workflows: Vec<String>,
    pub bundle_path: PathBuf,
    pub argv: Vec<String>,
}

#[must_use]
pub fn parse_workflow_csv(inputs: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for s in inputs {
        out.extend(
            s.split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(Into::into),
        );
    }
    out
}

pub fn diff_paths(repo: &Path, rev: &str) -> Result<Vec<String>, String> {
    let raw = git(repo, &["diff", "--name-only", rev])?;
    Ok(raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(Into::into)
        .collect())
}

#[must_use]
pub fn is_ui_path(path: &str) -> bool {
    let norm = path.replace('\\', "/");
    if has_ext(&norm, &["html", "css", "scss", "tsx", "jsx"]) {
        return true;
    }
    let lc = norm.to_ascii_lowercase();
    let mut parts = lc.split('/').rev();
    parts.next();
    parts.any(|d| matches!(d, "page" | "site" | "theme"))
}

#[must_use]
pub fn is_boundary_path(path: &str) -> bool {
    let lc = path.replace('\\', "/").to_ascii_lowercase();
    let file = lc.rsplit('/').next().unwrap_or(&lc);
    let compose = file.contains("compose") && has_ext(file, &["yml", "yaml"]);
    has_ext(file, &["service"])
        || lc.contains("cloud-init")
        || lc.starts_with("deploy/")
        || lc.contains("/deploy/")
        || lc.contains("dockerfile")
        || compose
        || lc.replace("empty", "").contains("pty")
}

#[must_use]
pub fn path_floors(paths: &[String]) -> Vec<String> {
    let mut floors = Vec::new();
    if paths.iter().any(|p| is_ui_path(p)) {
        floors.push("ui-validate".into());
    }
    if paths.iter().any(|p| is_boundary_path(p)) {
        floors.push("real-boundary".into());
    }
    floors
}

pub fn resolve_workflows(
    explicit: &[String],
    paths: &[String],
    exact: bool,
) -> Result<Vec<String>, String> {
    for wf in explicit {
        if !CATALOG.iter().any(|(n, _)| n == wf) {
            return Err(format!("unknown workflow '{wf}'"));
        }
    }
    let mut out = Vec::new();
    for wf in explicit {
        if (exact || wf != "direct") && !out.contains(wf) {
            out.push(wf.clone());
        }
    }
    if !exact {
        for fl in path_floors(paths) {
            if !out.contains(&fl) {
                out.push(fl);
            }
        }
    }
    if out.is_empty() {
        out.push("direct".into());
    }
    Ok(out)
}

#[must_use]
pub fn rewrite_skill_references(content: &str, gp_home: &Path, skill: &str) -> String {
    let sroot = gp_home.join("skills");
    let refs = format!("{}/", sroot.join(skill).join("references").display());
    let skills = format!("{}/", sroot.display());
    let (bytes, mut out, mut i) = (
        content.as_bytes(),
        String::with_capacity(content.len() + 256),
        0,
    );
    while i < bytes.len() {
        let p = if i == 0 { b' ' } else { bytes[i - 1] };
        let ok = !matches!(p, b'/' | b'_' | b'-') && !p.is_ascii_alphanumeric();
        if ok && content[i..].starts_with("references/") {
            out.push_str(&refs);
            i += 11;
        } else if content[i..].starts_with("(../") {
            out.push('(');
            out.push_str(&skills);
            i += 4;
        } else if let Some(ch) = content[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

pub fn compile_bundle(gp_home: &Path, workflows: &[String]) -> Result<String, String> {
    let read =
        |p: PathBuf| fs::read_to_string(&p).map_err(|e| format!("read {}: {e}", p.display()));
    let mut parts: Vec<String> = vec![read(gp_home.join("baseline/WORKER.md"))?.trim_end().into()];
    for wf in workflows.iter().filter(|w| w.as_str() != "direct") {
        let raw = read(gp_home.join("skills").join(wf).join("SKILL.md"))?;
        parts.push(
            rewrite_skill_references(&raw, gp_home, wf)
                .trim_end()
                .into(),
        );
    }
    Ok(format!("{}\n", parts.join("\n\n---\n\n")))
}

pub fn prepare_imbue(
    gp_home: &Path,
    harness: Harness,
    workflows: &[String],
    cwd: &Path,
    wf_opts: &WorkflowOpts,
    task: Option<&str>,
    bundle_out: Option<&Path>,
) -> Result<ImbuePlan, String> {
    let bundle = compile_bundle(gp_home, workflows)?;
    let bundle_path = if let Some(p) = bundle_out {
        p.to_path_buf()
    } else {
        let key = format!("{}::{}", gp_home.display(), workflows.join(","));
        gp_state_dir()?
            .join("bundles")
            .join(format!("{}.md", fnv1a_hex8(&key)))
    };
    atomic_write(&bundle_path, bundle.as_bytes())?;
    let (bstr, sdir, cwd_s) = (
        bundle_path.display().to_string(),
        gp_home.join("skills").display().to_string(),
        cwd.display().to_string(),
    );
    let (m, e) = (wf_opts.model.as_deref(), wf_opts.effort.as_deref());
    let inline = || {
        let head = format!("# Ghost Pipes Bundle ({bstr})\n\n{}", bundle.trim_end());
        match task.map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => format!("{head}\n\n---\n\n# Task\n\n{t}"),
            None => head,
        }
    };
    let mut v = Vec::new();
    let mut add = |xs: &[&str]| v.extend(xs.iter().map(|s| (*s).to_string()));
    match harness {
        Harness::Omp => {
            add(&["omp", "--no-skills", "--append-system-prompt", &bstr]);
            for wf in workflows.iter().filter(|w| w.as_str() != "direct") {
                add(&[
                    "--skill",
                    &gp_home.join("skills").join(wf).display().to_string(),
                ]);
            }
            if let Some(x) = m {
                add(&["--model", x]);
            }
            if let Some(x) = e {
                add(&["--thinking", x]);
            }
            if let Some(t) = task {
                v.push(t.into());
            }
        }
        Harness::Claude => {
            add(&[
                "claude",
                "--disable-slash-commands",
                "--append-system-prompt-file",
                &bstr,
                "--add-dir",
                &sdir,
            ]);
            if let Some(x) = m {
                add(&["--model", x]);
            }
            if let Some(x) = e {
                add(&["--effort", x]);
            }
            if let Some(t) = task {
                v.push(t.into());
            }
        }
        Harness::Agy => {
            add(&["agy", "--mode", "auto", "--add-dir", &sdir]);
            if let Some(x) = m {
                add(&["--model", x]);
            }
            if let Some(x) = e {
                add(&["--effort", x]);
            }
            add(&["-i", &inline()]);
        }
        Harness::Codex => {
            add(&["codex", "-C", &cwd_s]);
            if let Some(x) = m {
                add(&["-m", x]);
            }
            v.push(inline());
        }
    }
    Ok(ImbuePlan {
        cwd: cwd.to_path_buf(),
        harness,
        workflows: workflows.to_vec(),
        bundle_path,
        argv: v,
    })
}

pub fn exec_in_place(argv: &[String], cwd: &Path) -> Result<(), String> {
    let Some((prog, rest)) = argv.split_first() else {
        return Err("empty argv".into());
    };
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(format!(
            "exec {prog}: {}",
            Command::new(prog).args(rest).current_dir(cwd).exec()
        ))
    }
    #[cfg(not(unix))]
    {
        let st = Command::new(prog)
            .args(rest)
            .current_dir(cwd)
            .status()
            .map_err(|e| format!("spawn {prog}: {e}"))?;
        std::process::exit(st.code().unwrap_or(1));
    }
}
