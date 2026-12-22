//! Properties of the write scope.
//!
//! The reference model is [`Lab::writable`]: the tier table restated over a generated
//! directory layout whose canonical paths the test knows because it made them. The layouts
//! vary what real ones do: the repo below the home directory or beside it, worktrees inside
//! the repo or beside it, `.git/hooks` present or not, paths handed over through a symlink.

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

// ---------------------------------------------------------------------------------------
// Generated layouts
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scratch {
    Absent,
    Disjoint,
    InRepo,
    InHome,
    InSiblingWorktree,
    BesideWorktree,
    AboveEverything,
}

#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // independent switches, every combination is valid
struct Shape {
    repo_below_home: bool,
    worktrees_in_repo: bool,
    hooks_exist: bool,
    through_symlink: bool,
    scratch: Scratch,
}

fn shape() -> impl Strategy<Value = Shape> {
    let scratch = select(vec![
        Scratch::Absent,
        Scratch::Disjoint,
        Scratch::InRepo,
        Scratch::InHome,
        Scratch::InSiblingWorktree,
        Scratch::BesideWorktree,
        Scratch::AboveEverything,
    ]);
    (
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        scratch,
    )
        .prop_map(
            |(repo_below_home, worktrees_in_repo, hooks_exist, through_symlink, scratch)| Shape {
                repo_below_home,
                worktrees_in_repo,
                hooks_exist,
                through_symlink,
                scratch,
            },
        )
}

/// Protected entries as a cartridge writes them, with the paths they name in [`Lab`]'s
/// worktree.
const PROTECTED: [(&str, &[&str]); 9] = [
    ("tests", &["tests"]),
    ("tests/**", &["tests"]),
    ("./verify//check.sh", &["verify/check.sh"]),
    ("docs/../golden/", &["golden"]),
    ("golden-link", &["golden"]),
    ("not/there/yet", &["not/there/yet"]),
    ("not/there/**", &["not/there"]),
    ("fixtures/*.snap", &["fixtures/a.snap", "fixtures/b.snap"]),
    (
        "fixtures/**/?.snap",
        &["fixtures/a.snap", "fixtures/b.snap", "fixtures/deep/c.snap"],
    ),
];

/// A cartridge, and the worktree-relative paths its protected entries name.
fn protected_cartridge() -> impl Strategy<Value = (Cartridge, BTreeSet<PathBuf>)> {
    let known = subsequence(PROTECTED.to_vec(), 0..=PROTECTED.len());
    let plain = vec("[a-z]{1,6}(/[a-z]{1,6}){0,2}", 0..3);
    (known, plain).prop_map(|(known, plain)| {
        let mut entries: Vec<String> = known.iter().map(|(raw, _)| (*raw).to_owned()).collect();
        let mut named: BTreeSet<PathBuf> = known
            .iter()
            .flat_map(|(_, names)| names.iter().map(PathBuf::from))
            .collect();
        named.extend(plain.iter().map(PathBuf::from));
        entries.extend(plain);
        (common::cartridge(&entries), named)
    })
}

