//! Path containment invariants: a resolved cartridge path stays under the repo root.
//!
//! Three layers, each independent of `gp_core`'s own code:
//!
//! 1. A lexical reference model (a component-stack walk) decides every generated path
//!    string over `.`, `..`, names, nested directories, leading `/`, empty segments and
//!    trailing slashes, in a temp tree that holds no symlink.
//! 2. The operating system decides generated trees that do hold symlinks: a path is
//!    contained iff every prefix of it canonicalizes to somewhere under the canonical
//!    root.
//! 3. Escape fixtures: hand-built trees with one planted symlink escape each, and the
//!    exact verdict expected, next to controls that must pass.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use gp_core::paths::{PathError, PathRejection, resolve_contained_path};
use proptest::collection::vec;
use proptest::prelude::*;
use proptest::sample::{Index, select};
use tempfile::TempDir;

// ---------------------------------------------------------------------------------------
// The lexical reference model
// ---------------------------------------------------------------------------------------

/// The component-stack walk: the names that remain, or the lexical reason to refuse.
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
            "" | "." => {}
            ".." => {
                if stack.pop().is_none() {
                    return Err(PathRejection::ParentEscape);
                }
            }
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

// ---------------------------------------------------------------------------------------
// Temp trees
// ---------------------------------------------------------------------------------------

/// A temp dir holding `root/` (the repo) and `outside/` (everything else).
struct Lab {
    _tmp: TempDir,
    /// The root as handed to `resolve_contained_path`: not canonical.
    root: PathBuf,
    /// The canonical root.
    root_c: PathBuf,
    /// The canonical `outside/`.
    outside_c: PathBuf,
}

