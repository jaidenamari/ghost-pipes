//! Read-only mode preservation and symlink/inode-safe unsealing.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use common::{Digest, mode_of, proptest_cases, set_mode, sha256};
use gp_core::paths::PathRejection;
use gp_core::seal::{SealError, seal_paths, unseal_paths};
use proptest::collection::{btree_map, vec};
use proptest::prelude::*;
use proptest::sample::Index;
use tempfile::TempDir;

#[derive(Debug, Clone)]
enum Node {
    File(Vec<u8>, u32),
    Dir(BTreeMap<String, Node>, u32),
}

fn children() -> impl Strategy<Value = BTreeMap<String, Node>> {
    let file = (vec(any::<u8>(), 0..24), 0..=0o777_u32, any::<bool>())
        .prop_map(|(b, m, suid)| Node::File(b, m | if suid { 0o4000 } else { 0 }));
    let node = file.prop_recursive(3, 18, 4, |inner| {
        (
            btree_map("[a-z]{1,3}", inner, 0..4),
            0..=0o777_u32,
            any::<bool>(),
        )
            .prop_map(|(c, m, st)| Node::Dir(c, m | 0o500 | if st { 0o1000 } else { 0 }))
    });
    btree_map("[a-z]{1,3}", node, 0..4)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
    mode: u32,
    digest: Option<Digest>,
}

struct Lab {
    _tmp: TempDir,
    root: PathBuf,
    items: BTreeMap<PathBuf, Item>,
}

impl Lab {
    fn new(tree: &BTreeMap<String, Node>) -> Self {
        let tmp = TempDir::new().expect("temp dir");
        let root = fs::canonicalize(tmp.path())
            .expect("canonical")
            .join("worktree");
        fs::create_dir(&root).expect("mkdir");
        let mut items = BTreeMap::new();
        plant(&root, tree, &mut items);
        Self {
            _tmp: tmp,
            root,
            items,
        }
    }

    fn modes(&self) -> BTreeMap<PathBuf, u32> {
        self.items.keys().map(|p| (p.clone(), mode_of(p))).collect()
    }

    fn planted_modes(&self) -> BTreeMap<PathBuf, u32> {
        self.items
            .iter()
            .map(|(p, i)| (p.clone(), i.mode))
            .collect()
    }

    fn into_digests(self) -> BTreeMap<PathBuf, Option<Digest>> {
        self.items
            .iter()
            .map(|(p, i)| {
                set_mode(p, 0o700);
                (
                    p.clone(),
                    i.digest.map(|_| sha256(&fs::read(p).expect("read"))),
                )
            })
            .collect()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        for path in self.items.keys() {
            let _ = fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o700));
        }
    }
}

fn plant(dir: &Path, tree: &BTreeMap<String, Node>, items: &mut BTreeMap<PathBuf, Item>) {
    for (name, node) in tree {
        let path = dir.join(name);
        let (mode, digest) = match node {
            Node::File(bytes, mode) => {
                fs::write(&path, bytes).expect("write");
                (*mode, Some(sha256(bytes)))
            }
            Node::Dir(children, mode) => {
                fs::create_dir(&path).expect("mkdir");
                plant(&path, children, items);
                (*mode, None)
            }
        };
        set_mode(&path, mode);
        items.insert(path, Item { mode, digest });
    }
}