/// One generated layout on disk. Every path is canonical except those in `layout`.
struct Lab {
    _tmp: TempDir,
    shape: Shape,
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
    fn new(shape: Shape) -> Self {
        let tmp = TempDir::new().expect("temp dir");
        let real = fs::canonicalize(tmp.path()).expect("canonical temp dir");
        let base = real.join("base");
        let home = base.join("home");
        let code = if shape.repo_below_home {
            home.join("src")
        } else {
            base.clone()
        };
        let repo = code.join("main");
        let trees = if shape.worktrees_in_repo {
            repo.join(".trees")
        } else {
            code.join("trees")
        };
        let worktree = trees.join("feature");
        let sibling_worktree = trees.join("other");
        let neighbour = code.join("neighbour");
        let scratch = match shape.scratch {
            Scratch::Absent => None,
            Scratch::Disjoint => Some(base.join("scratch")),
            Scratch::InRepo => Some(repo.join("target/tmp")),
            Scratch::InHome => Some(home.join("tmp")),
            Scratch::InSiblingWorktree => Some(sibling_worktree.join("tmp")),
            Scratch::BesideWorktree => Some(trees.join("scratch")),
            Scratch::AboveEverything => Some(base.clone()),
        };

        for dir in [
            &home.join(".ssh"),
            &repo.join("src"),
            &repo.join(".git/refs/heads"),
            &repo.join(".git/worktrees/feature"),
            &sibling_worktree,
            &trees.join("feature2"),
            &neighbour,
            &worktree.join("tests/unit"),
            &worktree.join("verify"),
            &worktree.join("docs"),
            &worktree.join("golden"),
            &worktree.join("fixtures/deep"),
        ] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        if shape.hooks_exist {
            fs::create_dir(repo.join(".git/hooks")).expect("mkdir hooks");
        }
        if let Some(scratch) = &scratch {
            fs::create_dir_all(scratch).expect("mkdir scratch");
        }
        for name in [
            "cartridge.toml",
            "tests/unit/a.rs",
            "verify/check.sh",
            "fixtures/a.snap",
            "fixtures/b.snap",
            "fixtures/notes.txt",
            "fixtures/deep/c.snap",
        ] {
            fs::write(worktree.join(name), name).expect("write");
        }
        symlink("golden", worktree.join("golden-link")).expect("symlink");
        symlink("base", real.join("alias")).expect("symlink");

        let given = |path: &Path| {
            if shape.through_symlink {
                let below = path.strip_prefix(&base).expect("below base");
                real.join("alias").join(below)
            } else {
                path.to_path_buf()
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
            shape,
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
        build_policy(tier, phase, cartridge, &self.layout).expect("a policy")
    }

    /// The scratch directory, if a policy may grant it.
    fn granted_scratch(&self, tier: Tier) -> Option<&PathBuf> {
        self.scratch
            .as_ref()
            .filter(|_| tier != Tier::Tier0 && self.shape.scratch == Scratch::Disjoint)
    }

    /// The reference model: whether `path` is writable when `named` are the protected paths.
    fn writable(&self, tier: Tier, phase: Phase, named: &BTreeSet<PathBuf>, path: &Path) -> bool {
        let below_worktree = path.starts_with(&self.worktree);
        let granted = self
            .granted_scratch(tier)
            .is_some_and(|scratch| path.starts_with(scratch))
            || match tier {
                Tier::Tier0 => false,
                Tier::Tier1 => below_worktree,
                Tier::Tier2 => {
                    below_worktree
                        || (path.starts_with(&self.repo)
                            && !path.starts_with(self.repo.join(".git/hooks")))
                }
            };
        let is_protected = phase == Phase::Build
            && (path.starts_with(self.worktree.join("cartridge.toml"))
                || named
                    .iter()
                    .any(|name| path.starts_with(self.worktree.join(name))));
        granted && !is_protected
    }

    /// Paths on both sides of every boundary, those of `named` included.
    fn probes(&self, named: &BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
        let worktree_names = [
            "",
            "src/new.rs",
            "cartridge.toml",
            "cartridge.toml.bak",
            "tests",
            "tests/unit/a.rs",
            "tests/new.rs",
            "tests2/a.rs",
            "verify",
            "verify/check.sh",
            "verify/check.sh2",
            "golden/new",
            "not",
            "not/there",
            "not/there/yet/deep",
            "not/there/yet2",
            "fixtures/a.snap",
            "fixtures/notes.txt",
            "fixtures/deep/c.snap",
            "fixtures/deep/c.snapshot",
        ];
        let mut probes: BTreeSet<PathBuf> = worktree_names
            .iter()
            .map(|name| self.worktree.join(name))
            .collect();
        for name in named {
            let path = self.worktree.join(name);
            probes.insert(path.join("below"));
            probes.extend(path.ancestors().map(Path::to_path_buf));
        }
        for name in [
            "",
            "src/lib.rs",
            "cartridge.toml",
            "tests/unit/a.rs",
            ".git",
            ".git/config",
            ".git/refs/heads/main",
            ".git/hooks",
            ".git/hooks/pre-commit",
            ".git/hooks2",
            ".git/worktrees/feature/HEAD",
        ] {
            probes.insert(self.repo.join(name));
        }
        for dir in [&self.home, &self.sibling_worktree, &self.neighbour] {
            probes.insert(dir.clone());
            probes.insert(dir.join("file"));
        }
        probes.insert(self.home.join(".ssh/authorized_keys"));
        probes.insert(self.worktree.with_file_name("feature2"));
        probes.insert(self.worktree.with_file_name("feature2").join("file"));
        probes.insert(self.base.join("scratch/file"));
        if let Some(scratch) = &self.scratch {
            probes.insert(scratch.clone());
            probes.insert(scratch.join("file"));
        }
        probes.insert(PathBuf::from("/"));
        probes.insert(PathBuf::from("/etc/hosts"));
        probes
    }
}

fn assert_canonical(path: &Path) {
    let existing = path
        .ancestors()
        .find(|prefix| fs::symlink_metadata(prefix).is_ok())
        .expect("the root exists");
    assert!(path.is_absolute(), "{}", path.display());
    assert_eq!(
        fs::canonicalize(existing).expect("canonicalize"),
        existing,
        "{} is not canonical",
        path.display()
    );
}

// ---------------------------------------------------------------------------------------
// Properties
// ---------------------------------------------------------------------------------------

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, ..ProptestConfig::default() })]

    /// `allows_write` agrees with the reference model at every tier and phase.
    #[test]
    fn tier_write_bounds(shape in shape(), (cartridge, named) in protected_cartridge()) {
        let lab = Lab::new(shape);
        for tier in TIERS {
            for phase in PHASES {
                let policy = lab.policy(tier, phase, Some(&cartridge));
                for probe in lab.probes(&named) {
                    prop_assert_eq!(
                        policy.allows_write(&probe),
                        lab.writable(tier, phase, &named, &probe),
                        "{:?} {:?} {}", tier, phase, probe.display()
                    );
                }
            }
        }
    }

    #[test]
    fn tier_0_grants_nothing(shape in shape(), (cartridge, _) in protected_cartridge()) {
        let lab = Lab::new(shape);
        for phase in PHASES {
            let policy = lab.policy(Tier::Tier0, phase, Some(&cartridge));
            prop_assert_eq!(&policy.write, &BTreeSet::new());
            prop_assert_eq!(&policy.scratch_write, &None);
        }
    }

    #[test]
    fn tier_1_grants_only_paths_below_the_worktree(
        shape in shape(),
        (cartridge, _) in protected_cartridge(),
    ) {
        let lab = Lab::new(shape);
        for phase in PHASES {
            let policy = lab.policy(Tier::Tier1, phase, Some(&cartridge));
            prop_assert!(!policy.write.is_empty());
            for granted in &policy.write {
                prop_assert!(granted.starts_with(&lab.worktree), "{}", granted.display());
            }
            prop_assert_eq!(policy.scratch_write.as_ref(), lab.granted_scratch(Tier::Tier1));
        }
    }

    /// In the build phase `deny_write` holds the cartridge and every path a protected entry
    /// names, at every tier; in the default phase none of them.
    #[test]
    fn build_phase_denies_the_cartridge_and_every_protected_path(
        shape in shape(),
        (cartridge, named) in protected_cartridge(),
    ) {
        let lab = Lab::new(shape);
        let mut protected: BTreeSet<PathBuf> =
            named.iter().map(|name| lab.worktree.join(name)).collect();
        protected.insert(lab.worktree.join("cartridge.toml"));
        for tier in TIERS {
            let build = lab.policy(tier, Phase::Build, Some(&cartridge));
            let default = lab.policy(tier, Phase::Default, Some(&cartridge));
            for path in &protected {
                prop_assert!(build.deny_write.contains(path), "{:?} {}", tier, path.display());
                prop_assert!(!build.allows_write(path), "{:?} {}", tier, path.display());
                prop_assert!(!default.deny_write.contains(path), "{:?} {}", tier, path.display());
            }
        }
    }

    /// Whatever a tier can write, the next one can.
    #[test]
    fn tiers_are_monotonic(shape in shape(), (cartridge, named) in protected_cartridge()) {
        let lab = Lab::new(shape);
        for phase in PHASES {
            let [low, middle, high] =
                TIERS.map(|tier| lab.policy(tier, phase, Some(&cartridge)));
            for probe in lab.probes(&named) {
                let writable = [&low, &middle, &high].map(|policy| policy.allows_write(&probe));
                prop_assert!(writable.is_sorted(), "{:?} {} {:?}", phase, probe.display(), writable);
            }
        }
    }

    #[test]
    fn every_path_of_a_policy_is_canonical(
        shape in shape(),
        (cartridge, _) in protected_cartridge(),
    ) {
        let lab = Lab::new(shape);
        for tier in TIERS {
            for phase in PHASES {
                let policy = lab.policy(tier, phase, Some(&cartridge));
                prop_assert!(policy.read.contains(&lab.worktree));
                prop_assert!(policy.read.contains(&lab.repo));
                let sets = [&policy.read, &policy.write, &policy.deny_write];
                sets.into_iter()
                    .flatten()
                    .chain(&policy.scratch_write)
                    .for_each(|path| assert_canonical(path));
            }
        }
    }
}

