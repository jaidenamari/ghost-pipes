use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use clap::{ArgAction, Args, ValueEnum};
use serde::{Deserialize, Serialize};

use crate::{
    absolutize, atomic_write, checkout_root, diff_changed_paths, fnv1a_hex8, gp_state_dir, has_ext,
};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    #[value(alias = "spec")]
    Author,
    Oracle,
    Builder,
    Critic,
}

impl Role {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Author => "author",
            Self::Oracle => "oracle",
            Self::Builder => "builder",
            Self::Critic => "critic",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct TubeSpec {
    pub code: &'static str,
    pub name: &'static str,
    pub tier: &'static str,
    pub read_only_code: bool,
    pub skills: &'static str,
    pub stages: &'static str,
    /// Proof this tube demands on top of its skills, written into the bundle.
    pub rule: Option<&'static str>,
}

const fn t(
    code: &'static str,
    name: &'static str,
    tier: &'static str,
    read_only_code: bool,
    skills: &'static str,
    stages: &'static str,
) -> TubeSpec {
    TubeSpec {
        code,
        name,
        tier,
        read_only_code,
        skills,
        stages,
        rule: None,
    }
}

/// Written into every migration bundle, since a clean `up` alone never proves the way back.
const MIGRATION_RULE: &str = "\
Before closing, run the migration live on a disposable database of the target engine: `up -> down -> up`.

- After `down`, the schema and pre-existing rows match the state before the first `up`.
- After the second `up`, columns, constraints, indexes, and data invariants are identical to those after the first.
- Report the commands and both comparisons. A dry run, generated SQL, or a single `up` is not proof.";

pub const TUBES: &[TubeSpec] = &[
    t(
        "00",
        "design",
        "Tier-0 Read-Only",
        true,
        "write-plans",
        "intake->design->human-gate->spec",
    ),
    t(
        "01",
        "discovery",
        "Tier-0 Read-Only",
        true,
        "write-plans",
        "intake->scout->verify->report",
    ),
    t(
        "02",
        "surgical",
        "Tier-1 Fast Loop",
        false,
        "direct",
        "intake->oracle->build->verify",
    ),
    t(
        "03",
        "ui",
        "Visual Fidelity",
        false,
        "ui-validate",
        "intake->mock->human-gate->oracle->build->verify",
    ),
    t(
        "04",
        "core",
        "Property & Falsifier Swarms",
        false,
        "write-plans,proptest-praxis,mutation-challenger,root-and-branch",
        "intake->spec->oracle->build->verify->critic",
    ),
    TubeSpec {
        rule: Some(MIGRATION_RULE),
        ..t(
            "05",
            "migration",
            "Schema & Round-Trip",
            false,
            "real-boundary,root-and-branch",
            "intake->generate->apply->roundtrip->sync",
        )
    },
];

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
    (
        "security-audit",
        "Opt-in: refutation-first trust, SSRF & secret audit",
    ),
    (
        "perf-audit",
        "Opt-in: per-lane tail latency, pool & DDL audit",
    ),
];

const CORE_KEYWORDS: &[&str] = &[
    "core",
    "engine",
    "codec",
    "parser",
    "protocol",
    "runtime",
    "storage",
    "compiler",
    "vm",
    "crypto",
    "auth",
    "lock",
    "wal",
    "consensus",
    "merkle",
    "raft",
    "paxos",
    "btree",
    "mvcc",
    "sandbox",
    "policy",
];

/// Lowercase path fragments of pipeline definitions, which run with repo credentials.
const CI_MARKERS: &[&str] = &[
    ".github/workflows",
    ".github/actions",
    ".gitea/workflows",
    ".forgejo/workflows",
    ".gitlab-ci",
    ".gitlab/ci",
    ".circleci",
    ".buildkite",
    ".travis.y",
    "jenkinsfile",
    "azure-pipelines",
    "bitbucket-pipelines",
];

#[derive(Debug, Clone, Default, Args)]
pub struct WorkflowOpts {
    #[arg(long)]
    pub tube: Option<String>,
    #[arg(long, value_enum)]
    pub role: Option<Role>,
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
    pub tube: Option<String>,
    pub role: Option<Role>,
    pub workflows: Vec<String>,
    pub bundle_path: PathBuf,
    pub argv: Vec<String>,
}

#[must_use]
pub fn find_tube(name: &str) -> Option<&'static TubeSpec> {
    TUBES.iter().find(|spec| spec.name == name)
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
    let root = checkout_root(repo)?;
    diff_changed_paths(&root, rev)
}

