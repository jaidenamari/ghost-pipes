//! Read-only mode preservation: sealing makes protected paths read-only, unsealing puts every
//! mode bit back, and neither changes a byte.
//!
//! Expected modes and digests come from the generated tree, not from what `gp_core` recorded.
//! On macOS the last part runs real writes against sealed paths under the build-phase profile.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};

use common::{Digest, sha256};
use gp_core::paths::PathRejection;
use gp_core::seal::{SealError, seal_paths, unseal_paths};
use proptest::collection::{btree_map, vec};
use proptest::prelude::*;
use proptest::sample::Index;
use tempfile::TempDir;

const SEALED_FILE: u32 = 0o444;
const SEALED_DIR: u32 = 0o555;

fn mode_of(path: &Path) -> u32 {
    let meta = fs::symlink_metadata(path).expect("lstat");
    meta.permissions().mode() & 0o7777
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
}

// ---------------------------------------------------------------------------------------
// Generated trees
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Node {
    File {
        bytes: Vec<u8>,
        mode: u32,
    },
    Dir {
        children: BTreeMap<String, Node>,
        mode: u32,
    },
}

/// A tree of files of any permission, some setuid, and of directories their owner can at least
/// list, some sticky.
fn children() -> impl Strategy<Value = BTreeMap<String, Node>> {
    let file = (vec(any::<u8>(), 0..32), 0..=0o777_u32, any::<bool>()).prop_map(
        |(bytes, mode, setuid)| Node::File {
            bytes,
            mode: mode | if setuid { 0o4000 } else { 0 },
        },
    );
    let node = file.prop_recursive(3, 24, 4, |inner| {
        (
            btree_map("[a-z]{1,3}", inner, 0..4),
            0..=0o777_u32,
            any::<bool>(),
        )
            .prop_map(|(children, mode, sticky)| Node::Dir {
                children,
                mode: mode | 0o500 | if sticky { 0o1000 } else { 0 },
            })
    });
    btree_map("[a-z]{1,3}", node, 0..5)
}

/// One path of a tree: its mode, and the digest of its bytes if it is a file.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
    mode: u32,
    digest: Option<Digest>,
}

/// A worktree on disk, holding a generated tree.
struct Lab {
    _tmp: TempDir,
    root: PathBuf,
    items: BTreeMap<PathBuf, Item>,
}

impl Lab {
    fn new(children: &BTreeMap<String, Node>) -> Self {
        let tmp = TempDir::new().expect("temp dir");
        let root = fs::canonicalize(tmp.path())
            .expect("canonical temp dir")
            .join("worktree");
        fs::create_dir(&root).expect("mkdir");
        let mut items = BTreeMap::new();
        plant(&root, children, &mut items);
        Self {
            _tmp: tmp,
            root,
            items,
        }
    }

    fn modes(&self) -> BTreeMap<PathBuf, u32> {
        self.items
            .keys()
            .map(|path| (path.clone(), mode_of(path)))
            .collect()
    }

    fn planted_modes(&self) -> BTreeMap<PathBuf, u32> {
        self.items
            .iter()
            .map(|(path, item)| (path.clone(), item.mode))
            .collect()
    }

    /// The digest of every file, read whatever its mode. Leaves the modes open.
    fn into_digests(self) -> BTreeMap<PathBuf, Option<Digest>> {
        let digest = |(path, item): (&PathBuf, &Item)| {
            set_mode(path, 0o700);
            let bytes = item.digest.map(|_| fs::read(path).expect("read"));
            (path.clone(), bytes.as_deref().map(sha256))
        };
        self.items.iter().map(digest).collect()
    }
}

/// A sealed or listable-only directory would keep the temp dir from being removed.
impl Drop for Lab {
    fn drop(&mut self) {
        for path in self.items.keys() {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
        }
    }
}

