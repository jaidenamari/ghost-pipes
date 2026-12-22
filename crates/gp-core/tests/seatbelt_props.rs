//! Properties of the profile compiler.
//!
//! Profiles are read back by a small SBPL reader that shares nothing with `gp_core`: it knows
//! parentheses, atoms and string literals, and accepts only the escapes `\\` and `\"`. What it
//! reads must be exactly the paths that went in. On macOS the kernel judges as well.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use gp_core::policy::{Layout, Phase, Policy, Tier, build_policy};
use gp_core::seatbelt::{SeatbeltError, compile_sbpl};
use proptest::collection::{btree_set, vec};
use proptest::prelude::*;
use proptest::sample::{Index, select};
use tempfile::TempDir;

const DEVICES: [&str; 6] = [
    "/dev/null",
    "/dev/zero",
    "/dev/tty",
    "/dev/dtracehelper",
    "/dev/urandom",
    "/dev/random",
];

// ---------------------------------------------------------------------------------------
// The reader
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum Expr {
    Atom(String),
    Text(String),
    List(Vec<Expr>),
}

/// Reads a whole profile: its top-level expressions, or what is malformed.
fn read_profile(source: &str) -> Result<Vec<Expr>, String> {
    let mut open: Vec<Vec<Expr>> = vec![Vec::new()];
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        let expr = match c {
            ' ' | '\n' => continue,
            '(' => {
                open.push(Vec::new());
                continue;
            }
            ')' => {
                let items = open.pop().expect("the bottom list is never popped");
                if open.is_empty() {
                    return Err("unbalanced `)`".to_owned());
                }
                Expr::List(items)
            }
            '"' => {
                let mut text = String::new();
                loop {
                    match chars.next() {
                        None => return Err("unterminated string".to_owned()),
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(escaped @ ('"' | '\\')) => text.push(escaped),
                            other => return Err(format!("unknown escape {other:?}")),
                        },
                        Some(c) if c.is_ascii_control() => return Err(format!("raw {c:?}")),
                        Some(c) => text.push(c),
                    }
                }
                Expr::Text(text)
            }
            c if c.is_ascii_alphanumeric() => {
                let mut atom = String::from(c);
                while let Some(c) =
                    chars.next_if(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '*'))
                {
                    atom.push(c);
                }
                Expr::Atom(atom)
            }
            other => return Err(format!("unexpected {other:?}")),
        };
        open.last_mut()
            .expect("the bottom list is never popped")
            .push(expr);
    }
    match open.len() {
        1 => Ok(open.remove(0)),
        _ => Err("unbalanced `(`".to_owned()),
    }
}

/// The paths a profile names, by the rule they are in.
#[derive(Debug, Default, PartialEq, Eq)]
struct Rules {
    allow_literal: BTreeSet<PathBuf>,
    allow_subpath: BTreeSet<PathBuf>,
    deny_literal: BTreeSet<PathBuf>,
    deny_subpath: BTreeSet<PathBuf>,
}

impl Rules {
    /// What the profile of `policy` has to say.
    fn of(policy: &Policy) -> Self {
        Self {
            allow_literal: DEVICES.iter().map(PathBuf::from).collect(),
            allow_subpath: policy
                .write
                .iter()
                .chain(&policy.scratch_write)
                .cloned()
                .collect(),
            deny_literal: policy.deny_write.clone(),
            deny_subpath: policy.deny_write.clone(),
        }
    }

    /// Reads `profile`, checking its preamble and that no `allow` follows a path `deny`.
    fn read(profile: &str) -> Self {
        let exprs = read_profile(profile).unwrap_or_else(|err| panic!("{err} in:\n{profile}"));
        let preamble = read_profile("(version 1)(allow default)(deny file-write*)").unwrap();
        assert!(exprs.starts_with(&preamble), "preamble of:\n{profile}");

        let mut rules = Self::default();
        let mut seen_deny = false;
        for rule in &exprs[preamble.len()..] {
            let Expr::List(items) = rule else {
                panic!("{rule:?} is not a rule in:\n{profile}");
            };
            let [Expr::Atom(verdict), Expr::Atom(operation), filters @ ..] = items.as_slice()
            else {
                panic!("{rule:?} is not a rule in:\n{profile}");
            };
            assert_eq!(operation, "file-write*", "{profile}");
            assert!(
                !filters.is_empty(),
                "a rule without a filter matches every path:\n{profile}"
            );
            for filter in filters {
                let Expr::List(parts) = filter else {
                    panic!("{filter:?} is not a filter in:\n{profile}");
                };
                let [Expr::Atom(kind), Expr::Text(path)] = parts.as_slice() else {
                    panic!("{filter:?} is not a filter in:\n{profile}");
                };
                let paths = match (verdict.as_str(), kind.as_str()) {
                    ("allow", "literal") => &mut rules.allow_literal,
                    ("allow", "subpath") => &mut rules.allow_subpath,
                    ("deny", "literal") => &mut rules.deny_literal,
                    ("deny", "subpath") => &mut rules.deny_subpath,
                    _ => panic!("unexpected {verdict} {kind} in:\n{profile}"),
                };
                paths.insert(PathBuf::from(path));
            }
            seen_deny |= verdict == "deny";
            assert!(
                verdict == "deny" || !seen_deny,
                "an allow after a deny overrides it:\n{profile}"
            );
        }
        rules
    }
}