#[must_use]
pub fn split_identifier_tokens(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for raw in input.split(|c: char| !c.is_ascii_alphanumeric()) {
        if raw.is_empty() {
            continue;
        }
        let b = raw.as_bytes();
        let mut start = 0;
        for i in 1..b.len() {
            let prev = b[i - 1];
            let cur = b[i];
            let next = b.get(i + 1).copied();
            let lower_to_upper =
                (prev.is_ascii_lowercase() || prev.is_ascii_digit()) && cur.is_ascii_uppercase();
            let acronym_end = prev.is_ascii_uppercase()
                && cur.is_ascii_uppercase()
                && next.is_some_and(|n| n.is_ascii_lowercase());
            if lower_to_upper || acronym_end {
                tokens.push(raw[start..i].to_ascii_lowercase());
                start = i;
            }
        }
        tokens.push(raw[start..].to_ascii_lowercase());
    }
    tokens
}

#[must_use]
pub fn is_ui_path(path: &str) -> bool {
    let norm = path.replace('\\', "/");
    if has_ext(&norm, &["html", "css", "scss", "tsx", "jsx"]) {
        return true;
    }
    norm.to_ascii_lowercase()
        .split('/')
        .any(|d| matches!(d, "page" | "site" | "theme"))
}

#[must_use]
pub fn is_migration_path(path: &str) -> bool {
    let lc = path.replace('\\', "/").to_ascii_lowercase();
    let file = lc.rsplit('/').next().unwrap_or(&lc);
    lc.split('/')
        .any(|s| matches!(s, "migrations" | "migration"))
        || has_ext(file, &["sql"])
        || lc.contains("prisma/schema.")
        || lc.contains("migration")
}

#[must_use]
pub fn is_boundary_path(path: &str) -> bool {
    let norm = path.replace('\\', "/");
    let lc = norm.to_ascii_lowercase();
    let file = lc.rsplit('/').next().unwrap_or(&lc);
    let compose = file.contains("compose") && has_ext(file, &["yml", "yaml"]);
    let pty_tok = split_identifier_tokens(&norm).iter().any(|tok| {
        tok == "pty" || tok.starts_with("pty") || (tok.ends_with("pty") && tok != "empty")
    });
    has_ext(file, &["service"])
        || lc.contains("cloud-init")
        || lc.split('/').any(|s| s == "deploy")
        || lc.contains("dockerfile")
        || CI_MARKERS.iter().any(|m| lc.contains(m))
        || compose
        || pty_tok
}

#[must_use]
pub fn path_floors(paths: &[String]) -> Vec<String> {
    let mut floors = Vec::new();
    if paths.iter().any(|p| is_ui_path(p)) {
        floors.push("ui-validate".into());
    }
    if paths
        .iter()
        .any(|p| is_boundary_path(p) || is_migration_path(p))
    {
        floors.push("real-boundary".into());
    }
    floors
}

#[must_use]
pub fn recommended_tube(paths: &[String]) -> &'static str {
    let is_core = |p: &str| {
        if is_boundary_path(p) {
            return true;
        }
        let norm = p.replace('\\', "/");
        let lc = norm.to_ascii_lowercase();
        if lc.split('/').any(|s| CORE_KEYWORDS.contains(&s)) {
            return true;
        }
        let file = norm.rsplit('/').next().unwrap_or(&norm);
        let stem = file.split('.').next().unwrap_or(file);
        split_identifier_tokens(stem)
            .iter()
            .any(|tok| CORE_KEYWORDS.contains(&tok.as_str()))
    };
    if paths.iter().any(|p| is_core(p)) {
        return "core";
    }
    if paths.iter().any(|p| is_migration_path(p)) {
        return "migration";
    }
    if paths.iter().any(|p| is_ui_path(p)) {
        return "ui";
    }
    "surgical"
}