fn plant(dir: &Path, children: &BTreeMap<String, Node>, items: &mut BTreeMap<PathBuf, Item>) {
    for (name, node) in children {
        let path = dir.join(name);
        let (mode, digest) = match node {
            Node::File { bytes, mode } => {
                fs::write(&path, bytes).expect("write");
                (*mode, Some(sha256(bytes)))
            }
            Node::Dir { children, mode } => {
                fs::create_dir(&path).expect("mkdir");
                plant(&path, children, items);
                (*mode, None)
            }
        };
        set_mode(&path, mode);
        assert_eq!(mode_of(&path), mode, "the filesystem keeps every mode bit");
        items.insert(path, Item { mode, digest });
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 96, ..ProptestConfig::default() })]

    /// Sealing covers exactly the cartridge and what the entries name, each path once however
    /// often it is named; unsealing restores every mode; no byte changes throughout.
    #[test]
    fn unseal_restores_every_mode_and_no_content_changes(
        mut children in children(),
        cartridge_mode in proptest::option::of(0..=0o777_u32),
        picks in vec((any::<Index>(), any::<bool>()), 0..5),
    ) {
        if let Some(mode) = cartridge_mode {
            let bytes = b"schema = 1\n".to_vec();
            children.insert("cartridge.toml".to_owned(), Node::File { bytes, mode });
        }
        let lab = Lab::new(&children);

        let paths: Vec<&PathBuf> = lab.items.keys().collect();
        let mut entries = vec!["absent/entry".to_owned()];
        let mut named = vec![lab.root.join("cartridge.toml")];
        for (pick, as_pattern) in picks.iter().filter(|_| !paths.is_empty()) {
            let path = *pick.get(&paths);
            let mut entry = path.strip_prefix(&lab.root).unwrap().to_str().unwrap().to_owned();
            if *as_pattern && lab.items[path].digest.is_none() {
                entry.push_str("/**");
            }
            entries.push(entry);
            named.push(path.clone());
        }
        let covered = |path: &Path| named.iter().any(|top| path.starts_with(top));

        let manifest = seal_paths(&lab.root, &entries).expect("seal");
        let before: BTreeMap<PathBuf, u32> =
            lab.planted_modes().into_iter().filter(|(path, _)| covered(path)).collect();
        prop_assert_eq!(&manifest.modes, &before);
        for (path, item) in &lab.items {
            let want = match item.digest {
                _ if !covered(path) => item.mode,
                Some(_) => SEALED_FILE,
                None => SEALED_DIR,
            };
            prop_assert_eq!(mode_of(path), want, "{}", path.display());
        }

        unseal_paths(&manifest).expect("unseal");
        prop_assert_eq!(lab.modes(), lab.planted_modes());
        let digests: BTreeMap<_, _> =
            lab.items.iter().map(|(path, item)| (path.clone(), item.digest)).collect();
        prop_assert_eq!(lab.into_digests(), digests);
    }
}

// ---------------------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------------------

/// `cartridge.toml`, `tests/a.rs`, `tests/unit/b.rs`, `src/lib.rs`, with ordinary modes.
fn ordinary() -> Lab {
    let file = |text: &str| Node::File {
        bytes: text.as_bytes().to_vec(),
        mode: 0o644,
    };
    let dir = |children: Vec<(&str, Node)>| Node::Dir {
        children: children
            .into_iter()
            .map(|(name, node)| (name.to_owned(), node))
            .collect(),
        mode: 0o755,
    };
    let unit = dir(vec![("b.rs", file("b"))]);
    let root = dir(vec![
        ("cartridge.toml", file("schema = 1\n")),
        ("tests", dir(vec![("a.rs", file("a")), ("unit", unit)])),
        ("src", dir(vec![("lib.rs", file("lib"))])),
    ]);
    match root {
        Node::Dir { children, .. } => Lab::new(&children),
        Node::File { .. } => unreachable!("the root is a directory"),
    }
}

#[test]
fn a_wildcard_seals_the_paths_it_matches() {
    let lab = ordinary();
    let manifest = seal_paths(&lab.root, &["tests/**/*.rs".to_owned()]).expect("seal");
    let sealed: Vec<&Path> = manifest
        .modes
        .keys()
        .map(|path| {
            path.strip_prefix(&lab.root)
                .expect("canonical, in the worktree")
        })
        .collect();
    assert_eq!(
        sealed,
        ["cartridge.toml", "tests/a.rs", "tests/unit/b.rs"].map(Path::new)
    );
    unseal_paths(&manifest).expect("unseal");
    assert_eq!(lab.modes(), lab.planted_modes());
}

#[test]
fn a_symlink_below_a_protected_directory_is_not_followed() {
    let lab = ordinary();
    let outside = lab.root.with_file_name("outside");
    fs::create_dir(&outside).expect("mkdir");
    fs::write(outside.join("secret"), "secret").expect("write");
    set_mode(&outside, 0o750);
    set_mode(&outside.join("secret"), 0o640);
    symlink(&outside, lab.root.join("tests/dir-link")).expect("symlink");
    symlink(outside.join("secret"), lab.root.join("tests/file-link")).expect("symlink");
    symlink("nowhere", lab.root.join("tests/dangling")).expect("symlink");
    symlink("../src/lib.rs", lab.root.join("tests/inner-link")).expect("symlink");

    let manifest = seal_paths(&lab.root, &["tests".to_owned()]).expect("seal");
    assert_eq!(mode_of(&lab.root.join("tests/a.rs")), SEALED_FILE);
    assert_eq!(mode_of(&lab.root.join("src/lib.rs")), 0o644);
    assert_eq!(mode_of(&outside), 0o750);
    assert_eq!(mode_of(&outside.join("secret")), 0o640);
    unseal_paths(&manifest).expect("unseal");
    assert_eq!(lab.modes(), lab.planted_modes());
}