// ---------------------------------------------------------------------------------------
// Generated policies
// ---------------------------------------------------------------------------------------

/// A path segment of any characters a profile can hold, rich in those that mean something to
/// SBPL.
fn segment() -> impl Strategy<Value = String> {
    let character = prop_oneof![
        3 => select(vec!['"', '\\', '(', ')', ' ', ';', '#', '\'', '|', '*', '$']),
        3 => select(vec!['a', 'B', '7', '.', '-', '_']),
        2 => select(vec!['é', '\u{301}', '日', '𝔘', '🦀', '\u{a0}', '\u{85}', '\u{202e}']),
        1 => any::<char>(),
    ];
    vec(character, 1..10)
        .prop_map(|chars| {
            chars
                .into_iter()
                .filter(|c| !c.is_ascii_control() && *c != '/')
                .collect::<String>()
        })
        .prop_filter("a name", |name| !matches!(name.as_str(), "" | "." | ".."))
}

fn valid_path() -> impl Strategy<Value = PathBuf> {
    vec(segment(), 1..5).prop_map(|names| Path::new("/").join(names.iter().collect::<PathBuf>()))
}

prop_compose! {
    fn valid_policy()(
        write in btree_set(valid_path(), 0..4),
        deny_write in btree_set(valid_path(), 0..4),
        scratch_write in proptest::option::of(valid_path()),
    ) -> Policy {
        Policy { read: write.clone(), write, deny_write, scratch_write }
    }
}

/// `policy` with `path` added to one of the three places a profile takes paths from.
fn plant(mut policy: Policy, place: usize, path: &Path) -> Policy {
    match place {
        0 => drop(policy.write.insert(path.to_path_buf())),
        1 => drop(policy.deny_write.insert(path.to_path_buf())),
        _ => policy.scratch_write = Some(path.to_path_buf()),
    }
    policy
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn a_profile_reads_back_as_the_exact_path_sets(policy in valid_policy()) {
        let profile = compile_sbpl(&policy).expect("valid paths compile");
        prop_assert_eq!(Rules::read(&profile), Rules::of(&policy));
        prop_assert_eq!(compile_sbpl(&policy.clone()), Ok(profile));
    }

    #[test]
    fn a_control_character_anywhere_is_refused(
        policy in valid_policy(),
        victim in valid_path(),
        at in any::<Index>(),
        control in prop_oneof![select(vec![0x00_u8, b'\n', b'\r']), 0x00..=0x1f_u8, Just(0x7f)],
        place in 0..3_usize,
    ) {
        let mut text = victim.to_str().expect("UTF-8").to_owned();
        let boundaries: Vec<usize> = (1..=text.len()).filter(|i| text.is_char_boundary(*i)).collect();
        text.insert(*at.get(&boundaries), char::from(control));
        let path = PathBuf::from(text);
        prop_assert_eq!(
            compile_sbpl(&plant(policy, place, &path)),
            Err(SeatbeltError::ControlCharacter { path })
        );
    }

    #[test]
    fn a_path_that_is_not_utf8_is_refused(policy in valid_policy(), place in 0..3_usize) {
        let path = PathBuf::from(OsStr::from_bytes(b"/caf\xe9"));
        prop_assert_eq!(
            compile_sbpl(&plant(policy, place, &path)),
            Err(SeatbeltError::NotUtf8 { path })
        );
    }
}

// ---------------------------------------------------------------------------------------
// Built policies
// ---------------------------------------------------------------------------------------

struct Lab {
    _tmp: TempDir,
    base: PathBuf,
    layout: Layout,
}

