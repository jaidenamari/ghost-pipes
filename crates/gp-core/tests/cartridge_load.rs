//! Loading a cartridge from a repo: read, parse, and path containment for every field that
//! names a path.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::error::Error as _;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use gp_core::cartridge::{
    FILE_NAME, KeyPath, LoadError, ParseErrorKind, load_from_repo, parse_str,
};
use gp_core::paths::{PathError, PathRejection};
use tempfile::TempDir;

/// The path every field of [`document`] holds unless a test replaces it.
const INSIDE: &str = "docs/inside";

/// Every field that names a path, by the dotted path an error gives it.
const PATH_FIELDS: [&str; 6] = [
    "worktree.links[1]",
    "tubes.design.context[0]",
    "tubes.surgical.context[1]",
    "oracle.protected[1]",
    "oracle.exit[1].artifacts[0]",
    "artifacts.dir",
];

/// A cartridge that names a path in every field that can, with `raw` in `field`.
fn document(field: &str, raw: &str) -> String {
    let at = |name: &str| if name == field { raw } else { INSIDE };
    format!(
        r#"schema = 1
[worktree]
links = [".env.local", "{}"]
[tubes.design]
context = ["{}"]
[tubes.surgical]
context = ["docs", "{}"]
[oracle]
protected = ["tests/**", "{}"]
[[oracle.exit]]
name = "first"
argv = ["../tools/check", "/usr/bin/true"]
[[oracle.exit]]
name = "second"
argv = ["true"]
artifacts = ["{}"]
[artifacts]
dir = "{}"
"#,
        at(PATH_FIELDS[0]),
        at(PATH_FIELDS[1]),
        at(PATH_FIELDS[2]),
        at(PATH_FIELDS[3]),
        at(PATH_FIELDS[4]),
        at(PATH_FIELDS[5]),
    )
}

/// A temp dir holding `root/`, the repo, and `outside/`, which is not in it.
fn repo(cartridge: &str) -> (TempDir, PathBuf) {
    let tmp = TempDir::new().expect("temp dir");
    let root = tmp.path().join("root");
    fs::create_dir_all(root.join("docs/inside")).expect("mkdir docs");
    fs::create_dir(tmp.path().join("outside")).expect("mkdir outside");
    symlink("docs", root.join("alias")).expect("symlink alias");
    symlink("../outside", root.join("leak")).expect("symlink leak");
    fs::write(root.join(FILE_NAME), cartridge).expect("write cartridge");
    (tmp, root)
}

fn refusal(root: &Path) -> (String, PathError) {
    match load_from_repo(root) {
        Err(LoadError::Containment { key, source }) => (key.to_string(), source),
        other => panic!("expected a containment error, got {other:?}"),
    }
}

#[test]
fn paths_inside_the_repo_load_and_stay_as_written() {
    for field in PATH_FIELDS {
        for raw in [
            "docs/inside",
            "./docs//inside/",
            "docs/../docs",
            "alias/inside",
            "not/there/yet",
            "tests/**/*.snap",
        ] {
            let text = document(field, raw);
            let (_tmp, root) = repo(&text);
            let want = parse_str(&text).expect("a valid cartridge");
            assert_eq!(load_from_repo(&root), Ok(want), "{field} = {raw:?}");
        }
    }
}

#[test]
fn a_path_that_leaves_the_repo_is_refused_in_every_field() {
    let leak = || PathRejection::SymlinkEscape {
        link: PathBuf::from("leak"),
    };
    for field in PATH_FIELDS {
        for (raw, reason) in [
            ("../outside", PathRejection::ParentEscape),
            ("docs/../../outside", PathRejection::ParentEscape),
            ("../**", PathRejection::ParentEscape),
            ("/etc/passwd", PathRejection::Absolute),
            ("", PathRejection::Empty),
            ("leak", leak()),
            ("leak/secret.txt", leak()),
            ("leak/**", leak()),
        ] {
            let (_tmp, root) = repo(&document(field, raw));
            let want = PathError {
                raw: raw.to_owned(),
                reason,
            };
            assert_eq!(refusal(&root), (field.to_owned(), want), "{field}");
        }
    }
}

#[test]
fn a_containment_error_names_the_key_the_path_and_the_reason() {
    let (_tmp, root) = repo(&document("artifacts.dir", "../outside"));
    let error = load_from_repo(&root).expect_err("the path leaves the repo");
    let shown = error.to_string();
    for part in ["artifacts.dir", "../outside", "climbs above the repo root"] {
        assert!(shown.contains(part), "{part:?} is not in {shown:?}");
    }
    let source = error.source().expect("the refusal is the source");
    assert!(source.is::<PathError>(), "{source:?}");
}

#[test]
fn a_repo_without_a_readable_cartridge_is_a_read_error() {
    let (_tmp, root) = repo("");
    fs::remove_file(root.join(FILE_NAME)).expect("remove cartridge");
    let not_found = Err(LoadError::Read {
        kind: io::ErrorKind::NotFound,
    });
    assert_eq!(load_from_repo(&root), not_found);
    assert_eq!(load_from_repo(&root.join("no-such-repo")), not_found);
}

#[test]
fn a_file_that_is_not_a_cartridge_is_the_parse_error() {
    // The unknown key is reported, not the path that also leaves the repo.
    let text = format!("{}bogus = 1\n", document("artifacts.dir", "../outside"));
    let (_tmp, root) = repo(&text);
    let want = parse_str(&text).expect_err("an unknown key");
    assert_eq!(want.kind, ParseErrorKind::UnknownKey);
    assert_eq!(load_from_repo(&root), Err(LoadError::Parse(want)));

    fs::write(root.join(FILE_NAME), b"schema = 1\n# \xff\n").expect("write bytes");
    match load_from_repo(&root) {
        Err(LoadError::Parse(error)) => {
            assert_eq!(error.kind, ParseErrorKind::InvalidUtf8);
            assert_eq!(error.key, KeyPath::default());
            assert_eq!(error.line, 2);
        }
        other => panic!("expected a parse error, got {other:?}"),
    }
}