proptest! {
    #![proptest_config(proptest_cases(64))]

    #[test]
    fn readonly_mode_preservation_and_round_trip(
        mut tree in children(),
        cartridge_mode in proptest::option::of(0..=0o777_u32),
        picks in vec((any::<Index>(), any::<bool>()), 0..4),
    ) {
        if let Some(mode) = cartridge_mode {
            tree.insert("cartridge.toml".to_owned(), Node::File(b"schema = 1\n".to_vec(), mode));
        }
        let lab = Lab::new(&tree);
        let paths: Vec<&PathBuf> = lab.items.keys().collect();
        let mut entries = vec!["absent/entry".to_owned()];
        let mut named = vec![lab.root.join("cartridge.toml")];
        for (pick, glob) in picks.iter().filter(|_| !paths.is_empty()) {
            let p = *pick.get(&paths);
            let mut rel = p.strip_prefix(&lab.root).unwrap().to_str().unwrap().to_owned();
            if *glob && lab.items[p].digest.is_none() {
                rel.push_str("/**");
            }
            entries.push(rel);
            named.push(p.clone());
        }
        let covered = |p: &Path| named.iter().any(|top| p.starts_with(top));

        let manifest = seal_paths(&lab.root, &entries).expect("seal");
        let before: BTreeMap<PathBuf, u32> =
            lab.planted_modes().into_iter().filter(|(p, _)| covered(p)).collect();
        prop_assert_eq!(&manifest.modes, &before);
        for (p, item) in &lab.items {
            let m = mode_of(p);
            if covered(p) {
                prop_assert_eq!(m & 0o222, 0);
                prop_assert_eq!(m & 0o100 != 0, item.mode & 0o100 != 0);
            } else {
                prop_assert_eq!(m, item.mode);
            }
        }
        unseal_paths(&manifest).expect("unseal");
        prop_assert_eq!(lab.modes(), lab.planted_modes());
        let digests: BTreeMap<_, _> = lab.items.iter().map(|(p, i)| (p.clone(), i.digest)).collect();
        prop_assert_eq!(lab.into_digests(), digests);
    }
}

fn ordinary() -> Lab {
    let tmp = TempDir::new().expect("temp dir");
    let root = fs::canonicalize(tmp.path()).unwrap().join("worktree");
    let mut items = BTreeMap::new();
    for dir in ["", "tests", "tests/unit", "verify", "src"] {
        let p = root.join(dir);
        fs::create_dir_all(&p).expect("mkdir");
        set_mode(&p, 0o755);
        if !dir.is_empty() {
            items.insert(
                p,
                Item {
                    mode: 0o755,
                    digest: None,
                },
            );
        }
    }
    for (rel, body, mode) in [
        ("cartridge.toml", "schema = 1\n", 0o644),
        ("tests/a.rs", "a", 0o644),
        ("tests/unit/b.rs", "b", 0o644),
        ("verify/check.sh", "#!/bin/sh\nexit 0\n", 0o755),
        ("src/lib.rs", "lib", 0o644),
    ] {
        let p = root.join(rel);
        fs::write(&p, body).expect("write");
        set_mode(&p, mode);
        items.insert(
            p,
            Item {
                mode,
                digest: Some(sha256(body.as_bytes())),
            },
        );
    }
    Lab {
        _tmp: tmp,
        root,
        items,
    }
}

#[test]
fn executable_scripts_stay_0555_while_sealed_and_restore_to_0755() {
    let lab = ordinary();
    let manifest = seal_paths(
        &lab.root,
        &["tests/**/*.rs".into(), "verify/check.sh".into()],
    )
    .expect("seal");
    assert_eq!(
        (
            mode_of(&lab.root.join("tests/a.rs")),
            mode_of(&lab.root.join("verify/check.sh"))
        ),
        (0o444, 0o555)
    );
    unseal_paths(&manifest).expect("unseal");
    assert_eq!(mode_of(&lab.root.join("verify/check.sh")), 0o755);
    assert_eq!(lab.modes(), lab.planted_modes());
}