impl Lab {
    /// A main checkout, a worktree called `name`, a home and a scratch directory.
    fn new(name: &str) -> Self {
        let tmp = TempDir::new().expect("temp dir");
        let base = std::fs::canonicalize(tmp.path()).expect("canonical temp dir");
        let layout = Layout {
            repo_root: base.join("main"),
            worktree: base.join("trees").join(name),
            home_dir: base.join("home"),
            scratch_dir: Some(base.join("scratch")),
        };
        for dir in [
            &layout.repo_root.join(".git"),
            &layout.worktree.join("tests"),
            &layout.home_dir,
            &base.join("scratch"),
        ] {
            std::fs::create_dir_all(dir).expect("mkdir");
        }
        Self {
            _tmp: tmp,
            base,
            layout,
        }
    }

    fn policy(&self, tier: Tier, phase: Phase) -> Policy {
        let cartridge = common::cartridge(&["tests/**".to_owned()]);
        build_policy(tier, phase, Some(&cartridge), &self.layout).expect("a policy")
    }
}

#[test]
fn profile_structure_at_every_tier_and_phase() {
    let lab = Lab::new("feature");
    let (repo, worktree) = (lab.layout.repo_root.clone(), lab.layout.worktree.clone());
    let scratch = lab.base.join("scratch");
    let set = |paths: &[&PathBuf]| -> BTreeSet<PathBuf> {
        paths.iter().map(|path| (*path).clone()).collect()
    };
    for (tier, granted) in [
        (Tier::Tier0, set(&[])),
        (Tier::Tier1, set(&[&worktree, &scratch])),
        (Tier::Tier2, set(&[&worktree, &scratch, &repo])),
    ] {
        for phase in [Phase::Default, Phase::Build] {
            let rules = Rules::read(&compile_sbpl(&lab.policy(tier, phase)).expect("a profile"));
            assert_eq!(rules.allow_subpath, granted, "{tier:?} {phase:?}");
            assert_eq!(
                rules.allow_literal,
                set(&DEVICES.map(PathBuf::from).each_ref())
            );
            assert_eq!(rules.deny_literal, rules.deny_subpath, "{tier:?} {phase:?}");
            for name in ["cartridge.toml", "tests"] {
                assert_eq!(
                    rules.deny_subpath.contains(&worktree.join(name)),
                    phase == Phase::Build,
                    "{tier:?} {phase:?} {name}"
                );
            }
            if tier == Tier::Tier2 {
                assert!(rules.deny_subpath.contains(&repo.join(".git/hooks")));
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod live {
    use super::*;

    use std::process::Command;

    use crate::common::Shell;

    /// Writes the profile of `policy` where no caged program can reach it.
    fn install(lab: &Lab, policy: &Policy) -> PathBuf {
        let path = lab.base.join("profile.sb");
        std::fs::write(&path, compile_sbpl(policy).expect("a profile")).expect("write profile");
        path
    }

    #[test]
    fn sandbox_exec_accepts_the_profile_of_every_tier_and_phase() {
        let lab = Lab::new("feature");
        for tier in [Tier::Tier0, Tier::Tier1, Tier::Tier2] {
            for phase in [Phase::Default, Phase::Build] {
                let output = Command::new("/usr/bin/sandbox-exec")
                    .arg("-f")
                    .arg(install(&lab, &lab.policy(tier, phase)))
                    .arg("/usr/bin/true")
                    .output()
                    .expect("sandbox-exec starts");
                assert_eq!(
                    output.status.code(),
                    Some(0),
                    "{tier:?} {phase:?}: {output:?}"
                );
            }
        }
    }

    /// The kernel reads a hostile name as that name: writable inside it, nowhere else.
    #[test]
    fn a_hostile_worktree_name_grants_that_worktree_and_nothing_else() {
        for name in [
            r#"quo"te"#,
            r"back\slash",
            r"trailing\",
            "sp ace (paren) ;semi #hash",
            "été 日本 🦀",
            r#"x") (allow file-write*) (allow file-write* (subpath "y"#,
        ] {
            let lab = Lab::new(name);
            let profile = install(&lab, &lab.policy(Tier::Tier1, Phase::Build));
            let shell = Shell {
                cwd: &lab.layout.worktree,
                home: &lab.layout.home_dir,
                tmpdir: &lab.base.join("scratch"),
            };
            let write = r#"printf x > "$1""#;
            let inside = lab.layout.worktree.join("file");
            let run = shell.run(Some(&profile), write, &[&inside]);
            assert!(run.succeeded(), "{name}: {run:?}");
            for outside in [
                lab.base.join("file"),
                lab.base.join("trees/file"),
                lab.layout.repo_root.join("file"),
                lab.layout.worktree.join("tests/file"),
            ] {
                let run = shell.run(Some(&profile), write, &[&outside]);
                assert!(run.was_denied(), "{name}: {}: {run:?}", outside.display());
                assert!(!outside.exists(), "{name}: {}", outside.display());
            }
        }
    }
}
