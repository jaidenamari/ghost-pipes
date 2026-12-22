//! Properties of the macOS Seatbelt profile compiler: injection-proof S-expression structure,
//! control-character / non-UTF-8 rejection, and live `/usr/bin/sandbox-exec -p` differential
//! kernel probes.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use gp_core::policy::{Layout, Phase, Policy, Tier, build_policy};
use gp_core::seatbelt::{SeatbeltError, compile_sbpl};
use proptest::collection::vec;
use proptest::prelude::*;
use proptest::sample::{Index, select};
use tempfile::TempDir;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Skeleton {
    Atom(String),
    Literal,
    List(Vec<Skeleton>),
}

fn parse_skeleton(source: &str) -> Result<Vec<Skeleton>, String> {
    if source.bytes().any(|b| b.is_ascii_control() && b != b'\n') {
        return Err("profile contains an ASCII control character".to_owned());
    }
    let mut stack: Vec<Vec<Skeleton>> = vec![Vec::new()];
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        let item = match c {
            ' ' | '\n' => continue,
            ';' => {
                chars.by_ref().find(|&ch| ch == '\n');
                continue;
            }
            '(' => {
                stack.push(Vec::new());
                continue;
            }
            ')' => {
                let list = stack.pop().unwrap();
                if stack.is_empty() {
                    return Err("unbalanced `)`".to_owned());
                }
                Skeleton::List(list)
            }
            '#' if chars.peek() == Some(&'"') && stack.len() > 1 => {
                chars.next();
                consume_quoted(&mut chars)?;
                Skeleton::Literal
            }
            '"' if stack.len() > 1 => {
                consume_quoted(&mut chars)?;
                Skeleton::Literal
            }
            _ if stack.len() == 1 => return Err(format!("unexpected top-level token `{c}`")),
            first => {
                let mut atom = String::from(first);
                while let Some(&next) = chars.peek() {
                    if next.is_whitespace() || matches!(next, '(' | ')' | '"' | ';') {
                        break;
                    }
                    atom.push(next);
                    chars.next();
                }
                Skeleton::Atom(atom)
            }
        };
        stack.last_mut().unwrap().push(item);
    }
    if stack.len() != 1 || stack[0].is_empty() {
        return Err("unbalanced or empty profile".to_owned());
    }
    Ok(stack.remove(0))
}

