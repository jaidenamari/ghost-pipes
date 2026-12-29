//! `gp link` and `gp doctor`: the live skill shelf and its symlinks.

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, io};

use crate::deslop::{capture, env_path, failed, locate};
use crate::{DoctorArgs, DoctorCheck, DoctorReport, LinkArgs, LinkReport};

const TARGETS: [(&str, &str); 3] = [
    ("omp_links", ".omp/agent/skills"),
    ("claude_links", ".claude/skills"),
    ("codex_links", ".codex/skills"),
];

struct Shelf {
    home: PathBuf,
    dir: PathBuf,
    skills: Vec<String>,
}

fn resolve(skills_dir: Option<&Path>, home: Option<&Path>) -> Result<Shelf, String> {
    let home = home.map(Path::to_path_buf).or_else(|| env_path("HOME"));
    let home = home.ok_or("HOME is not set; pass --home")?;
    let dir = skills_dir
        .map(Path::to_path_buf)
        .or_else(|| env_path("GP_SKILLS_DIR"));
    let dir = dir.or_else(beside_executable);
    let dir = dir.unwrap_or_else(|| home.join("Development/ghost-pipes/skills"));
    let dir = dir.canonicalize().map_err(failed(dir.display()))?;
    let skills = skills_in(&dir);
    if skills.is_empty() {
        return Err(format!("no <skill>/SKILL.md under {}", dir.display()));
    }
    Ok(Shelf { home, dir, skills })
}

fn beside_executable() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?.canonicalize().ok()?;
    let mut shelves = exe.ancestors().skip(1).map(|dir| dir.join("skills"));
    shelves.find(|dir| !skills_in(dir).is_empty())
}

/// Sorted names of the immediate children of `dir` that hold a `SKILL.md`.
fn skills_in(dir: &Path) -> Vec<String> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let skills = entries.filter(|entry| entry.path().join("SKILL.md").is_file());
    let mut names: Vec<_> = skills
        .filter_map(|dir| dir.file_name().into_string().ok())
        .collect();
    names.sort_unstable();
    names
}

pub fn run_link(args: &LinkArgs) -> Result<LinkReport, String> {
    let shelf = resolve(args.skills_dir.as_deref(), args.home.as_deref())?;
    let targets = TARGETS.map(|(_, rel)| shelf.home.join(rel));
    let (mut linked, mut errors) = (0, Vec::new());
    for target in &targets {
        fs::create_dir_all(target).map_err(failed(target.display()))?;
        for skill in &shelf.skills {
            let link = target.join(skill);
            match relink(&shelf.dir.join(skill), &link, args.force) {
                Ok(()) => linked += 1,
                Err(err) => errors.push(format!("{}: {err}", link.display())),
            }
        }
    }
    Ok(LinkReport {
        ok: errors.is_empty(),
        skills_dir: shelf.dir.display().to_string(),
        skills: shelf.skills,
        targets: targets.map(|target| target.display().to_string()).to_vec(),
        linked,
        errors,
    })
}

fn relink(source: &Path, link: &Path, force: bool) -> io::Result<()> {
    match fs::symlink_metadata(link) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
        Ok(meta) if meta.is_symlink() => fs::remove_file(link)?,
        // A target dir that itself links to the shelf would make --force delete the skill sources.
        Ok(_) if source.starts_with(link.canonicalize()?) => {
            return Err(io::Error::other(
                "is the skill source itself, not replacing it",
            ));
        }
        Ok(_) if !force => return Err(io::Error::other("not a symlink; --force replaces it")),
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(link)?,
        Ok(_) => fs::remove_file(link)?,
    }
    symlink(source, link)
}

pub fn run_doctor(args: &DoctorArgs) -> Result<DoctorReport, String> {
    let deslop = locate(args.deslop_bin.as_deref())?;
    let Shelf { home, dir, skills } = resolve(args.skills_dir.as_deref(), args.home.as_deref())?;
    let mut checks = vec![
        version_check("git", Path::new("git")),
        check(
            "skills_shelf",
            true,
            format!("{} skills in {}", skills.len(), dir.display()),
        ),
    ];
    // Passes when no skill is a problem in `place`; otherwise names the ones that are.
    let survey = |name, place: &Path, problem, is_problem: &dyn Fn(&str) -> bool| {
        let mut bad = skills.clone();
        bad.retain(|skill| is_problem(skill));
        let (ok, place) = (bad.is_empty(), place.display());
        let problems = format!("{place} {problem}: {}", bad.join(", "));
        check(name, ok, if ok { place.to_string() } else { problems })
    };
    for (name, rel) in TARGETS {
        let target = home.join(rel);
        let is_broken = |skill: &str| !is_live_link(&target.join(skill), &dir.join(skill));
        checks.push(survey(name, &target, "not linked", &is_broken));
    }
    let trunk = home.join(".gemini/config/skills");
    let is_stray = |skill: &str| fs::symlink_metadata(trunk.join(skill)).is_ok();
    let trunk_check = survey("gemini_trunk_clean", &trunk, "must not hold", &is_stray);
    checks.push(trunk_check);
    checks.push(match deslop {
        Some(bin) => version_check("deslop_please", &bin),
        None => check("deslop_please", true, "optional (not found)".to_owned()),
    });
    Ok(DoctorReport {
        ok: checks.iter().all(|check| check.ok),
        checks,
    })
}

fn check(name: &str, ok: bool, detail: String) -> DoctorCheck {
    let name = name.to_owned();
    DoctorCheck { name, ok, detail }
}

fn version_check(name: &str, bin: &Path) -> DoctorCheck {
    let version = capture(Command::new(bin).arg("--version"));
    let ok = version.is_ok();
    let detail = version.unwrap_or_else(|err| err);
    check(name, ok, detail.trim().to_owned())
}

fn is_live_link(link: &Path, source: &Path) -> bool {
    let resolved = |path: &Path| path.canonicalize().ok();
    link.is_symlink() && resolved(link).is_some_and(|target| Some(target) == resolved(source))
}