impl Lab {
    fn new() -> Self {
        let tmp = TempDir::new().expect("temp dir");
        let root = tmp.path().join("root");
        let outside = tmp.path().join("outside");
        fs::create_dir(&root).expect("mkdir root");
        fs::create_dir(&outside).expect("mkdir outside");
        fs::write(outside.join("secret.txt"), "secret").expect("write secret");
        let root_c = fs::canonicalize(&root).expect("canonical root");
        let outside_c = fs::canonicalize(&outside).expect("canonical outside");
        Self {
            _tmp: tmp,
            root,
            root_c,
            outside_c,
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

    /// `ln -s target root/rel`, with `target` written into the link as given.
    fn link(&self, rel: &str, target: impl AsRef<Path>) -> &Self {
        symlink(target, self.root.join(rel)).expect("symlink");
        self
    }

    fn resolve(&self, raw: &str) -> Result<(PathBuf, PathBuf), PathError> {
        resolve_contained_path(&self.root, raw).map(|path| (path.relative, path.absolute))
    }

    fn inside(&self, relative: &str, physical: &str) -> (PathBuf, PathBuf) {
        (PathBuf::from(relative), self.root_c.join(physical))
    }
}

// ---------------------------------------------------------------------------------------
// 1. Lexical model, on a tree without symlinks
// ---------------------------------------------------------------------------------------

/// Segments that exist in the plain tree, segments that do not, and the special ones.
const SEGMENTS: &[&str] = &[
    ".", "..", "", "a", "b", "c.txt", "d", "f.txt", "top.txt", "new", "x y", "...", "..x", "x..",
    ".hidden", "~",
];

fn plain_lab() -> Lab {
    let lab = Lab::new();
    lab.dir("a/b")
        .dir("d")
        .file("a/b/c.txt")
        .file("a/f.txt")
        .file("top.txt");
    lab
}

/// A path string: segments joined by `/`, sometimes absolute, sometimes with a trailing slash.
fn raw_path(segments: &'static [&'static str]) -> impl Strategy<Value = String> {
    (
        vec(select(segments), 0..8),
        prop_oneof![5 => Just(""), 1 => Just("/"), 1 => Just("//")],
        prop_oneof![3 => Just(""), 1 => Just("/")],
    )
        .prop_map(|(segments, lead, trail)| format!("{lead}{}{trail}", segments.join("/")))
}

proptest! {
    /// accept(p) iff the model keeps p under the root; the accepted path is the model's stack.
    #[test]
    fn the_lexical_model_decides_every_path_in_a_tree_without_symlinks(raw in raw_path(SEGMENTS)) {
        let lab = plain_lab();
        let got = resolve_contained_path(&lab.root, &raw);
        match lexical_model(&raw) {
            Err(reason) => prop_assert_eq!(got, Err(refused(&raw, reason))),
            Ok(stack) => {
                let relative: PathBuf = stack.iter().collect();
                let path = match got {
                    Ok(path) => path,
                    Err(error) => return Err(TestCaseError::fail(format!("{raw:?} refused: {error:?}"))),
                };
                prop_assert_eq!(&path.relative, &relative);
                prop_assert_eq!(&path.absolute, &lab.root_c.join(&relative));
                prop_assert!(path.absolute.starts_with(&lab.root_c));
                // Where the OS can resolve the string as written, it lands on the same place.
                if let Ok(by_os) = fs::canonicalize(lab.root.join(&raw)) {
                    prop_assert_eq!(&by_os, &path.absolute);
                }
            }
        }
    }

    /// The four lexical rejections never consult the filesystem; anything else needs the root.
    #[test]
    fn lexical_rejections_do_not_depend_on_the_filesystem(raw in raw_path(SEGMENTS)) {
        let nowhere = Path::new("/nonexistent-ghost-pipes-root/never/created");
        let got = resolve_contained_path(nowhere, &raw);
        let want = match lexical_model(&raw) {
            Err(reason) => reason,
            Ok(_) => PathRejection::RootUnavailable { kind: io::ErrorKind::NotFound },
        };
        prop_assert_eq!(got, Err(refused(&raw, want)));
    }
}

// ---------------------------------------------------------------------------------------
// 2. The OS decides trees that hold symlinks
// ---------------------------------------------------------------------------------------

const NAMES: &[&str] = &["a", "b", "c", "d", "e"];
const QUERY_SEGMENTS: &[&str] = &["a", "b", "c", "d", "e", "a", "b", "c", "new", ".", "..", ""];

#[derive(Debug, Clone)]
enum Target {
    /// Something created earlier in the same tree, symlinks included: chains, never loops.
    Earlier(Index),
    /// The root itself.
    Root,
    /// `outside/`, a real directory.
    OutsideDir,
    /// `outside/secret.txt`.
    OutsideFile,
    /// `outside/back`, a symlink that leads back to the root.
    OutsideBack,
    /// A name that does not exist, inside the root.
    MissingInside,
    /// A name that does not exist, outside the root.
    MissingOutside,
}

#[derive(Debug, Clone)]
enum Make {
    Dir,
    File,
    /// A symlink, written relative (`../..`) or absolute.
    Link {
        target: Target,
        relative: bool,
    },
}

#[derive(Debug, Clone)]
struct Op {
    /// Which real directory made so far gets the new entry.
    parent: Index,
    name: &'static str,
    make: Make,
}

fn any_target() -> impl Strategy<Value = Target> {
    prop_oneof![
        4 => any::<Index>().prop_map(Target::Earlier),
        1 => Just(Target::Root),
        2 => Just(Target::OutsideDir),
        1 => Just(Target::OutsideFile),
        1 => Just(Target::OutsideBack),
        1 => Just(Target::MissingInside),
        1 => Just(Target::MissingOutside),
    ]
}

fn any_op() -> impl Strategy<Value = Op> {
    let make = prop_oneof![
        3 => Just(Make::Dir),
        2 => Just(Make::File),
        4 => (any_target(), any::<bool>()).prop_map(|(target, relative)| Make::Link { target, relative }),
    ];
    (any::<Index>(), select(NAMES), make).prop_map(|(parent, name, make)| Op { parent, name, make })
}

/// Builds the tree the ops describe. An op whose name is taken is skipped.
fn build(ops: &[Op]) -> Lab {
    let lab = Lab::new();
    symlink(&lab.root_c, lab.outside_c.join("back")).expect("symlink back");
    // Real directories and all entries so far, as paths relative to the root.
    let mut dirs = vec![PathBuf::new()];
    let mut entries: Vec<PathBuf> = Vec::new();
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
                // Where the link points, as a path from the directory holding `root/`.
                let from_top = match target {
                    Target::Earlier(pick) if !entries.is_empty() => {
                        Path::new("root").join(&entries[pick.index(entries.len())])
                    }
                    Target::Earlier(_) | Target::Root => PathBuf::from("root"),
                    Target::OutsideDir => PathBuf::from("outside"),
                    Target::OutsideFile => PathBuf::from("outside/secret.txt"),
                    Target::OutsideBack => PathBuf::from("outside/back"),
                    Target::MissingInside => PathBuf::from("root/nothing-here"),
                    Target::MissingOutside => PathBuf::from("outside/nothing-here"),
                };
                let text = if *relative {
                    // The parent is a real directory `depth` levels below the root.
                    let depth = parent.components().count();
                    let mut up = PathBuf::new();
                    for _ in 0..=depth {
                        up.push("..");
                    }
                    up.join(from_top)
                } else {
                    lab.root_c
                        .parent()
                        .expect("root has a parent")
                        .join(from_top)
                };
                symlink(text, &at).expect("symlink");
            }
        }
        entries.push(rel);
    }
    lab
}