#[test]
fn a_refused_entry_leaves_every_mode_as_it_was() {
    let lab = ordinary();
    let entries = ["tests".to_owned(), "../outside".to_owned()];
    match seal_paths(&lab.root, &entries) {
        Err(SealError::Protected(err)) => assert_eq!(err.reason, PathRejection::ParentEscape),
        other => panic!("{other:?}"),
    }
    assert_eq!(lab.modes(), lab.planted_modes());
}

#[test]
fn unseal_reports_a_missing_path_and_restores_the_rest() {
    let mut lab = ordinary();
    let manifest = seal_paths(&lab.root, &["tests".to_owned()]).expect("seal");
    let gone = lab.root.join("tests/a.rs");
    set_mode(&lab.root.join("tests"), 0o755);
    fs::remove_file(&gone).expect("remove");
    lab.items.remove(&gone);
    assert_eq!(
        unseal_paths(&manifest),
        Err(SealError::Io {
            path: gone,
            kind: io::ErrorKind::NotFound
        })
    );
    assert_eq!(lab.modes(), lab.planted_modes());
}

#[cfg(target_os = "macos")]
mod live {
    use super::*;

    use gp_core::policy::{Layout, Phase, Tier, build_policy};
    use gp_core::seatbelt::compile_sbpl;

    use crate::common::{Shell, cartridge, file_digest};

    /// Ways to change `$1`, a file in a directory, given `$2`, a spare file.
    const FILE_WRITES: [(&str, &str); 6] = [
        ("write", r#"printf x >> "$1""#),
        ("truncate", r#": > "$1""#),
        ("unlink", r#"rm -f "$1""#),
        ("rename over", r#"mv -f "$2" "$1""#),
        ("create beside", r#"printf x > "$(dirname "$1")/new""#),
        ("chmod then write", r#"chmod u+w "$1" && printf x >> "$1""#),
    ];

    #[test]
    fn sealed_paths_refuse_every_kind_of_write_under_the_build_profile() {
        let lab = ordinary();
        let base = lab.root.parent().expect("the temp dir").to_path_buf();
        let [repo, home, spare, open] =
            ["main", "home", "worktree/spare", "worktree/open"].map(|name| base.join(name));
        for dir in [&repo, &home, &spare, &open] {
            fs::create_dir(dir).expect("mkdir");
        }
        let layout = Layout {
            repo_root: repo,
            worktree: lab.root.clone(),
            home_dir: home.clone(),
            scratch_dir: None,
        };
        let cartridge = cartridge(&["tests/**".to_owned()]);
        let policy =
            build_policy(Tier::Tier1, Phase::Build, Some(&cartridge), &layout).expect("a policy");
        let profile = base.join("profile.sb");
        fs::write(&profile, compile_sbpl(&policy).expect("a profile")).expect("write profile");
        let shell = Shell {
            cwd: &lab.root,
            home: &home,
            tmpdir: &spare,
        };

        let manifest = seal_paths(&lab.root, &cartridge.protected_paths).expect("seal");
        let sealed_modes = lab.modes();
        for (label, script) in FILE_WRITES {
            for name in ["tests/a.rs", "tests/unit/b.rs"] {
                let target = lab.root.join(name);
                let spare = spare.join("file");
                fs::write(&spare, "spare").expect("write spare");
                let before = file_digest(&target);
                let run = shell.run(Some(&profile), script, &[&target, &spare]);
                assert!(run.was_denied(), "{label} {name}: {run:?}");
                assert_eq!(file_digest(&target), before, "{label} {name}");
                assert!(!target.with_file_name("new").exists(), "{label} {name}");
            }

            let control = open.join("file");
            fs::write(&control, "open").expect("write control");
            fs::write(spare.join("file"), "spare").expect("write spare");
            let run = shell.run(Some(&profile), script, &[&control, &spare.join("file")]);
            assert!(run.succeeded(), "{label} on an open path: {run:?}");
        }
        for (label, script) in [
            ("write the cartridge", "printf x >> cartridge.toml"),
            ("replace the cartridge", "mv -f spare/file cartridge.toml"),
            ("chmod the cartridge", "chmod u+w cartridge.toml"),
            (
                "chmod the directory",
                "chmod u+w tests && printf x > tests/new",
            ),
            ("move the directory away", "mv tests moved"),
            ("remove the directory", "rm -rf tests"),
        ] {
            fs::write(spare.join("file"), "spare").expect("write spare");
            let run = shell.run(Some(&profile), script, &[""; 0]);
            assert!(run.was_denied(), "{label}: {run:?}");
        }
        assert_eq!(lab.modes(), sealed_modes);

        unseal_paths(&manifest).expect("unseal");
        assert_eq!(lab.modes(), lab.planted_modes());
        for (path, item) in &lab.items {
            if item.digest.is_some() {
                assert_eq!(file_digest(path), item.digest, "{}", path.display());
            }
        }
    }
}
