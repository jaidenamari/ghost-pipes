//! Path containment invariants: a resolved cartridge path stays under the repo root.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use gp_core::paths::{PathError, PathRejection, resolve_contained_path};
use proptest::collection::vec;
use proptest::prelude::*;
use proptest::sample::{Index, select};
use tempfile::TempDir;

fn lexical_model(raw: &str) -> Result<Vec<&str>, PathRejection> {
    if raw.is_empty() {
        return Err(PathRejection::Empty);
    }
    if raw.contains('\0') {
        return Err(PathRejection::NulByte);
    }
    if raw.starts_with('/') {
        return Err(PathRejection::Absolute);
    }
    let mut stack = Vec::new();
    for segment in raw.split('/') {
        match segment {
            ".." if stack.pop().is_none() => return Err(PathRejection::ParentEscape),
            "" | "." | ".." => {}
            name => stack.push(name),
        }
    }
    Ok(stack)
}

fn refused(raw: &str, reason: PathRejection) -> PathError {
    PathError {
        raw: raw.to_owned(),
        reason,
    }
}

struct Lab {
    _tmp: TempDir,
    root: PathBuf,
    root_c: PathBuf,
    outside_c: PathBuf,
}

impl Lab {
    fn new() -> Self {
        let tmp = TempDir::new().expect("temp dir");
        let (root, outside) = (tmp.path().join("root"), tmp.path().join("outside"));
        fs::create_dir(&root).expect("mkdir root");
        fs::create_dir(&outside).expect("mkdir outside");
        fs::write(outside.join("secret.txt"), "secret").expect("write");
        Self {
            root_c: fs::canonicalize(&root).unwrap(),
            outside_c: fs::canonicalize(&outside).unwrap(),
            root,
            _tmp: tmp,
        }
    }

    fn dir(&self, rel: &str) -> &Self {
        fs::create_dir_all(self.root.join(rel)).expect("mkdir");
        self
    }

    fn file(&self, rel: &str) -> &Self {
        fs::write(self.root.join(rel), rel).expect("write");
        self
    }

    fn link(&self, rel: &str, target: impl AsRef<Path>) -> &Self {
        symlink(target, self.root.join(rel)).expect("symlink");
        self
    }

    fn resolve(&self, raw: &str) -> Result<(PathBuf, PathBuf), PathError> {
        resolve_contained_path(&self.root, raw).map(|p| (p.relative, p.absolute))
    }

    fn inside(&self, relative: &str, physical: &str) -> (PathBuf, PathBuf) {
        (PathBuf::from(relative), self.root_c.join(physical))
    }
}

const SEGMENTS: &[&str] = &[
    ".", "..", "", "a", "b", "c.txt", "d", "f.txt", "top.txt", "new", "x y", "...", "..x", "x..",
    ".hidden", "~",
];
const NAMES: &[&str] = &["a", "b", "c", "d", "e"];
const QUERY_SEGMENTS: &[&str] = &["a", "b", "c", "d", "e", "a", "b", "c", "new", ".", "..", ""];

fn plain_lab() -> Lab {
    let lab = Lab::new();
    lab.dir("a/b")
        .dir("d")
        .file("a/b/c.txt")
        .file("a/f.txt")
        .file("top.txt");
    lab
}

fn raw_path(segments: &'static [&'static str]) -> impl Strategy<Value = String> {
    (
        vec(select(segments), 0..8),
        prop_oneof![5 => Just(""), 1 => Just("/"), 1 => Just("//")],
        prop_oneof![3 => Just(""), 1 => Just("/")],
    )
        .prop_map(|(s, l, t)| format!("{l}{}{t}", s.join("/")))
}