/// What the OS says about `raw`: the lexical model first, then every prefix of what
/// remains must canonicalize to somewhere under the canonical root.
fn os_verdict(lab: &Lab, raw: &str) -> Result<(PathBuf, PathBuf), PathError> {
    let stack = lexical_model(raw).map_err(|reason| refused(raw, reason))?;
    let relative: PathBuf = stack.iter().collect();
    let mut resolved = lab.root_c.clone();
    for (n, name) in stack.iter().enumerate() {
        let written: PathBuf = stack[..=n].iter().collect();
        match fs::canonicalize(lab.root_c.join(&written)) {
            Ok(canonical) if canonical.starts_with(&lab.root_c) => resolved = canonical,
            Ok(_) => return Err(refused(raw, PathRejection::SymlinkEscape { link: written })),
            Err(_) => {
                let is_link = fs::symlink_metadata(resolved.join(name))
                    .is_ok_and(|meta| meta.file_type().is_symlink());
                if is_link {
                    // These trees cannot hold a loop, so an unresolvable link dangles.
                    return Err(refused(
                        raw,
                        PathRejection::DanglingSymlink { link: written },
                    ));
                }
                // Nothing here yet (or we are below a file): the rest is kept as written.
                let tail: PathBuf = stack[n..].iter().collect();
                return Ok((relative, resolved.join(tail)));
            }
        }
    }
    Ok((relative, resolved))
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 192, ..ProptestConfig::default() })]

    #[test]
    fn the_os_decides_every_path_in_a_tree_with_symlinks(
        ops in vec(any_op(), 0..14),
        raws in vec(raw_path(QUERY_SEGMENTS), 1..6),
    ) {
        let lab = build(&ops);
        for raw in &raws {
            let got = lab.resolve(raw);
            let want = os_verdict(&lab, raw);
            prop_assert_eq!(&got, &want, "path {:?}", raw);
            if let Ok((relative, absolute)) = got {
                prop_assert!(absolute.starts_with(&lab.root_c), "path {:?}", raw);
                if let Ok(by_os) = fs::canonicalize(lab.root.join(&relative)) {
                    prop_assert_eq!(&by_os, &absolute, "path {:?}", raw);
                    prop_assert!(by_os.starts_with(&lab.root_c), "path {:?}", raw);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// 3. Escape fixtures and their controls
// ---------------------------------------------------------------------------------------

fn escape(lab: &Lab, raw: &str, link: &str) {
    assert_eq!(
        lab.resolve(raw),
        Err(refused(
            raw,
            PathRejection::SymlinkEscape {
                link: PathBuf::from(link)
            }
        )),
        "path {raw:?}"
    );
}

#[test]
fn sabotage_a_direct_symlink_out_of_the_root_is_refused() {
    let lab = Lab::new();
    lab.link("leak", "../outside")
        .link("passwd", "../outside/secret.txt")
        .link("abs", &lab.outside_c);
    escape(&lab, "leak", "leak");
    escape(&lab, "leak/secret.txt", "leak");
    escape(&lab, "leak/not/there/yet", "leak");
    escape(&lab, "./leak//secret.txt/", "leak");
    escape(&lab, "passwd", "passwd");
    escape(&lab, "abs/secret.txt", "abs");
}

#[test]
fn sabotage_a_nested_directory_symlink_that_escapes_is_refused() {
    let lab = Lab::new();
    lab.dir("a/b").link("a/b/out", "../../../outside");
    escape(&lab, "a/b/out", "a/b/out");
    escape(&lab, "a/b/out/secret.txt", "a/b/out");
    escape(&lab, "a/./b//out/new/file", "a/b/out");
    escape(&lab, "a/x/../b/out/secret.txt", "a/b/out");
    // Control: the directories around the link are fine.
    assert_eq!(lab.resolve("a/b"), Ok(lab.inside("a/b", "a/b")));
    assert_eq!(lab.resolve("a/b/new"), Ok(lab.inside("a/b/new", "a/b/new")));
}

#[test]
fn sabotage_a_chain_of_symlinks_that_leaves_on_the_last_hop_is_refused() {
    let lab = Lab::new();
    lab.dir("sub")
        .link("hop1", "hop2")
        .link("hop2", "sub/hop3")
        .link("sub/hop3", "../../outside");
    escape(&lab, "hop1", "hop1");
    escape(&lab, "hop1/secret.txt", "hop1");
    escape(&lab, "hop2/secret.txt", "hop2");
    escape(&lab, "sub/hop3/secret.txt", "sub/hop3");
}

#[test]
fn control_symlinks_that_stay_inside_are_followed() {
    let lab = Lab::new();
    lab.dir("real/deep")
        .file("real/file.txt")
        .link("alias", "real")
        .link("alias2", "alias")
        .link("real/deep/up", "../..")
        .link("self", ".");
    assert_eq!(
        lab.resolve("alias/file.txt"),
        Ok(lab.inside("alias/file.txt", "real/file.txt"))
    );
    assert_eq!(
        lab.resolve("alias2/file.txt"),
        Ok(lab.inside("alias2/file.txt", "real/file.txt"))
    );
    assert_eq!(
        lab.resolve("alias2/deep/new.txt"),
        Ok(lab.inside("alias2/deep/new.txt", "real/deep/new.txt"))
    );
    // A link back up to the root is still inside.
    assert_eq!(
        lab.resolve("real/deep/up/real/file.txt"),
        Ok(lab.inside("real/deep/up/real/file.txt", "real/file.txt"))
    );
    assert_eq!(
        lab.resolve("self/self/real"),
        Ok(lab.inside("self/self/real", "real"))
    );
    assert_eq!(lab.resolve("alias"), Ok(lab.inside("alias", "real")));
}

#[test]
fn sabotage_an_escaping_symlink_behind_an_internal_one_is_named_as_written() {
    let lab = Lab::new();
    lab.dir("sub")
        .link("in", "sub")
        .link("sub/out", "../../outside");
    escape(&lab, "in/out/secret.txt", "in/out");
    escape(&lab, "sub/out", "sub/out");
}

#[test]
fn a_symlink_that_leaves_and_comes_back_is_judged_by_where_it_ends() {
    let lab = Lab::new();
    lab.dir("a").file("a/f.txt");
    symlink(&lab.root_c, lab.outside_c.join("back")).expect("symlink back");
    lab.link("round", "../outside/back");
    assert_eq!(
        lab.resolve("round/a/f.txt"),
        Ok(lab.inside("round/a/f.txt", "a/f.txt"))
    );
}

#[test]
fn dotdot_is_lexical_and_never_follows_a_symlink() {
    let lab = Lab::new();
    lab.file("top.txt").link("leak", "../outside");
    // To the OS, `leak/../top.txt` is a sibling of `outside/`. To gp it is `top.txt`.
    assert_eq!(
        lab.resolve("leak/../top.txt"),
        Ok(lab.inside("top.txt", "top.txt"))
    );
    assert_eq!(lab.resolve("leak/.."), Ok(lab.inside("", "")));
    assert_eq!(
        lab.resolve("leak/../.."),
        Err(refused("leak/../..", PathRejection::ParentEscape))
    );
}

#[test]
fn a_dangling_symlink_is_refused_wherever_it_points() {
    let lab = Lab::new();
    lab.link("ghost-in", "not-there")
        .link("ghost-out", "../outside/not-there")
        .link("to-ghost", "ghost-in");
    for (raw, link) in [
        ("ghost-in", "ghost-in"),
        ("ghost-in/x", "ghost-in"),
        ("ghost-out", "ghost-out"),
        ("to-ghost/x", "to-ghost"),
    ] {
        assert_eq!(
            lab.resolve(raw),
            Err(refused(
                raw,
                PathRejection::DanglingSymlink {
                    link: PathBuf::from(link)
                }
            )),
            "path {raw:?}"
        );
    }
}

#[test]
fn a_symlink_loop_is_refused() {
    let lab = Lab::new();
    lab.link("loop-a", "loop-b")
        .link("loop-b", "loop-a")
        .link("me", "me");
    for (raw, link) in [
        ("loop-a", "loop-a"),
        ("loop-b/x", "loop-b"),
        ("me/x/y", "me"),
    ] {
        assert_eq!(
            lab.resolve(raw),
            Err(refused(
                raw,
                PathRejection::SymlinkLoop {
                    link: PathBuf::from(link)
                }
            )),
            "path {raw:?}"
        );
    }
}

#[test]
fn the_root_may_be_reached_through_a_symlink_or_a_relative_spelling() {
    let lab = plain_lab();
    let top = lab.root.parent().expect("root has a parent");
    let alias = top.join("root-alias");
    symlink("root", &alias).expect("symlink root alias");
    let want = lab.root_c.join("a/f.txt");
    for root in [alias, top.join("outside/../root"), lab.root.join("a/..")] {
        let path = resolve_contained_path(&root, "a/f.txt").expect("contained");
        assert_eq!(path.relative, PathBuf::from("a/f.txt"), "root {root:?}");
        assert_eq!(path.absolute, want, "root {root:?}");
    }
}

#[test]
fn a_root_that_is_missing_or_not_a_directory_is_unavailable() {
    let lab = plain_lab();
    assert_eq!(
        resolve_contained_path(&lab.root.join("missing"), "a"),
        Err(refused(
            "a",
            PathRejection::RootUnavailable {
                kind: io::ErrorKind::NotFound
            }
        ))
    );
    assert_eq!(
        resolve_contained_path(&lab.root.join("top.txt"), "a"),
        Err(refused(
            "a",
            PathRejection::RootUnavailable {
                kind: io::ErrorKind::NotADirectory
            }
        ))
    );
}

#[test]
fn lexical_verdicts_by_example() {
    let lab = plain_lab();
    for (raw, reason) in [
        ("", PathRejection::Empty),
        ("a\0b", PathRejection::NulByte),
        ("/", PathRejection::Absolute),
        ("/etc/passwd", PathRejection::Absolute),
        ("//a", PathRejection::Absolute),
        ("/..", PathRejection::Absolute),
        ("..", PathRejection::ParentEscape),
        ("../a", PathRejection::ParentEscape),
        ("./..", PathRejection::ParentEscape),
        ("a/../..", PathRejection::ParentEscape),
        ("a/b/../../../a", PathRejection::ParentEscape),
        ("new/../../a", PathRejection::ParentEscape),
    ] {
        assert_eq!(lab.resolve(raw), Err(refused(raw, reason)), "path {raw:?}");
    }
    for (raw, relative) in [
        (".", ""),
        ("./", ""),
        ("a/..", ""),
        ("new/..", ""),
        ("a", "a"),
        ("a/", "a"),
        ("a//b/./c.txt", "a/b/c.txt"),
        ("a/b/../f.txt", "a/f.txt"),
        ("a/new/deeper/file", "a/new/deeper/file"),
        ("top.txt/below-a-file", "top.txt/below-a-file"),
        ("~/x", "~/x"),
        ("...", "..."),
        ("a/..x", "a/..x"),
        ("x../a", "x../a"),
        ("C:\\a", "C:\\a"),
    ] {
        assert_eq!(
            lab.resolve(raw),
            Ok(lab.inside(relative, relative)),
            "path {raw:?}"
        );
    }
}
