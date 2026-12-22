//! Properties of the write-scope policy.
//!
//! [`Lab::writable`] states the reference model across generated layouts: repo inside or
//! beside `$HOME`, worktrees inside or beside the repo, git admin directories present or not,
//! symlinked layout paths, symlinked protected entries, wildcards, and case-folded variants
//! on case-insensitive filesystems.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use gp_core::cartridge::Cartridge;
use gp_core::paths::PathRejection;
use gp_core::policy::{Layout, Phase, Policy, PolicyError, Tier, build_policy};
use proptest::collection::{btree_set, vec};
use proptest::prelude::*;
use proptest::sample::{select, subsequence};
use tempfile::TempDir;

const TIERS: [Tier; 3] = [Tier::Tier0, Tier::Tier1, Tier::Tier2];
const PHASES: [Phase; 2] = [Phase::Default, Phase::Build];

/// `(repo_below_home, worktrees_in_repo, git_admin_exists, through_symlink, scratch_kind)`
type Shape = (bool, bool, bool, bool, u8);

fn shape() -> impl Strategy<Value = Shape> {
    (
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        0..7_u8,
    )
}

/// Protected entries and the paths they protect inside [`Lab`]'s worktree. Protecting
/// `golden-link` (`golden-link -> golden`) denies both the symlink path and its target.
const PROTECTED: [(&str, &str); 9] = [
    ("tests", "tests"),
    ("tests/**", "tests"),
    ("./verify//check.sh", "verify/check.sh"),
    ("docs/../golden/", "golden"),
    ("golden-link", "golden golden-link"),
    ("not/there/yet", "not/there/yet"),
    ("not/there/**", "not/there"),
    (
        "fixtures/*.snap",
        "fixtures/a.snap fixtures/b.snap fixtures/injected.snap",
    ),
    (
        "fixtures/**/?.snap",
        "fixtures/a.snap fixtures/b.snap fixtures/deep/c.snap fixtures/deep/z.snap",
    ),
];

fn protected_cartridge() -> impl Strategy<Value = (Cartridge, BTreeSet<PathBuf>)> {
    (
        subsequence(PROTECTED.to_vec(), 0..=PROTECTED.len()),
        vec("[a-z]{1,6}(/[a-z]{1,6}){0,2}", 0..2),
    )
        .prop_map(|(known, plain)| {
            let mut entries: Vec<String> = known.iter().map(|(raw, _)| (*raw).to_owned()).collect();
            let mut named: BTreeSet<PathBuf> = known
                .iter()
                .flat_map(|(_, ns)| ns.split_whitespace().map(PathBuf::from))
                .collect();
            named.extend(plain.iter().map(PathBuf::from));
            entries.extend(plain);
            (common::cartridge(&entries), named)
        })
}

fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

struct Lab {
    _tmp: TempDir,
    layout: Layout,
    base: PathBuf,
    home: PathBuf,
    repo: PathBuf,
    worktree: PathBuf,
    sibling_worktree: PathBuf,
    neighbour: PathBuf,
    scratch: Option<PathBuf>,
}