proptest! {
    #![proptest_config(common::proptest_cases(256))]

    #[test]
    fn lexical_model_and_missing_root_verdicts(raw in raw_path(SEGMENTS)) {
        let lab = plain_lab();
        let got = resolve_contained_path(&lab.root, &raw);
        let nowhere = resolve_contained_path(Path::new("/nonexistent-ghost-pipes-root/never"), &raw);
        match lexical_model(&raw) {
            Err(reason) => {
                prop_assert_eq!(got, Err(refused(&raw, reason.clone())));
                prop_assert_eq!(nowhere, Err(refused(&raw, reason)));
            }
            Ok(stack) => {
                prop_assert_eq!(nowhere, Err(refused(&raw, PathRejection::RootUnavailable { kind: io::ErrorKind::NotFound })));
                let relative: PathBuf = stack.iter().collect();
                let path = got.map_err(|e| TestCaseError::fail(format!("{raw:?}: {e:?}")))?;
                prop_assert_eq!((&path.relative, &path.absolute), (&relative, &lab.root_c.join(&relative)));
                if let Ok(by_os) = fs::canonicalize(lab.root.join(&raw)) {
                    prop_assert_eq!(&by_os, &path.absolute);
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
enum Target {
    Earlier(Index),
    Root,
    OutsideDir,
    OutsideFile,
    OutsideBack,
    MissingInside,
    MissingOutside,
}

#[derive(Debug, Clone)]
enum Make {
    Dir,
    File,
    Link { target: Target, relative: bool },
}

#[derive(Debug, Clone)]
struct Op {
    parent: Index,
    name: &'static str,
    make: Make,
}

const TARGETS: [Target; 6] = [
    Target::Root,
    Target::OutsideDir,
    Target::OutsideFile,
    Target::OutsideBack,
    Target::MissingInside,
    Target::MissingOutside,
];

fn any_op() -> impl Strategy<Value = Op> {
    let target =
        prop_oneof![2 => any::<Index>().prop_map(Target::Earlier), 3 => select(&TARGETS[..])];
    let make = prop_oneof![3 => Just(Make::Dir), 2 => Just(Make::File), 4 => (target, any::<bool>()).prop_map(|(target, relative)| Make::Link { target, relative })];
    (any::<Index>(), select(NAMES), make).prop_map(|(parent, name, make)| Op { parent, name, make })
}

fn build(ops: &[Op]) -> Lab {
    let lab = Lab::new();
    symlink(&lab.root_c, lab.outside_c.join("back")).expect("symlink back");
    let (mut dirs, mut entries) = (vec![PathBuf::new()], Vec::<PathBuf>::new());
    for op in ops {
        let parent = dirs[op.parent.index(dirs.len())].clone();
        let rel = parent.join(op.name);
        let at = lab.root.join(&rel);
        if fs::symlink_metadata(&at).is_ok() {
            continue;
        }
        match &op.make {
            Make::Dir => {
                fs::create_dir(&at).expect("mkdir");
                dirs.push(rel.clone());
            }
            Make::File => fs::write(&at, "x").expect("write"),
            Make::Link { target, relative } => {
                let from_top = match target {
                    Target::Earlier(p) if !entries.is_empty() => {
                        Path::new("root").join(&entries[p.index(entries.len())])
                    }
                    Target::Earlier(_) | Target::Root => PathBuf::from("root"),
                    Target::OutsideDir => PathBuf::from("outside"),
                    Target::OutsideFile => PathBuf::from("outside/secret.txt"),
                    Target::OutsideBack => PathBuf::from("outside/back"),
                    Target::MissingInside => PathBuf::from("root/nothing-here"),
                    Target::MissingOutside => PathBuf::from("outside/nothing-here"),
                };
                let dest = if *relative {
                    (0..=parent.components().count())
                        .map(|_| "..")
                        .collect::<PathBuf>()
                        .join(from_top)
                } else {
                    lab.root_c.parent().unwrap().join(from_top)
                };
                symlink(dest, &at).expect("symlink");
            }
        }
        entries.push(rel);
    }
    lab
}

fn os_verdict(lab: &Lab, raw: &str) -> Result<(PathBuf, PathBuf), PathError> {
    let stack = lexical_model(raw).map_err(|reason| refused(raw, reason))?;
    let relative: PathBuf = stack.iter().collect();
    let mut resolved = lab.root_c.clone();
    for (n, name) in stack.iter().enumerate() {
        let written: PathBuf = stack[..=n].iter().collect();
        match fs::canonicalize(lab.root_c.join(&written)) {
            Ok(c) if c.starts_with(&lab.root_c) => resolved = c,
            Ok(_) => return Err(refused(raw, PathRejection::SymlinkEscape { link: written })),
            Err(_)
                if fs::symlink_metadata(resolved.join(name))
                    .is_ok_and(|m| m.file_type().is_symlink()) =>
            {
                return Err(refused(
                    raw,
                    PathRejection::DanglingSymlink { link: written },
                ));
            }
            Err(_) => {
                return Ok((
                    relative,
                    resolved.join(stack[n..].iter().collect::<PathBuf>()),
                ));
            }
        }
    }
    Ok((relative, resolved))
}

proptest! {
    #![proptest_config(common::proptest_cases(192))]

    #[test]
    fn the_os_decides_every_path_in_a_tree_with_symlinks(
        ops in vec(any_op(), 0..14),
        raws in vec(raw_path(QUERY_SEGMENTS), 1..6),
    ) {
        let lab = build(&ops);
        for raw in &raws {
            let (got, want) = (lab.resolve(raw), os_verdict(&lab, raw));
            prop_assert_eq!(&got, &want, "path {:?}", raw);
            if let Ok((rel, abs)) = got {
                prop_assert!(abs.starts_with(&lab.root_c));
                if let Ok(by_os) = fs::canonicalize(lab.root.join(&rel)) {
                    prop_assert_eq!(&by_os, &abs);
                }
            }
        }
    }
}

#[test]
fn symlink_escapes_chains_loops_and_dangling_links_are_refused() {
    let lab = Lab::new();
    lab.dir("a/b")
        .dir("sub")
        .dir("in_dir")
        .link("leak", "../outside")
        .link("passwd", "../outside/secret.txt")
        .link("abs", &lab.outside_c)
        .link("a/b/out", "../../../outside")
        .link("hop1", "hop2")
        .link("hop2", "sub/hop3")
        .link("sub/hop3", "../../outside")
        .link("in", "in_dir")
        .link("in_dir/out", "../../outside");

    for (raw, link) in [
        ("leak", "leak"),
        ("leak/secret.txt", "leak"),
        ("leak/not/there/yet", "leak"),
        ("./leak//secret.txt/", "leak"),
        ("passwd", "passwd"),
        ("abs/secret.txt", "abs"),
        ("a/b/out", "a/b/out"),
        ("a/b/out/secret.txt", "a/b/out"),
        ("a/./b//out/new/file", "a/b/out"),
        ("a/x/../b/out/secret.txt", "a/b/out"),
        ("hop1", "hop1"),
        ("hop1/secret.txt", "hop1"),
        ("hop2/secret.txt", "hop2"),
        ("sub/hop3/secret.txt", "sub/hop3"),
        ("in/out/secret.txt", "in/out"),
    ] {
        assert_eq!(
            lab.resolve(raw),
            Err(refused(
                raw,
                PathRejection::SymlinkEscape {
                    link: PathBuf::from(link)
                }
            ))
        );
    }
    assert_eq!(lab.resolve("a/b"), Ok(lab.inside("a/b", "a/b")));

    let bad = Lab::new();
    bad.link("ghost-in", "not-there")
        .link("ghost-out", "../outside/not-there")
        .link("to-ghost", "ghost-in")
        .link("loop-a", "loop-b")
        .link("loop-b", "loop-a")
        .link("me", "me");
    for (raw, link) in [
        ("ghost-in", "ghost-in"),
        ("ghost-in/x", "ghost-in"),
        ("ghost-out", "ghost-out"),
        ("to-ghost/x", "to-ghost"),
    ] {
        assert_eq!(
            bad.resolve(raw),
            Err(refused(
                raw,
                PathRejection::DanglingSymlink {
                    link: PathBuf::from(link)
                }
            ))
        );
    }
    for (raw, link) in [
        ("loop-a", "loop-a"),
        ("loop-b/x", "loop-b"),
        ("me/x/y", "me"),
    ] {
        assert_eq!(
            bad.resolve(raw),
            Err(refused(
                raw,
                PathRejection::SymlinkLoop {
                    link: PathBuf::from(link)
                }
            ))
        );
    }
}

#[test]
fn internal_symlinks_round_trips_lexical_dotdot_and_root_boundaries() {
    let lab = Lab::new();
    symlink(&lab.root_c, lab.outside_c.join("back")).expect("symlink back");
    lab.dir("real/deep")
        .file("real/file.txt")
        .file("top.txt")
        .link("alias", "real")
        .link("alias2", "alias")
        .link("real/deep/up", "../..")
        .link("self", ".")
        .link("round", "../outside/back")
        .link("leak", "../outside");

    for (raw, rel, phys) in [
        ("alias/file.txt", "alias/file.txt", "real/file.txt"),
        (
            "alias2/deep/new.txt",
            "alias2/deep/new.txt",
            "real/deep/new.txt",
        ),
        (
            "real/deep/up/real/file.txt",
            "real/deep/up/real/file.txt",
            "real/file.txt",
        ),
        ("self/self/real", "self/self/real", "real"),
        (
            "round/real/file.txt",
            "round/real/file.txt",
            "real/file.txt",
        ),
        ("leak/../top.txt", "top.txt", "top.txt"),
        ("leak/..", "", ""),
    ] {
        assert_eq!(lab.resolve(raw), Ok(lab.inside(rel, phys)), "{raw}");
    }
    assert_eq!(
        lab.resolve("leak/../.."),
        Err(refused("leak/../..", PathRejection::ParentEscape))
    );

    let plain = plain_lab();
    let top = plain.root.parent().unwrap();
    let alias = top.join("root-alias");
    symlink("root", &alias).expect("symlink root alias");
    for root in [alias, top.join("outside/../root"), plain.root.join("a/..")] {
        let p = resolve_contained_path(&root, "a/f.txt").expect("contained");
        assert_eq!(
            (p.relative, p.absolute),
            (PathBuf::from("a/f.txt"), plain.root_c.join("a/f.txt"))
        );
    }
    assert_eq!(
        resolve_contained_path(&plain.root.join("missing"), "a"),
        Err(refused(
            "a",
            PathRejection::RootUnavailable {
                kind: io::ErrorKind::NotFound
            }
        ))
    );
    assert_eq!(
        resolve_contained_path(&plain.root.join("top.txt"), "a"),
        Err(refused(
            "a",
            PathRejection::RootUnavailable {
                kind: io::ErrorKind::NotADirectory
            }
        ))
    );
}