/// Absolute paths over so few names that they are often nested, equal, or string prefixes of
/// one another.
fn crowded_path() -> impl Strategy<Value = PathBuf> {
    vec(select(vec!["a", "b", "ab"]), 0..4)
        .prop_map(|names| Path::new("/").join(names.iter().collect::<PathBuf>()))
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    /// A denied path is not writable whatever is granted above, at or below it.
    #[test]
    fn deny_write_wins_over_write(
        write in btree_set(crowded_path(), 0..4),
        deny_write in btree_set(crowded_path(), 0..4),
        scratch_write in proptest::option::of(crowded_path()),
        probes in vec(crowded_path(), 1..16),
    ) {
        let policy = Policy { read: BTreeSet::new(), write, deny_write, scratch_write };
        for probe in &probes {
            let below = |granted: &PathBuf| probe.ancestors().any(|up| up == granted);
            let granted = policy.write.iter().any(below) || policy.scratch_write.iter().any(below);
            let denied = policy.deny_write.iter().any(below);
            prop_assert_eq!(policy.allows_write(probe), granted && !denied, "{}", probe.display());
        }
    }
}

// ---------------------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------------------

const PLAIN: Shape = Shape {
    repo_below_home: false,
    worktrees_in_repo: false,
    hooks_exist: true,
    through_symlink: false,
    scratch: Scratch::Absent,
};

