//! Loading a cartridge from a repo: read, parse, and path containment across every field
//! that names a path, including containment of `cartridge.toml` itself.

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

const INSIDE: &str = "docs/inside";
const PATH_FIELDS: [&str; 6] = [
    "worktree.links[1]",
    "tubes.design.context[0]",
    "tubes.surgical.context[1]",
    "oracle.protected[1]",
    "oracle.exit[1].artifacts[0]",
    "artifacts.dir",
];

fn document(field: &str, raw: &str) -> String {
    let [f0, f1, f2, f3, f4, f5] = PATH_FIELDS.map(|name| if name == field { raw } else { INSIDE });
    format!(
        "schema = 1\n[worktree]\nlinks = [\".env.local\", \"{f0}\"]\n[tubes.design]\ncontext = [\"{f1}\"]\n\
         [tubes.surgical]\ncontext = [\"docs\", \"{f2}\"]\n[oracle]\nprotected = [\"tests/**\", \"{f3}\"]\n\
         [[oracle.exit]]\nname = \"first\"\nargv = [\"../tools/check\", \"/usr/bin/true\"]\n\
         [[oracle.exit]]\nname = \"second\"\nargv = [\"true\"]\nartifacts = [\"{f4}\"]\n\
         [artifacts]\ndir = \"{f5}\"\n"
    )
}

fn empty_repo() -> (TempDir, PathBuf) {
    let tmp = TempDir::new().expect("temp dir");
    let root = tmp.path().join("root");
    fs::create_dir_all(root.join("docs/inside")).expect("mkdir docs");
    fs::create_dir(tmp.path().join("outside")).expect("mkdir outside");
    symlink("docs", root.join("alias")).expect("symlink alias");
    symlink("../outside", root.join("leak")).expect("symlink leak");
    (tmp, root)
}

fn write_and_load(root: &Path, text: &str) -> Result<gp_core::cartridge::Cartridge, LoadError> {
    fs::write(root.join(FILE_NAME), text).expect("write cartridge");
    load_from_repo(root)
}

#[test]
fn contained_paths_load_and_escaping_paths_are_refused_in_every_field() {
    let (_tmp, root) = empty_repo();
    for field in PATH_FIELDS {
        for raw in
            "docs/inside ./docs//inside/ docs/../docs alias/inside not/there/yet tests/**/*.snap"
                .split_whitespace()
        {
            let text = document(field, raw);
            assert_eq!(
                write_and_load(&root, &text),
                Ok(parse_str(&text).unwrap()),
                "{field} = {raw:?}"
            );
        }
        let leak = PathRejection::SymlinkEscape {
            link: PathBuf::from("leak"),
        };
        for (raw, reason) in [
            ("../outside", PathRejection::ParentEscape),
            ("docs/../../outside", PathRejection::ParentEscape),
            ("../**", PathRejection::ParentEscape),
            ("/etc/passwd", PathRejection::Absolute),
            ("", PathRejection::Empty),
            ("leak", leak.clone()),
            ("leak/secret.txt", leak.clone()),
            ("leak/**", leak),
        ] {
            match write_and_load(&root, &document(field, raw)) {
                Err(LoadError::Containment { key, source }) => {
                    assert_eq!(
                        (key.to_string().as_str(), source),
                        (
                            field,
                            PathError {
                                raw: raw.into(),
                                reason
                            }
                        )
                    );
                }
                other => panic!("{field} {raw}: {other:?}"),
            }
        }
    }

    let err = write_and_load(&root, &document("artifacts.dir", "../outside")).unwrap_err();
    let shown = err.to_string();
    assert!(
        ["artifacts.dir", "../outside", "climbs above"]
            .iter()
            .all(|p| shown.contains(p)),
        "{shown}"
    );
    assert!(err.source().unwrap().is::<PathError>());
}

#[test]
fn missing_broken_or_symlinked_outside_cartridge_files_are_refused() {
    let (_tmp, root) = empty_repo();
    let not_found = Err(LoadError::Read {
        kind: io::ErrorKind::NotFound,
    });
    assert_eq!(load_from_repo(&root), not_found);
    assert_eq!(load_from_repo(&root.join("no-such-repo")), not_found);

    // Unknown key parse error precedes path containment checks.
    let bad_parse = format!("{}bogus = 1\n", document("artifacts.dir", "../outside"));
    assert_eq!(
        write_and_load(&root, &bad_parse),
        Err(LoadError::Parse(parse_str(&bad_parse).unwrap_err()))
    );

    fs::write(root.join(FILE_NAME), b"schema = 1\n# \xff\n").expect("write bytes");
    match load_from_repo(&root) {
        Err(LoadError::Parse(e)) => assert_eq!(
            (e.kind, e.key, e.line),
            (ParseErrorKind::InvalidUtf8, KeyPath::default(), 2)
        ),
        other => panic!("{other:?}"),
    }

    fs::remove_file(root.join(FILE_NAME)).expect("remove");
    let outside_cart = root.with_file_name("outside").join(FILE_NAME);
    fs::write(&outside_cart, document("artifacts.dir", INSIDE)).expect("write");
    symlink(&outside_cart, root.join(FILE_NAME)).expect("symlink cartridge.toml outside repo");
    assert!(
        load_from_repo(&root).is_err(),
        "cartridge.toml symlinking outside the repo must be refused"
    );
}