impl Lab {
    fn new(
        (repo_below_home, worktrees_in_repo, git_admin_exists, through_symlink, scratch_kind): Shape,
    ) -> Self {
        let tmp = TempDir::new().expect("temp dir");
        let real = fs::canonicalize(tmp.path()).expect("canonical temp dir");
        let (base, home) = (real.join("base"), real.join("base/home"));
        let code = if repo_below_home {
            home.join("src")
        } else {
            base.clone()
        };
        let repo = code.join("main");
        let trees = if worktrees_in_repo {
            repo.join(".trees")
        } else {
            code.join("trees")
        };
        let (worktree, sibling_worktree, neighbour) = (
            trees.join("feature"),
            trees.join("other"),
            code.join("neighbour"),
        );
        let scratch = match scratch_kind {
            0 => None,
            1 => Some(base.join("scratch")),
            2 => Some(trees.join("scratch")),
            3 => Some(worktree.join("tmp")),
            4 => Some(repo.join("target/tmp")),
            5 => Some(home.join("tmp")),
            _ => Some(base.clone()),
        };

        for d in [
            &home.join(".ssh"),
            &sibling_worktree,
            &trees.join("feature2"),
            &neighbour,
        ] {
            fs::create_dir_all(d).expect("mkdir");
        }
        for rel in "src .git/refs/heads .git/worktrees/feature".split_whitespace() {
            fs::create_dir_all(repo.join(rel)).expect("mkdir");
        }
        for rel in "tests/unit verify docs golden fixtures/deep".split_whitespace() {
            fs::create_dir_all(worktree.join(rel)).expect("mkdir");
        }
        if git_admin_exists {
            fs::create_dir_all(repo.join(".git/hooks")).expect("mkdir");
            fs::create_dir_all(repo.join(".git/info")).expect("mkdir");
            fs::write(repo.join(".git/config"), "[core]\n").expect("write");
        }
        if let Some(dir) = &scratch {
            fs::create_dir_all(dir).expect("mkdir");
        }
        fs::write(
            worktree.join(".git"),
            format!(
                "gitdir: {}\n",
                repo.join(".git/worktrees/feature").display()
            ),
        )
        .expect("write");
        for name in "cartridge.toml tests/unit/a.rs verify/check.sh fixtures/a.snap fixtures/b.snap fixtures/notes.txt fixtures/deep/c.snap".split_whitespace() {
            fs::write(worktree.join(name), name).expect("write");
        }
        symlink("golden", worktree.join("golden-link")).expect("symlink");
        symlink("base", real.join("alias")).expect("symlink");

        let given = |p: &Path| {
            if through_symlink {
                real.join("alias").join(p.strip_prefix(&base).unwrap())
            } else {
                p.to_path_buf()
            }
        };
        let layout = Layout {
            repo_root: given(&repo),
            worktree: given(&worktree),
            home_dir: given(&home),
            scratch_dir: scratch.as_deref().map(given),
        };
        Self {
            _tmp: tmp,
            layout,
            base,
            home,
            repo,
            worktree,
            sibling_worktree,
            neighbour,
            scratch,
        }
    }

    fn policy(&self, tier: Tier, phase: Phase, cartridge: Option<&Cartridge>) -> Policy {
        build_policy(tier, phase, cartridge, &self.layout).expect("policy")
    }

    fn granted_scratch(&self, tier: Tier) -> Option<&PathBuf> {
        self.scratch.as_ref().filter(|d| {
            tier != Tier::Tier0
                && !overlaps(d, &self.repo)
                && !overlaps(d, &self.home)
                && !overlaps(d, &self.worktree)
        })
    }

    fn writable(&self, tier: Tier, phase: Phase, named: &BTreeSet<PathBuf>, path: &Path) -> bool {
        let in_scratch = self
            .granted_scratch(tier)
            .is_some_and(|s| path.starts_with(s));
        let in_tier = match tier {
            Tier::Tier0 => false,
            Tier::Tier1 => path.starts_with(&self.worktree),
            Tier::Tier2 => {
                path.starts_with(&self.worktree)
                    || (path.starts_with(&self.repo)
                        && !["hooks", "config", "info", "worktrees"]
                            .iter()
                            .any(|sub| path.starts_with(self.repo.join(".git").join(sub))))
            }
        };
        let wt_git = path.starts_with(self.worktree.join(".git"));
        let protected = phase == Phase::Build
            && (path.starts_with(self.worktree.join("cartridge.toml"))
                || named
                    .iter()
                    .any(|n| path.starts_with(self.worktree.join(n))));
        (in_scratch || in_tier) && !wt_git && !protected
    }

    fn probes(&self, named: &BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
        let wt_list = ".git .git/config src/new.rs cartridge.toml cartridge.toml.bak tests \
            tests/unit/a.rs tests/new.rs tests2/a.rs verify verify/check.sh golden golden/new \
            golden-link not not/there not/there/yet/deep fixtures/a.snap fixtures/injected.snap \
            fixtures/notes.txt fixtures/deep/c.snap fixtures/deep/z.snap fixtures/deep/c.snapshot";
        let mut probes: BTreeSet<PathBuf> = std::iter::once("")
            .chain(wt_list.split_whitespace())
            .map(|n| self.worktree.join(n))
            .collect();
        for name in named {
            let p = self.worktree.join(name);
            probes.insert(p.join("below"));
            probes.extend(p.ancestors().map(Path::to_path_buf));
        }
        let repo_list = "src/lib.rs cartridge.toml .git .git/config .git/info .git/info/exclude \
            .git/refs/heads/main .git/hooks .git/hooks/pre-commit .git/hooks2 .git/worktrees \
            .git/worktrees/feature/HEAD";
        for name in std::iter::once("").chain(repo_list.split_whitespace()) {
            probes.insert(self.repo.join(name));
        }
        for dir in [&self.home, &self.sibling_worktree, &self.neighbour] {
            probes.extend([dir.clone(), dir.join("file")]);
        }
        if let Some(scratch) = &self.scratch {
            probes.extend([scratch.clone(), scratch.join("file")]);
        }
        probes.extend([PathBuf::from("/"), PathBuf::from("/etc/hosts")]);
        probes
    }
}