/// Raises `declared` to the tube the diff demands under `recommended_tube` precedence, never lowers it.
#[must_use]
pub fn ratchet_tube(declared: Option<&'static TubeSpec>, paths: &[String]) -> &'static str {
    // Read-only tubes have no rank, so any diff outranks them.
    let rank = |name: &str| {
        ["surgical", "ui", "migration", "core"]
            .iter()
            .position(|t| *t == name)
    };
    let from_diff = recommended_tube(paths);
    declared
        .map(|t| t.name)
        .filter(|name| rank(name) > rank(from_diff))
        .unwrap_or(from_diff)
}

fn expand_tube(spec: &TubeSpec, role: Option<Role>) -> (&'static str, bool) {
    if spec.name == "core"
        && let Some(r) = role
    {
        return match r {
            Role::Author => ("write-plans", false),
            Role::Oracle => ("proptest-praxis", false),
            Role::Builder => ("proptest-praxis,root-and-branch", true),
            Role::Critic => ("mutation-challenger", true),
        };
    }
    (spec.skills, !spec.read_only_code)
}

pub fn resolve_tube_workflows(
    tube_name: Option<&str>,
    role: Option<Role>,
    explicit: &[String],
    paths: &[String],
    exact: bool,
) -> Result<(Option<String>, Vec<String>), String> {
    let mut out: Vec<String> = Vec::new();
    let mut push_uniq = |s: &str| {
        // `direct` names the empty shelf, so only an exact request keeps it beside other skills.
        if (exact || s != "direct") && !out.iter().any(|x| x == s) {
            out.push(s.into());
        }
    };
    let (mut allow_floors, mut active_tube) = (!exact, None);

    if let Some(tn) = tube_name {
        let spec = find_tube(tn).ok_or_else(|| format!("unknown tube '{tn}'"))?;
        active_tube = Some(spec.name.into());
        let (csv, fl_ok) = expand_tube(spec, role);
        for s in csv.split(',') {
            push_uniq(s);
        }
        allow_floors = allow_floors && fl_ok;
    }
    for item in explicit {
        if let Some(spec) = find_tube(item) {
            if active_tube.is_none() {
                active_tube = Some(spec.name.into());
            }
            let (csv, fl_ok) = expand_tube(spec, role);
            for s in csv.split(',') {
                push_uniq(s);
            }
            if spec.read_only_code && explicit.len() == 1 && tube_name.is_none() {
                allow_floors = allow_floors && fl_ok;
            }
        } else if CATALOG.iter().any(|(n, _)| n == item) {
            push_uniq(item);
        } else {
            return Err(format!("unknown workflow or tube '{item}'"));
        }
    }
    if allow_floors {
        for fl in path_floors(paths) {
            push_uniq(&fl);
        }
    }
    if out.is_empty() {
        out.push("direct".into());
    }
    Ok((active_tube, out))
}

pub fn resolve_workflows(
    explicit: &[String],
    paths: &[String],
    exact: bool,
) -> Result<Vec<String>, String> {
    resolve_tube_workflows(None, None, explicit, paths, exact).map(|(_, wf)| wf)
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

pub fn compile_bundle(
    gp_home: &Path,
    tube: Option<&str>,
    workflows: &[String],
) -> Result<String, String> {
    let read =
        |p: PathBuf| fs::read_to_string(&p).map_err(|e| format!("read {}: {e}", p.display()));
    let mut parts: Vec<String> = vec![read(gp_home.join("baseline/WORKER.md"))?.trim_end().into()];
    if let Some(spec) = tube.and_then(find_tube)
        && let Some(rule) = spec.rule
    {
        parts.push(format!("# Tube {} {}\n\n{rule}", spec.code, spec.name));
    }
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

fn push_positional(v: &mut Vec<String>, text: &str) {
    if text.starts_with('-') {
        v.push("--".into());
    }
    v.push(text.into());
}

pub fn prepare_imbue(
    gp_home: &Path,
    harness: Harness,
    resolved: &(Option<String>, Vec<String>),
    cwd: &Path,
    wf_opts: &WorkflowOpts,
    task: Option<&str>,
    bundle_out: Option<&Path>,
) -> Result<ImbuePlan, String> {
    let gp_home = absolutize(gp_home)?;
    let cwd = absolutize(cwd)?;
    let (tube, workflows) = (&resolved.0, &resolved.1);
    let bundle = compile_bundle(&gp_home, tube.as_deref(), workflows)?;
    let bundle_path = if let Some(p) = bundle_out {
        absolutize(p)?
    } else {
        let key = format!(
            "{}::{}::{}",
            gp_home.display(),
            tube.as_deref().unwrap_or("-"),
            workflows.join(",")
        );
        gp_state_dir()?
            .join("bundles")
            .join(format!("{}.md", fnv1a_hex8(&key)))
    };
    atomic_write(&bundle_path, bundle.as_bytes())?;
    let bstr = bundle_path.display().to_string();
    let sdir = absolutize(&gp_home.join("skills"))?.display().to_string();
    let cwd_s = cwd.display().to_string();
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
            add(&[
                "omp",
                "--cwd",
                &cwd_s,
                "--no-skills",
                "--append-system-prompt",
                &bstr,
            ]);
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
            if let Some(t) = task.filter(|t| !t.is_empty()) {
                push_positional(&mut v, t);
            }
        }
        Harness::Claude => {
            // Place variadic `--add-dir <directories...>` before `--append-system-prompt-file`
            // and guard the positional prompt with `--` so `--add-dir` never swallows `--task`.
            add(&[
                "claude",
                "--disable-slash-commands",
                "--add-dir",
                &sdir,
                "--append-system-prompt-file",
                &bstr,
            ]);
            if let Some(x) = m {
                add(&["--model", x]);
            }
            if let Some(x) = e {
                add(&["--effort", x]);
            }
            if let Some(t) = task.filter(|t| !t.is_empty()) {
                add(&["--", t]);
            }
        }
        Harness::Agy => {
            add(&["agy", "--mode", "auto", "--add-dir", &cwd_s]);
            if sdir != cwd_s {
                add(&["--add-dir", &sdir]);
            }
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
            if let Some(x) = e {
                let q = serde_json::to_string(x).map_err(|err| format!("effort: {err}"))?;
                add(&["-c", &format!("model_reasoning_effort={q}")]);
            }
            push_positional(&mut v, &inline());
        }
    }
    Ok(ImbuePlan {
        cwd,
        harness,
        tube: tube.clone(),
        role: wf_opts.role,
        workflows: workflows.clone(),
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