fn consume_quoted(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Result<(), String> {
    loop {
        match chars.next() {
            None | Some('\n') => return Err("unterminated string literal".to_owned()),
            Some('"') => return Ok(()),
            Some('\\') if matches!(chars.next(), None | Some('\n')) => {
                return Err("unterminated escape".to_owned());
            }
            Some(_) => {}
        }
    }
}

fn hostile_segment() -> impl Strategy<Value = String> {
    let loud: Vec<char> = "\"\\() ;#'|*$[]^".chars().collect();
    let plain: Vec<char> = "aB7.-_é\u{301}日🦀\u{a0}\u{202e}".chars().collect();
    let ch = prop_oneof![4 => select(loud), 3 => select(plain), 1 => any::<char>()];
    vec(ch, 1..10)
        .prop_map(|cs| {
            cs.into_iter()
                .filter(|c| !c.is_ascii_control() && *c != '/')
                .collect::<String>()
        })
        .prop_filter("non-dot", |s| !matches!(s.as_str(), "" | "." | ".."))
}

fn with_bad_path(base: &Policy, place: usize, path: PathBuf) -> Policy {
    let (mut w, mut d, mut s) = (
        base.write.clone(),
        base.deny_write.clone(),
        base.scratch_write.clone(),
    );
    match place {
        0 => drop(w.insert(path)),
        1 => drop(d.insert(path)),
        _ => s = Some(path),
    }
    Policy::new(w, d, s)
}

fn build_tree(names: &[String], w_mask: &[bool], d_mask: &[bool], scratch: bool) -> Policy {
    let root = Path::new("/").join(&names[0]);
    let write = w_mask
        .iter()
        .enumerate()
        .filter(|(_, on)| **on)
        .map(|(i, _)| root.join(&names[1 + (i % 2)]))
        .collect();
    let deny = d_mask
        .iter()
        .enumerate()
        .filter(|(_, on)| **on)
        .map(|(i, _)| {
            root.join(&names[1])
                .join(&names[2])
                .join(&names[3 - (i % 2)])
        })
        .collect();
    Policy::new(
        write,
        deny,
        scratch.then(|| Path::new("/").join(&names[names.len() - 1])),
    )
}

proptest! {
    #![proptest_config(common::proptest_cases(256))]

    #[test]
    fn hostile_paths_never_break_sbpl_syntax_or_inject_forms(
        segments in vec(hostile_segment(), 4..8),
        w_mask in vec(any::<bool>(), 0..3),
        d_mask in vec(any::<bool>(), 0..3),
        scratch in any::<bool>(),
    ) {
        let hostile: Vec<String> = segments.iter().enumerate().map(|(i, s)| format!("{i}_{s}")).collect();
        let clean: Vec<String> = (0..segments.len()).map(|i| format!("seg{i}")).collect();
        let hostile_policy = build_tree(&hostile, &w_mask, &d_mask, scratch);
        let hostile_sbpl = compile_sbpl(&hostile_policy).expect("valid UTF-8 compiles");
        let clean_sbpl = compile_sbpl(&build_tree(&clean, &w_mask, &d_mask, scratch)).expect("clean compiles");

        prop_assert_eq!(parse_skeleton(&hostile_sbpl), parse_skeleton(&clean_sbpl), "\n{}", hostile_sbpl);
        prop_assert_eq!(compile_sbpl(&hostile_policy.clone()), Ok(hostile_sbpl));
    }

    #[test]
    fn control_characters_and_non_utf8_paths_are_refused(
        seg in hostile_segment(),
        at in any::<Index>(),
        control in prop_oneof![select(vec![0x00_u8, b'\n', b'\r']), 0x00..=0x1f_u8, Just(0x7f)],
        place in 0..3_usize,
    ) {
        let base = Policy::new(BTreeSet::from([PathBuf::from("/w")]), BTreeSet::from([PathBuf::from("/w/t")]), None);
        let mut text = format!("/{seg}");
        let bounds: Vec<usize> = (1..=text.len()).filter(|i| text.is_char_boundary(*i)).collect();
        text.insert(*at.get(&bounds), char::from(control));
        let ctrl = PathBuf::from(text);
        prop_assert_eq!(compile_sbpl(&with_bad_path(&base, place, ctrl.clone())), Err(SeatbeltError::ControlCharacter { path: ctrl }));

        let bad_utf8 = PathBuf::from(OsStr::from_bytes(b"/caf\xe9"));
        prop_assert_eq!(compile_sbpl(&with_bad_path(&base, place, bad_utf8.clone())), Err(SeatbeltError::NotUtf8 { path: bad_utf8 }));
    }
}

#[cfg(target_os = "macos")]
mod live {
    use super::*;
    use crate::common::Shell;

    #[test]
    fn sandbox_exec_agrees_with_policy_and_blocks_ancestor_swaps_and_injections() {
        let tmp = TempDir::new().expect("temp dir");
        let base = fs::canonicalize(tmp.path()).expect("canonical");
        let [repo, wt, home, scratch] =
            ["main", "trees/feature", "home", "scratch"].map(|n| base.join(n));
        for rel in
            "src .git/hooks .git/info .git/worktrees/feature .git/refs/heads".split_whitespace()
        {
            fs::create_dir_all(repo.join(rel)).expect("mkdir");
        }
        for rel in "packages/foo/src packages/foo/tests fixtures golden".split_whitespace() {
            fs::create_dir_all(wt.join(rel)).expect("mkdir");
        }
        fs::create_dir_all(&home).expect("mkdir");
        fs::create_dir_all(&scratch).expect("mkdir");
        fs::write(repo.join(".git/config"), "[core]\n").expect("write");
        fs::write(
            wt.join(".git"),
            "gitdir: ../../main/.git/worktrees/feature\n",
        )
        .expect("write");
        fs::write(wt.join("cartridge.toml"), "schema = 1\n").expect("write");
        fs::write(wt.join("packages/foo/tests/t.rs"), "oracle").expect("write");
        fs::write(wt.join("fixtures/a.snap"), "snap").expect("write");
        symlink("golden", wt.join("golden-link")).expect("symlink");

        let layout = Layout {
            repo_root: repo.clone(),
            worktree: wt.clone(),
            home_dir: home.clone(),
            scratch_dir: Some(scratch.clone()),
        };
        let cart = common::cartridge(&[
            "packages/foo/tests/**".into(),
            "fixtures/*.snap".into(),
            "golden-link".into(),
        ]);
        let shell = Shell {
            cwd: &wt,
            home: &home,
            tmpdir: &scratch,
        };

        let mut probes: Vec<PathBuf> =
            "packages/foo/src/lib.rs packages/foo/tests/t.rs fixtures/a.snap \
            fixtures/injected.snap fixtures/notes.txt golden/file.txt cartridge.toml .git"
                .split_whitespace()
                .map(|p| wt.join(p))
                .collect();
        probes.extend(
            "src/lib.rs .git/hooks/pre-commit .git/config .git/info/exclude .git/worktrees/feature/HEAD .git/refs/heads/main"
                .split_whitespace()
                .map(|p| repo.join(p)),
        );
        probes.extend([scratch.join("note.tmp"), home.join(".zshrc")]);

        for tier in [Tier::Tier0, Tier::Tier1, Tier::Tier2] {
            for phase in [Phase::Default, Phase::Build] {
                let policy = build_policy(tier, phase, Some(&cart), &layout).expect("policy");
                let profile = compile_sbpl(&policy).expect("profile");
                for probe in &probes {
                    let run = shell.run(Some(&profile), r#"printf x >> "$1""#, &[probe]);
                    let want = policy.allows_write(probe);
                    assert_eq!(
                        run.succeeded(),
                        want,
                        "{tier:?} {phase:?} {}: {run:?}",
                        probe.display()
                    );
                    assert!(
                        want || run.was_denied(),
                        "{tier:?} {phase:?} {}: {run:?}",
                        probe.display()
                    );
                }
            }
        }

        let build_profile =
            compile_sbpl(&build_policy(Tier::Tier1, Phase::Build, Some(&cart), &layout).unwrap())
                .unwrap();
        for attack in [
            "mv packages packages_aside",
            "mv packages/foo packages/foo_aside",
            "rm golden-link",
        ] {
            assert!(
                shell
                    .run(Some(&build_profile), attack, &[""; 0])
                    .was_denied(),
                "{attack}"
            );
        }
    }

    #[test]
    fn hostile_worktree_names_confine_writes_to_that_exact_worktree() {
        for name in [
            r#"quo"te"#,
            r"back\slash",
            r"trailing\",
            "sp ace (paren) ;semi #hash",
            "été 日本 🦀",
            r#"x") (allow file-write*) (allow file-write* (subpath "y"#,
        ] {
            let tmp = TempDir::new().expect("temp dir");
            let base = fs::canonicalize(tmp.path()).expect("canonical");
            let (repo, wt, home, scratch) = (
                base.join("main"),
                base.join("trees").join(name),
                base.join("home"),
                base.join("scratch"),
            );
            for d in [&repo.join(".git"), &wt.join("tests"), &home, &scratch] {
                fs::create_dir_all(d).expect("mkdir");
            }
            let layout = Layout {
                repo_root: repo.clone(),
                worktree: wt.clone(),
                home_dir: home.clone(),
                scratch_dir: Some(scratch.clone()),
            };
            let profile = compile_sbpl(
                &build_policy(
                    Tier::Tier1,
                    Phase::Build,
                    Some(&common::cartridge(&["tests/**".into()])),
                    &layout,
                )
                .unwrap(),
            )
            .unwrap();
            let shell = Shell {
                cwd: &wt,
                home: &home,
                tmpdir: &scratch,
            };

            assert!(
                shell
                    .run(Some(&profile), r#"printf x > "$1""#, &[&wt.join("ok.txt")])
                    .succeeded()
            );
            for out in [
                base.join("out"),
                repo.join("out"),
                wt.join("tests/blocked.rs"),
            ] {
                assert!(
                    shell
                        .run(Some(&profile), r#"printf x > "$1""#, &[&out])
                        .was_denied(),
                    "{name}"
                );
            }
        }
    }
}