fn assert_canonical(path: &Path) {
    assert!(path.is_absolute(), "{}", path.display());
    if let Ok(meta) = fs::symlink_metadata(path) {
        let check = if meta.file_type().is_symlink() {
            path.parent().unwrap()
        } else {
            path
        };
        assert_eq!(fs::canonicalize(check).expect("canonicalize"), check);
        return;
    }
    let existing = path
        .ancestors()
        .find(|p| fs::symlink_metadata(p).is_ok())
        .unwrap();
    assert_eq!(fs::canonicalize(existing).expect("canonicalize"), existing);
}

proptest! {
    #![proptest_config(common::proptest_cases(48))]

    #[test]
    fn tier_write_bounds_monotonicity_and_canonical_paths(
        shape in shape(),
        (cartridge, named) in protected_cartridge(),
    ) {
        let lab = Lab::new(shape);
        let probes = lab.probes(&named);
        for phase in PHASES {
            let policies = TIERS.map(|tier| lab.policy(tier, phase, Some(&cartridge)));
            prop_assert!(policies[0].write.is_empty() && policies[0].scratch_write.is_none());
            prop_assert!(!policies[1].write.is_empty());
            for granted in &policies[1].write {
                prop_assert!(granted.starts_with(&lab.worktree));
            }
            prop_assert_eq!(policies[1].scratch_write.as_ref(), lab.granted_scratch(Tier::Tier1));

            for policy in &policies {
                for p in policy.write.iter().chain(&policy.deny_write).chain(&policy.scratch_write) {
                    assert_canonical(p);
                }
            }
            for probe in &probes {
                let got = TIERS.map(|t| policies[t as usize].allows_write(probe));
                let want = TIERS.map(|t| lab.writable(t, phase, &named, probe));
                prop_assert_eq!(got, want, "{:?} {}", phase, probe.display());
                prop_assert!(got.is_sorted(), "{:?} {} {:?}", phase, probe.display(), got);
            }
        }
    }
}

fn crowded_path() -> impl Strategy<Value = PathBuf> {
    vec(select(vec!["a", "b", "ab"]), 0..4)
        .prop_map(|ns| Path::new("/").join(ns.iter().collect::<PathBuf>()))
}

proptest! {
    #![proptest_config(common::proptest_cases(256))]

    #[test]
    fn deny_write_wins_over_write(
        write in btree_set(crowded_path(), 0..4),
        deny_write in btree_set(crowded_path(), 0..4),
        scratch_write in proptest::option::of(crowded_path()),
        probes in vec(crowded_path(), 1..16),
    ) {
        let policy = Policy::new(write, deny_write, scratch_write);
        for probe in &probes {
            let below = |base: &PathBuf| probe.ancestors().any(|up| up == base);
            let granted = policy.write.iter().any(below) || policy.scratch_write.iter().any(below);
            let denied = policy.deny_write.iter().any(below);
            prop_assert_eq!(policy.allows_write(probe), granted && !denied);
        }
    }
}

const PLAIN: Shape = (false, false, true, false, 0);