#[test]
fn unseal_never_chmods_outside_file_via_symlink_or_replaced_inode() {
    for kind in ["parent_symlink", "leaf_symlink", "hardlink_inode"] {
        let mut lab = ordinary();
        let outside = lab.root.with_file_name(format!("outside_{kind}"));
        fs::create_dir(&outside).expect("mkdir");
        let secret = outside.join("check.sh");
        fs::write(&secret, "private").expect("write");
        set_mode(&secret, 0o600);

        let manifest = seal_paths(&lab.root, &["verify/check.sh".into()]).expect("seal");
        let leaf = lab.root.join("verify/check.sh");
        match kind {
            "parent_symlink" => {
                let moved = lab.root.join("verify_moved");
                fs::rename(lab.root.join("verify"), &moved).expect("rename");
                symlink(&outside, lab.root.join("verify")).expect("symlink");
                lab.items.remove(&lab.root.join("verify"));
                set_mode(&moved.join("check.sh"), 0o700);
            }
            "leaf_symlink" => {
                fs::remove_file(&leaf).expect("unlink");
                symlink(&secret, &leaf).expect("symlink");
            }
            _ => {
                fs::remove_file(&leaf).expect("unlink");
                fs::hard_link(&secret, &leaf).expect("hardlink");
            }
        }
        lab.items.remove(&leaf);
        assert!(unseal_paths(&manifest).is_err(), "{kind}");
        assert_eq!(mode_of(&secret), 0o600, "{kind}: outside file mode changed");
        assert_eq!(mode_of(&lab.root.join("cartridge.toml")), 0o644, "{kind}");
    }
}

#[test]
fn symlinks_errors_and_missing_targets_behave_safely() {
    let mut lab = ordinary();
    let outside = lab.root.with_file_name("outside");
    fs::create_dir(&outside).expect("mkdir");
    fs::write(outside.join("secret"), "secret").expect("write");
    set_mode(&outside, 0o750);
    set_mode(&outside.join("secret"), 0o640);
    symlink(&outside, lab.root.join("tests/dir-link")).expect("symlink");
    symlink(outside.join("secret"), lab.root.join("tests/file-link")).expect("symlink");

    match seal_paths(&lab.root, &["tests".into(), "../outside".into()]) {
        Err(SealError::Protected(err)) => assert_eq!(err.reason, PathRejection::ParentEscape),
        other => panic!("{other:?}"),
    }
    assert_eq!(lab.modes(), lab.planted_modes());

    let manifest = seal_paths(&lab.root, &["tests".into()]).expect("seal");
    assert_eq!(
        (mode_of(&outside), mode_of(&outside.join("secret"))),
        (0o750, 0o640)
    );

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
    use crate::common::{Shell, cartridge};
    use gp_core::policy::{Layout, Phase, Tier, build_policy};
    use gp_core::seatbelt::compile_sbpl;

    #[test]
    fn sealed_paths_refuse_mutations_and_keep_scripts_executable_under_seatbelt() {
        let lab = ordinary();
        let base = lab.root.parent().unwrap().to_path_buf();
        let [repo, home, scratch] = ["main", "home", "scratch"].map(|n| base.join(n));
        for d in [&repo, &home, &scratch] {
            fs::create_dir(d).expect("mkdir");
        }
        let layout = Layout {
            repo_root: repo,
            worktree: lab.root.clone(),
            home_dir: home.clone(),
            scratch_dir: Some(scratch.clone()),
        };
        let cart = cartridge(&["tests/**".into(), "verify/check.sh".into()]);
        let profile =
            compile_sbpl(&build_policy(Tier::Tier1, Phase::Build, Some(&cart), &layout).unwrap())
                .unwrap();
        let shell = Shell {
            cwd: &lab.root,
            home: &home,
            tmpdir: &scratch,
        };

        let manifest = seal_paths(&lab.root, &cart.protected_paths).expect("seal");
        assert!(
            shell
                .run(Some(&profile), "./verify/check.sh", &[""; 0])
                .succeeded()
        );
        for attack in [
            "printf x >> tests/a.rs",
            "rm -f tests/a.rs",
            "chmod u+w tests/a.rs && printf x >> tests/a.rs",
            "printf x >> verify/check.sh",
            "mv verify verify_aside",
            "printf x >> cartridge.toml",
            "mv tests moved",
        ] {
            assert!(
                shell.run(Some(&profile), attack, &[""; 0]).was_denied(),
                "{attack}"
            );
        }
        assert!(
            shell
                .run(Some(&profile), "printf x >> src/lib.rs", &[""; 0])
                .succeeded()
        );
        unseal_paths(&manifest).expect("unseal");
        assert_eq!(lab.modes(), lab.planted_modes());
    }
}