#[test]
fn a_path_that_is_not_normalized_is_never_writable() {
    let lab = Lab::new(PLAIN);
    let policy = lab.policy(Tier::Tier2, Phase::Default, None);
    assert!(policy.allows_write(&lab.worktree.join("src")));
    assert!(!policy.allows_write(&lab.worktree.join("../../neighbour/file")));
    assert!(!policy.allows_write(Path::new("src")));
    assert!(!policy.allows_write(Path::new("")));
}

#[test]
fn build_phase_without_a_cartridge_still_denies_the_cartridge_file() {
    let lab = Lab::new(PLAIN);
    let file = lab.worktree.join("cartridge.toml");
    fs::remove_file(&file).expect("remove cartridge");
    let policy = lab.policy(Tier::Tier1, Phase::Build, None);
    assert!(policy.deny_write.contains(&file));
    assert!(!policy.allows_write(&file));
}

#[test]
fn a_protected_entry_that_leaves_the_worktree_is_refused() {
    let lab = Lab::new(PLAIN);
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
        let cartridge = common::cartridge(&["tests".to_owned(), raw.to_owned()]);
        match build_policy(Tier::Tier1, Phase::Build, Some(&cartridge), &lab.layout) {
            Err(PolicyError::Protected(err)) => {
                assert_eq!((err.raw.as_str(), err.reason), (raw, reason));
            }
            other => panic!("{raw}: {other:?}"),
        }
    }
}

#[test]
fn a_layout_directory_that_is_missing_or_a_file_is_refused() {
    let lab = Lab::new(PLAIN);
    let file = lab.worktree.join("cartridge.toml");
    let missing = lab.base.join("missing");
    for (path, kind) in [
        (missing, io::ErrorKind::NotFound),
        (file, io::ErrorKind::NotADirectory),
    ] {
        let mut layouts = vec![lab.layout.clone(); 4];
        layouts[0].repo_root.clone_from(&path);
        layouts[1].worktree.clone_from(&path);
        layouts[2].home_dir.clone_from(&path);
        layouts[3].scratch_dir = Some(path.clone());
        for layout in layouts {
            assert_eq!(
                build_policy(Tier::Tier1, Phase::Default, None, &layout),
                Err(PolicyError::Unavailable {
                    path: path.clone(),
                    kind
                }),
                "{layout:?}"
            );
        }
    }
}

#[test]
fn a_grant_that_would_expose_an_excluded_directory_is_refused() {
    let lab = Lab::new(PLAIN);
    let with = |repo_root: &Path, worktree: &Path, home_dir: &Path| Layout {
        repo_root: repo_root.to_path_buf(),
        worktree: worktree.to_path_buf(),
        home_dir: home_dir.to_path_buf(),
        scratch_dir: None,
    };
    let (repo, worktree, home) = (&lab.repo, &lab.worktree, &lab.home);
    let admin_dir = repo.join(".git/worktrees/feature");
    let inner_home = worktree.join("docs");
    for (tier, layout, path) in [
        (Tier::Tier1, with(repo, repo, home), repo),
        (Tier::Tier1, with(repo, &lab.base, home), &lab.base),
        (Tier::Tier1, with(repo, &admin_dir, home), &admin_dir),
        (Tier::Tier1, with(repo, home, home), home),
        (Tier::Tier1, with(repo, worktree, &inner_home), worktree),
        (Tier::Tier2, with(repo, worktree, &repo.join("src")), repo),
    ] {
        match build_policy(tier, Phase::Default, None, &layout) {
            Err(PolicyError::Exposes { path: refused, .. }) => assert_eq!(&refused, path),
            other => panic!("{tier:?} {layout:?}: {other:?}"),
        }
    }
    assert!(
        build_policy(Tier::Tier2, Phase::Default, None, &with(repo, repo, home)).is_ok(),
        "Tier 2 grants the main checkout, so it may be the worktree"
    );
}