#[test]
fn case_folding_wildcards_symlinks_and_git_metadata_are_enforced() {
    let lab = Lab::new(PLAIN);
    fs::write(lab.worktree.join("tests/A.RS"), "upper").expect("write");
    let case_insensitive = fs::metadata(lab.worktree.join("CARTRIDGE.TOML")).is_ok();
    let cart = common::cartridge(&[
        "tests/*.rs".into(),
        "fixtures/*.snap".into(),
        "golden-link".into(),
    ]);
    let t1_build = lab.policy(Tier::Tier1, Phase::Build, Some(&cart));
    let t1_default = lab.policy(Tier::Tier1, Phase::Default, Some(&cart));
    let t2_default = lab.policy(Tier::Tier2, Phase::Default, Some(&cart));

    assert!(!t1_default.allows_write(&lab.worktree.join(".git")));
    assert!(!t1_build.allows_write(&lab.worktree.join(".git")));
    assert!(!t2_default.allows_write(&lab.worktree.join(".git")));
    for admin in "hooks hooks/pre-commit config info worktrees/feature/HEAD".split_whitespace() {
        assert!(
            !t2_default.allows_write(&lab.repo.join(".git").join(admin)),
            "{admin}"
        );
    }
    for sym in "golden-link golden golden/file.txt fixtures/a.snap fixtures/injected.snap"
        .split_whitespace()
    {
        assert!(!t1_build.allows_write(&lab.worktree.join(sym)), "{sym}");
    }
    assert!(t1_build.allows_write(&lab.worktree.join("fixtures/notes.txt")));

    if case_insensitive {
        for v in "CARTRIDGE.TOML .GIT tests/A.RS TESTS/A.RS TESTS/injected.RS".split_whitespace() {
            assert!(!t1_build.allows_write(&lab.worktree.join(v)), "{v}");
        }
        assert!(!t2_default.allows_write(&lab.repo.join(".GIT/CONFIG")));
        assert!(!t2_default.allows_write(&lab.repo.join(".GIT/HOOKS/pre-commit")));
    } else {
        assert!(t1_build.allows_write(&lab.worktree.join("CARTRIDGE.TOML")));
    }
}

#[test]
fn invalid_paths_layouts_and_escaping_entries_are_refused() {
    let lab = Lab::new(PLAIN);
    let policy = lab.policy(Tier::Tier2, Phase::Default, None);
    assert!(!policy.allows_write(&lab.worktree.join("../../neighbour/file")));
    assert!(!policy.allows_write(Path::new("src")));

    let cartridge_file = lab.worktree.join("cartridge.toml");
    fs::remove_file(&cartridge_file).expect("remove");
    assert!(
        !lab.policy(Tier::Tier1, Phase::Build, None)
            .allows_write(&cartridge_file)
    );

    symlink(&lab.neighbour, lab.worktree.join("leak")).expect("symlink");
    let leak = PathRejection::SymlinkEscape {
        link: PathBuf::from("leak"),
    };
    for (raw, reason) in [
        ("../other/tests", PathRejection::ParentEscape),
        ("/etc", PathRejection::Absolute),
        ("leak/tests", leak.clone()),
        ("leak/**", leak),
    ] {
        let cart = common::cartridge(&[raw.to_owned()]);
        match build_policy(Tier::Tier1, Phase::Build, Some(&cart), &lab.layout) {
            Err(PolicyError::Protected(err)) => {
                assert_eq!((err.raw.as_str(), err.reason), (raw, reason));
            }
            other => panic!("{raw}: {other:?}"),
        }
    }

    let mut missing = lab.layout.clone();
    missing.worktree = lab.base.join("missing");
    assert_eq!(
        build_policy(Tier::Tier1, Phase::Default, None, &missing),
        Err(PolicyError::Unavailable {
            path: missing.worktree,
            kind: io::ErrorKind::NotFound
        })
    );

    let (repo, wt, home) = (&lab.repo, &lab.worktree, &lab.home);
    let (admin, inner_h, repo_src) = (
        repo.join(".git/worktrees/feature"),
        wt.join("docs"),
        repo.join("src"),
    );
    let with = |r: &Path, w: &Path, h: &Path| Layout {
        repo_root: r.into(),
        worktree: w.into(),
        home_dir: h.into(),
        scratch_dir: None,
    };
    for (tier, r, w, h, expected) in [
        (Tier::Tier1, repo, repo, home, repo),
        (Tier::Tier1, repo, &lab.base, home, &lab.base),
        (Tier::Tier1, repo, &admin, home, &admin),
        (Tier::Tier1, repo, home, home, home),
        (Tier::Tier1, repo, wt, &inner_h, wt),
        (Tier::Tier2, repo, wt, &repo_src, repo),
    ] {
        match build_policy(tier, Phase::Default, None, &with(r, w, h)) {
            Err(PolicyError::Exposes { path, .. }) => assert_eq!(&path, expected),
            other => panic!("{tier:?}: {other:?}"),
        }
    }
    assert!(build_policy(Tier::Tier2, Phase::Default, None, &with(repo, repo, home)).is_ok());
}
