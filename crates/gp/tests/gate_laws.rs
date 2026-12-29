#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};

use gp::{Role as R, ViolationKind as V, count_substantive_code_lines as cnt, *};
use proptest::prelude::*;
use serde::de::DeserializeOwned;
use tempfile::TempDir;

const TEST_DIRS: &str = "test tests __tests__ e2e spec specs benches fixtures test-utils testing";
const C_EXTS: &str = "rs ts tsx js jsx mjs cjs go java kt swift c cc cpp";
const LOCKS: &str = "Cargo.lock package-lock.json pnpm-lock.yaml yarn.lock bun.lock bun.lockb uv.lock poetry.lock go.sum";

fn cfg(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}
fn p(path: &Path) -> &str {
    path.to_str().unwrap()
}
fn set(xs: &[&str]) -> BTreeSet<String> {
    xs.iter().map(|s| (*s).to_owned()).collect()
}
fn lines(n: usize, pre: &str, suf: &str) -> String {
    (0..n).fold(String::new(), |mut s, i| {
        let _ = writeln!(s, "{pre}{i}{suf}");
        s
    })
}
fn rs(n: usize, pfx: &str) -> String {
    lines(n, &format!("pub fn {pfx}_"), "() -> usize { 1 }")
}
fn vp(rep: &GateReport, k: &V) -> BTreeSet<String> {
    rep.violations
        .iter()
        .filter_map(|v| (&v.kind == k).then(|| v.path.clone()).flatten())
        .collect()
}
fn chk(rep: &DoctorReport, name: &str) -> bool {
    rep.checks.iter().find(|c| c.name == name).unwrap().ok
}
fn git_only_path(dir: &Path) -> PathBuf {
    let bin = dir.join("clean-bin");
    fs::create_dir_all(&bin).unwrap();
    let pv = std::env::var_os("PATH").expect("PATH");
    for t in ["git", "sh"] {
        let src = std::env::split_paths(&pv)
            .map(|d| d.join(t))
            .find(|x| x.is_file())
            .expect("bin");
        symlink(src, bin.join(t)).unwrap();
    }
    bin
}
fn cli(line: &str, envs: &[(&str, &str)], clear: bool) -> (i32, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_gp"));
    if clear {
        cmd.env_clear();
    }
    let out = cmd
        .envs(envs.iter().copied())
        .args(line.split_whitespace())
        .output()
        .expect("gp");
    let (so, se) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    (out.status.code().unwrap_or(-1), so.into(), se.into())
}
fn c(line: &str) -> i32 {
    cli(line, &[], false).0
}
fn j<T: DeserializeOwned>(line: &str) -> (i32, T) {
    let (code, out, _) = cli(&format!("{line} --json"), &[], false);
    (code, serde_json::from_str(&out).expect("json"))
}
fn j_clean<T: DeserializeOwned>(line: &str, path: &Path, home: &Path) -> (i32, T) {
    let env = [("PATH", p(path)), ("HOME", p(home))];
    let (code, out, _) = cli(&format!("{line} --json"), &env, true);
    (code, serde_json::from_str(&out).expect("json"))
}
fn write_exec(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    let mut m = fs::metadata(path).unwrap().permissions();
    m.set_mode(0o755);
    fs::set_permissions(path, m).unwrap();
}
fn write_fake_deslop(dir: &Path) -> PathBuf {
    let f = dir.join("deslop-please");
    let sh = r#"#!/bin/sh
set -eu; m=''; a=''; j=0; b="$(basename "$PWD")"
while [ "$#" -gt 0 ]; do case "$1" in
  --version) printf 'deslop-please 0.0.0-fake\n'; exit 0 ;;
  --update-allow) m=u; shift; a="$1" ;; --update-allow=*) m=u; a="${1#*=}" ;;
  --allow) m=c; shift; a="$1" ;; --allow=*) m=c; a="${1#*=}" ;; --json) j=1 ;;
esac; shift; done
scan() { find . -path './.git' -prune -o -type f -print | sort | while IFS= read -r f; do (grep -o 'SLOP_MARKER:[A-Za-z0-9_-]*' "$f" 2>/dev/null || true) | while IFS= read -r t; do printf '%s|%s\n' "${f#./}" "${t#*:}"; done; done; }
[ "$m" = u ] && { scan | while IFS='|' read -r rel id; do [ -z "$rel" ] && continue; printf 'fake_slop %s/%s:%s\n' "$b" "$rel" "$id"; done > "$a"; exit 0; }; [ "$m" = c ] || exit 1
d=''; n=0; tmp="$(mktemp "${TMPDIR:-/tmp}/deslop.XXXXXX")"; scan > "$tmp"
while IFS='|' read -r rel id; do [ -z "$rel" ] && continue; k="${b}/${rel}:${id}"; [ -f "$a" ] && grep -Fxq "fake_slop ${k}" "$a" && continue
  [ "$n" -gt 0 ] && d="${d},"; d="${d}{\"lint\":\"fake_slop\",\"key\":\"${k}\",\"message\":\"found ${id}\",\"file\":\"${rel}\"}"; n=$((n+1)); done < "$tmp"; rm -f "$tmp"
[ "$j" -eq 1 ] && { [ "$n" -eq 0 ] && printf '{"ok":true,"diagnostics":[]}\n' || printf '{"ok":false,"diagnostics":[%s]}\n' "$d"; }
"#;
    write_exec(&f, sh);
    f
}

struct Repo(TempDir);
impl Repo {
    fn new() -> Self {
        let r = Self(TempDir::new().unwrap());
        r.git(&["init", "-q"]);
        r.git(&["config", "core.quotepath", "true"]);
        r
    }
    fn s(&self) -> &str {
        p(self.0.path())
    }
    fn git(&self, args: &[&str]) -> String {
        let env = "GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null \
            GIT_AUTHOR_NAME=O GIT_AUTHOR_EMAIL=o@e.t GIT_COMMITTER_NAME=O GIT_COMMITTER_EMAIL=o@e.t";
        let mut cmd = Command::new("git");
        cmd.current_dir(self.0.path())
            .args(args)
            .envs(env.split_whitespace().filter_map(|e| e.split_once('=')));
        let out = cmd.output().expect("git");
        assert!(out.status.success(), "git {args:?} failed");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }
    fn write(&self, rel: &str, bytes: impl AsRef<[u8]>) {
        let dst = self.0.path().join(rel);
        if let Some(par) = dst.parent() {
            fs::create_dir_all(par).unwrap();
        }
        fs::write(dst, bytes).unwrap();
    }
    fn commit(&self, msg: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", msg]);
        self.git(&["rev-parse", "HEAD"])
    }
    fn args(&self, role: R, base: &str) -> GateArgs {
        GateArgs {
            role,
            base: base.to_owned(),
            cwd: self.0.path().to_path_buf(),
            max_files: 25,
            max_lines: 1000,
            min_code_lines: 15,
            allow_micro: false,
            skip_deslop: true,
            deslop_bin: None,
            cmd: None,
            json: false,
        }
    }
    fn gate(&self, role: R, base: &str) -> GateReport {
        run_gate(&self.args(role, base)).unwrap()
    }
}

// --- Law 1: `is_test_path` reference model + matrix + proptest ---

fn ref_is_test_path(rel_path: &str) -> bool {
    let norm = rel_path.replace('\\', "/");
    let mut s = norm.as_str();
    while let Some(r) = s.strip_prefix("./").or_else(|| s.strip_prefix('/')) {
        s = r;
    }
    let segs: Vec<_> = s.split('/').collect();
    let Some((&last, dirs)) = segs.split_last() else {
        return false;
    };
    if s.is_empty() {
        return false;
    }
    if dirs.iter().any(|d| {
        TEST_DIRS
            .split_whitespace()
            .any(|t| t == d.to_ascii_lowercase())
    }) {
        return true;
    }
    let f = last.to_ascii_lowercase();
    let ends = ["_test.rs", "_tests.rs", "_test.go", "_test.py"]
        .iter()
        .any(|x| f.ends_with(x));
    let py = Path::new(&f)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("py"));
    let exact = matches!(f.as_str(), "test.rs" | "tests.rs") || (f.starts_with("test_") && py);
    exact || ends || f.contains(".test.") || f.contains(".spec.")
}
fn cased(w: &str, m: u8) -> String {
    match m {
        0 => w.to_owned(),
        1 => w.to_ascii_uppercase(),
        _ => w
            .chars()
            .enumerate()
            .map(|(i, c)| [c.to_ascii_uppercase(), c.to_ascii_lowercase()][i & 1])
            .collect(),
    }
}

#[test]
fn is_test_path_matrix_and_negatives() {
    for d in TEST_DIRS.split_whitespace() {
        let (up, mix) = (d.to_ascii_uppercase(), cased(d, 2));
        assert!(is_test_path(&format!("{d}/m.rs")) && is_test_path(&format!("./a/{up}/m.rs")));
        assert!(is_test_path(&format!(".\\{mix}\\m.rs")));
    }
    let pos = "test.rs tests.rs src/TEST.RS ./src/a_test.rs src\\a_tests.rs pkg/a_test.go \
        app/a_test.py app/test_a.py app/TEST_.PY web/a.test.ts web/a.spec.tsx web/a.test.b.js";
    let neg = "./ / tests spec src/lib.rs src/testing_helper.rs src/contest.rs src/speculative.ts \
        src/test_helper.rs src/test.py src/test.ts src/my_test.ts src/foo.test src/testing_dir/a.rs";
    for x in pos.split_whitespace() {
        assert!(is_test_path(x), "pos {x:?}");
    }
    for x in neg.split_whitespace().chain([""]) {
        assert!(!is_test_path(x), "neg {x:?}");
    }
}

proptest! {
    #![proptest_config(cfg(512))]
    #[test]
    fn is_test_path_matches_reference_model(
        pfx in 0usize..6, dirs in prop::collection::vec((0usize..15, 0u8..3, any::<bool>()), 0..4),
        stem in 0usize..12, sc in 0u8..3, ext in 0usize..8, ec in 0u8..3,
    ) {
        let pfxs = ["", "./", "././", "/", ".\\", ".\\.\\"];
        let dwords: Vec<_> = "test tests __tests__ e2e spec specs benches fixtures test-utils testing src crates testing_helper contest speculative".split_whitespace().collect();
        let stems: Vec<_> = "lib test tests test_a a_test a_tests a.test a.spec a.test.b testing_helper contest speculative".split_whitespace().collect();
        let exts = [".rs", ".go", ".py", ".ts", ".tsx", ".js", ".md", ""];
        let mut out = String::from(pfxs[pfx]);
        for (di, m, win) in dirs { out.push_str(&cased(dwords[di], m)); out.push(if win { '\\' } else { '/' }); }
        out.push_str(&cased(stems[stem], sc));
        out.push_str(&cased(exts[ext], ec));
        prop_assert_eq!(is_test_path(&out), ref_is_test_path(&out), "path={:?}", out);
    }
}

// --- Law 2: `count_substantive_code_lines` laws + constructed-model proptests ---

#[test]
fn count_substantive_c_python_lifetimes_and_unsupported() {
    let rs_src = "// h\n/* m\n b */\nfn f<'a>(x: &'a str) -> &'static str // c\n{\n // c\n let g: &'a str = \"https://x /* nc */\";\n let q = '\"'; // c\n let e = '\\''; /* m\n c */\n let u = '\\u{1F600}'; // c\n /* a /* b */ g\n}\n";
    let crlf = rs_src.replace('\n', "\r\n");
    let life = "fn h<'a>(x: &'a str) -> &'static str /* a\nb\n*/\n";
    assert_eq!((cnt("rs", rs_src), cnt(".RS", &crlf)), (8, 8));
    assert_eq!(cnt("rs", life), 1);
    let ts = "const a = \"src/**/*.ts\"; // c\nconst b = 'src/**/*.ts'; /* c */\nconst c = `// x\n// inner\n/* y */\n`;\n/* pure\nblock */\n";
    assert_eq!((cnt("ts", ts), cnt(".TSX", ts)), (6, 6));
    let neutral = "// c\n/* b\nb */\nlet x = \"// s\";\n  \nreturn x;\n";
    for e in C_EXTS.split_whitespace() {
        let up = format!(".{}", e.to_ascii_uppercase());
        assert_eq!((cnt(e, neutral), cnt(&up, neutral)), (2, 2));
    }
    let py = "# c\nx = \"# dbl\" # c\ny = '# sgl'\nz = \"e \\\" # s\"\nw = 'e \\' # s'\nd = \"\"\"\n# in\n\n\"\"\"\nd2 = '''# s'''\n";
    let py_crlf = py.replace('\n', "\r\n");
    assert_eq!((cnt("py", py), cnt(".PY", &py_crlf)), (8, 8));
    let bad = ". md .md toml json yaml txt sh rsx pyi";
    for e in bad.split_whitespace().chain([""]) {
        assert_eq!(cnt(e, neutral), 0, "ext={e:?}");
    }
}

const RS_ATOMS: &[(&str, usize)] = &[
    ("   \t \n", 0),
    ("  // pure\n", 0),
    ("  /* inline */ \n", 0),
    ("  /* m\n c */ \n", 0),
    ("let v = 1;\n", 1),
    ("let s = \"// not /* src/**/*.ts */\"; // ok\n", 1),
    ("fn f<'a>(x: &'a str) -> &'static str /* b\nc */\n", 1),
    ("let c = '\"'; // c\n", 1),
    ("let e = '\\''; /* m\nb */\n", 1),
];
const PY_ATOMS: &[(&str, usize)] = &[
    ("    \n", 0),
    ("  # c\n", 0),
    ("v = 1\n", 1),
    ("s = \"# \\\" dbl\" # e\n", 1),
    ("t = '# \\' sgl' # e\n", 1),
    ("d = \"\"\"\n# in\n\n\"\"\"\n", 3),
    ("d2 = '''# s'''\n", 1),
];
fn check_atoms(ext: &str, up: &str, atoms: &[(&str, usize)], idxs: &[usize]) {
    let (src, exp) = idxs.iter().fold((String::new(), 0), |(mut s, n), &i| {
        s.push_str(atoms[i].0);
        (s, n + atoms[i].1)
    });
    let crlf = src.replace('\n', "\r\n");
    assert_eq!((cnt(ext, &src), cnt(up, &crlf)), (exp, exp));
}
proptest! {
    #![proptest_config(cfg(256))]
    #[test]
    fn count_substantive_rust_matches_model(idxs in prop::collection::vec(0..RS_ATOMS.len(), 0..24)) { check_atoms("rs", ".RS", RS_ATOMS, &idxs); }
    #[test]
    fn count_substantive_python_matches_model(idxs in prop::collection::vec(0..PY_ATOMS.len(), 0..24)) { check_atoms("py", ".PY", PY_ATOMS, &idxs); }
}

// --- Law 3: `run_gate` + CLI (`CARGO_BIN_EXE_gp`) + stateful repo proptest ---

#[test]
fn gate_role_fence_subdir_nul_renames_and_phantom() {
    let r = Repo::new();
    let orig = rs(20, "ex");
    r.write("src/nested/core.rs", rs(20, "c"));
    r.write("tests/ex_test.rs", &orig);
    let base = r.commit("init");
    r.write("src/nested/core.rs", rs(22, "c"));
    r.commit("edit");
    let b = r.gate(R::Builder, &base);
    assert!(b.ok && b.base_sha == base && b.changed_files == 1);
    let mut sub = r.args(R::Oracle, &base);
    sub.cwd = r.0.path().join("src/nested");
    let o = run_gate(&sub).unwrap();
    assert!(!o.ok && o.violations[0].kind == V::RoleFence);
    assert_eq!(o.violations[0].path.as_deref(), Some("src/nested/core.rs"));
    r.write("tests/st_test.rs", rs(20, "st"));
    r.git(&["add", "tests/st_test.rs"]);
    let gcmd = |role| format!("gate --role {role} --cwd {} --skip-deslop", r.s());
    assert_eq!(
        j::<GateReport>(&gcmd("oracle")),
        (0, r.gate(R::Oracle, "HEAD"))
    );
    assert_eq!(
        j::<GateReport>(&gcmd("builder")),
        (2, r.gate(R::Builder, "HEAD"))
    );
    // Phantom staged-then-deleted & staged-then-reverted-on-disk -> 0 changed
    fs::remove_file(r.0.path().join("tests/st_test.rs")).unwrap();
    r.write("tests/ex_test.rs", rs(25, "mod"));
    r.git(&["add", "tests/ex_test.rs"]);
    r.write("tests/ex_test.rs", &orig);
    let ph = r.gate(R::Builder, "HEAD");
    assert!(ph.ok && ph.changed_files == 0 && ph.added_lines == 0 && ph.deleted_lines == 0);
    // Unstaged + untracked + NUL-tricky spaces/Unicode
    r.git(&["reset", "-q", "HEAD"]);
    for f in ["src/my module.rs", "src/café_logic.rs"] {
        r.write(f, rs(20, "u"));
        r.git(&["add", f]);
    }
    for f in ["tests/my spec.rs", "tests/日本語_test.rs"] {
        r.write(f, rs(20, "t"));
    }
    let bv = vp(&r.gate(R::Builder, "HEAD"), &V::RoleFence);
    let ov = vp(&r.gate(R::Oracle, "HEAD"), &V::RoleFence);
    assert_eq!(bv, set(&["tests/my spec.rs", "tests/日本語_test.rs"]));
    assert_eq!(ov, set(&["src/my module.rs", "src/café_logic.rs"]));
    assert!(r.gate(R::Full, "HEAD").ok);
    // Bidirectional renames check both sides and count as 1 file
    let hit = |rep: &GateReport, s| {
        !rep.ok && rep.changed_files == 1 && vp(rep, &V::RoleFence).iter().any(|x| x.contains(s))
    };
    for (src, dst) in [("tests/a.rs", "src/a.rs"), ("src/a.rs", "tests/a.rs")] {
        let rr = Repo::new();
        rr.write(src, rs(25, "rn"));
        rr.commit("base");
        fs::create_dir_all(rr.0.path().join(dst).parent().unwrap()).unwrap();
        rr.git(&["mv", src, dst]);
        assert!(hit(&rr.gate(R::Builder, "HEAD"), "tests/a.rs"));
        assert!(hit(&rr.gate(R::Oracle, "HEAD"), "src/a.rs"));
        let fr = rr.gate(R::Full, "HEAD");
        assert!(fr.ok && fr.changed_files == 1);
    }
}

#[test]
fn gate_micro_file_and_blast_radius_laws() {
    let r = Repo::new();
    r.write("src/small.rs", "fn a(){}\nfn b(){}\n");
    r.write("src/ren.rs", "fn r(){}\n");
    r.write("Cargo.lock", "v=3\n");
    r.write("src/app.rs", rs(20, "app"));
    r.commit("base");
    r.git(&["mv", "src/ren.rs", "src/ren2.rs"]);
    r.write("src/small.rs", "fn a(){}\nfn b(){}\nfn c(){}\n");
    r.write("src/empty.rs", "");
    r.write("src/c.rs", "// a\n/* b */\n");
    let exempt = "src/sub/mod.rs src/sub/lib.rs src/w/index.ts src/w/a/index.tsx \
        src/w/b/index.js src/w/c/index.mjs src/w/types.d.ts docs/a.md tests/t_test.rs";
    for x in exempt.split_whitespace() {
        r.write(x, "export const x = 1;\n");
    }
    r.write("src/fifteen.rs", rs(15, "ok"));
    assert!(r.gate(R::Full, "HEAD").ok);
    r.write("src/fourteen.rs", rs(14, "f"));
    let pad = format!("{}{}", lines(20, "// c", ""), rs(5, "p"));
    r.write("src/padded.rs", pad);
    r.git(&["add", "src/padded.rs"]);
    let mv = vp(&r.gate(R::Full, "HEAD"), &V::MicroFile);
    assert_eq!(mv, set(&["src/fourteen.rs", "src/padded.rs"]));
    let mut a = r.args(R::Full, "HEAD");
    a.allow_micro = true;
    assert!(run_gate(&a).unwrap().ok);
    a.allow_micro = false;
    for (min, exp) in [(0, true), (5, true), (6, false)] {
        a.min_code_lines = min;
        assert_eq!(run_gate(&a).unwrap().ok, exp);
    }
    let g = |x: &str| c(&format!("gate --cwd {} --skip-deslop {x}", r.s()));
    let got = [g(""), g("--allow-micro"), g("--min-code-lines 0")];
    assert_eq!(got, [2, 0, 0]);
    // Blast radius + lockfile/binary exclusion + violation order
    r.commit("mid");
    let lock = lines(120, "p", " = \"1.0\"");
    for lf in LOCKS.split_whitespace() {
        r.write(lf, &lock);
    }
    r.write("src/app.rs", rs(30, "app"));
    r.write("blob.bin", [0xFFu8, 0xFE, 0x00, 0x80]);
    let mut ba = r.args(R::Full, "HEAD");
    (ba.max_files, ba.max_lines) = (0, 10);
    let rep = run_gate(&ba).unwrap();
    assert!(rep.ok && rep.added_lines == 10 && rep.changed_files == 11);
    ba.max_lines = 9;
    assert_eq!(run_gate(&ba).unwrap().violations[0].kind, V::MaxLines);
    (ba.max_lines, ba.max_files) = (0, rep.changed_files);
    assert!(run_gate(&ba).unwrap().ok);
    ba.max_files = rep.changed_files - 1;
    assert_eq!(run_gate(&ba).unwrap().violations[0].kind, V::MaxFiles);
    r.write("tests/bad_test.rs", rs(20, "bt"));
    r.write("src/tiny.rs", "pub fn t() {}\n");
    let mut ord = r.args(R::Builder, "HEAD");
    (ord.max_files, ord.max_lines) = (1, 1);
    let vs = run_gate(&ord).unwrap().violations;
    let ks: Vec<_> = vs.into_iter().map(|v| v.kind).collect();
    assert_eq!(ks, [V::RoleFence, V::MicroFile, V::MaxFiles, V::MaxLines]);
}

#[test]
fn gate_deslop_cmd_and_operational_errors() {
    let r = Repo::new();
    let tools = TempDir::new().unwrap();
    let td = tools.path();
    let fake = write_fake_deslop(td);
    let (rs_dir, fb) = (r.s(), p(&fake));
    let rg = |a: &GateArgs| run_gate(a).unwrap();
    r.write("ROOT_MARK", "ok\n");
    let leg = format!("{}// SLOP_MARKER:base_debt\n", rs(20, "leg"));
    r.write("src/nested/legacy.rs", leg);
    r.commit("base");
    r.write("src/feat.rs", rs(20, "f"));
    let mut a = r.args(R::Builder, "HEAD");
    (a.skip_deslop, a.deslop_bin) = (false, Some(fake.clone()));
    assert_eq!(rg(&a).deslop_status, "passed");
    // Linked worktree with distinct folder basename must still suppress `<base>` debt via rekey
    let wt = td.join("wt-linked");
    r.git(&["worktree", "add", "-q", "-d", p(&wt), "HEAD"]);
    let mut wa = a.clone();
    wa.cwd = wt.clone();
    assert!(rg(&wa).ok && rg(&wa).deslop_status == "passed");
    fs::write(
        wt.join("src/wt.rs"),
        format!("{}// SLOP_MARKER:wt_slop\n", rs(20, "w")),
    )
    .unwrap();
    assert!(!rg(&wa).ok && rg(&wa).violations[0].kind == V::DeslopRegression);
    let slop = format!("{}// SLOP_MARKER:new_slop\n", rs(20, "f"));
    r.write("src/feat.rs", slop);
    let fail = rg(&a);
    let v0 = &fail.violations[0];
    assert!(!fail.ok && fail.deslop_status == "failed" && fail.violations.len() == 1);
    assert!(v0.kind == V::DeslopRegression && v0.path.as_deref() == Some("src/feat.rs"));
    assert_eq!(v0.message, "[fake_slop] found new_slop");
    let reg = format!("gate --role builder --cwd {rs_dir} --deslop-bin {fb}");
    assert_eq!(j::<GateReport>(&reg), (2, fail));
    a.skip_deslop = true;
    assert_eq!(rg(&a).deslop_status, "skipped");
    a.skip_deslop = false;
    let (miss, noex, badj) = (td.join("no"), td.join("nx"), td.join("bj"));
    fs::write(&noex, "#!/bin/sh\n").unwrap();
    let bj = "#!/bin/sh\n[ \"$1\" = --update-allow ] && { : > \"$2\"; exit 0; }\nprintf bad\n";
    write_exec(&badj, bj);
    for bad in [&miss, &noex, &badj] {
        a.deslop_bin = Some(bad.clone());
        assert!(run_gate(&a).is_err());
    }
    let ms = p(&miss);
    assert_eq!(c(&format!("gate --cwd {rs_dir} --deslop-bin {ms}")), 1);
    let (cpath, ehome) = (git_only_path(td), td.join("h"));
    fs::create_dir_all(&ehome).unwrap();
    let ucmd = format!("gate --role builder --cwd {rs_dir}");
    let (cu, ru) = j_clean::<GateReport>(&ucmd, &cpath, &ehome);
    assert!(cu == 0 && ru.deslop_status == "unavailable");
    // `--cmd` runs in repo root from nested cwd, fails on non-zero, skipped on structural violation
    let mut ca = r.args(R::Builder, "HEAD");
    ca.cwd = r.0.path().join("src/nested");
    ca.cmd = Some("test -f ROOT_MARK".into());
    assert_eq!(rg(&ca).cmd_exit, Some(0));
    ca.cmd = Some("exit 7".into());
    let cf = rg(&ca);
    assert!(!cf.ok && cf.cmd_exit == Some(7) && cf.violations[0].kind == V::CommandFailed);
    let mark = td.join("cmd-ran");
    r.write("tests/viol_test.rs", rs(20, "v"));
    ca.cmd = Some(format!("touch '{}' && exit 1", mark.display()));
    let cs = rg(&ca);
    assert!(!cs.ok && cs.cmd_exit.is_none() && !mark.exists());
    let plain = td.join("plain");
    fs::create_dir_all(&plain).unwrap();
    let ps = p(&plain);
    for arg in [
        format!("--cwd {ms}"),
        format!("--cwd {ps}"),
        format!("--cwd {rs_dir} --base no-ref"),
    ] {
        let (code, _, err) = cli(&format!("gate {arg} --skip-deslop"), &[], false);
        assert!(code == 1 && !err.trim().is_empty());
    }
}

fn slot_rs(slot: usize, n: usize, rev: u8) -> String {
    match slot {
        0 => lines(n, &format!("pub const A_R{rev}_"), ": u32 = 1;"),
        1 => lines(n, &format!("pub struct B_R{rev}_"), "(pub i64);"),
        2 => lines(n, &format!("pub enum G_R{rev}_"), " { T }"),
        _ => lines(n, &format!("pub type D_R{rev}_"), " = [u8; 2];"),
    }
}
proptest! {
    #![proptest_config(cfg(20))]
    #[test]
    fn gate_stateful_repo_sequence_matches_model(ops in prop::collection::vec((0u8..5, 0usize..4, 1u8..5), 1..7)) {
        const SLOTS: [&str; 4] = ["src/a.rs", "src/b.rs", "tests/x_test.rs", "tests/y_test.rs"];
        let r = Repo::new();
        let base = BTreeMap::from([(SLOTS[0], Some(slot_rs(0, 20, 0))), (SLOTS[1], None), (SLOTS[2], Some(slot_rs(2, 20, 0))), (SLOTS[3], None)]);
        r.write(SLOTS[0], base[SLOTS[0]].as_ref().unwrap());
        r.write(SLOTS[2], base[SLOTS[2]].as_ref().unwrap());
        let sha = r.commit("seed");
        let mut disk = base.clone();
        for (op, s, rev) in ops {
            let path = r.0.path().join(SLOTS[s]);
            match op {
                0 => { let b = slot_rs(s, 20 + usize::from(rev), rev); r.write(SLOTS[s], &b); disk.insert(SLOTS[s], Some(b)); }
                1 if path.exists() => { r.git(&["add", SLOTS[s]]); }
                2 if path.exists() => { fs::remove_file(&path).unwrap(); disk.insert(SLOTS[s], None); }
                3 => if let Some(orig) = &base[SLOTS[s]] { r.write(SLOTS[s], orig); disk.insert(SLOTS[s], Some(orig.clone())); } else { if path.exists() { fs::remove_file(&path).unwrap(); } disk.insert(SLOTS[s], None); }
                4 if !r.git(&["status", "--porcelain"]).is_empty() => { r.commit("step"); }
                _ => {}
            }
        }
        let changed: Vec<_> = SLOTS.into_iter().filter(|k| disk[k] != base[k]).collect();
        let full = r.gate(R::Full, &sha);
        prop_assert!(full.ok && full.changed_files == changed.len());
        prop_assert_eq!(r.gate(R::Builder, &sha).ok, !changed.iter().any(|x| ref_is_test_path(x)));
        prop_assert_eq!(r.gate(R::Oracle, &sha).ok, !changed.iter().any(|x| !ref_is_test_path(x)));
    }
}

// --- Law 4: `run_link` + `run_doctor` inside `TempDir` (never touches host `$HOME`) ---

#[test]
fn link_and_doctor_laws() {
    let tmp = TempDir::new().unwrap();
    let td = tmp.path();
    let (home, shelf) = (td.join("home"), td.join("skills"));
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(shelf.join("not-a-skill")).unwrap();
    fs::write(shelf.join("INDEX.md"), "ignore\n").unwrap();
    for s in ["zeta", "alpha"] {
        fs::create_dir_all(shelf.join(s)).unwrap();
        fs::write(shelf.join(s).join("SKILL.md"), format!("# {s}\n")).unwrap();
    }
    let canon = fs::canonicalize(&shelf).unwrap();
    let fake = write_fake_deslop(td);
    let (hs, ss) = (p(&home), p(&shelf));
    let lcmd = |x: &str| format!("link --skills-dir {ss} --home {hs} {x}");
    let dcmd = |x: &str| format!("doctor --skills-dir {ss} --home {hs} {x}");
    let is_link = |lp: &Path, s| {
        fs::symlink_metadata(lp).unwrap().file_type().is_symlink()
            && fs::canonicalize(lp).unwrap() == canon.join(s)
    };
    let la = LinkArgs {
        skills_dir: Some(shelf.clone()),
        home: Some(home.clone()),
        force: false,
        json: false,
    };
    let rep = run_link(&la).unwrap();
    assert!(rep.ok && rep.skills == ["alpha", "zeta"] && rep.linked == 6 && rep.errors.is_empty());
    assert!(!home.join(".gemini").exists());
    for tgt in [".omp/agent/skills", ".claude/skills", ".codex/skills"] {
        for s in ["alpha", "zeta"] {
            assert!(is_link(&home.join(tgt).join(s), s));
        }
        assert!(!home.join(tgt).join("not-a-skill").exists());
    }
    // Stale symlink repair without --force; real-dir collision refused (exit 2) then forced (exit 0)
    let stale = home.join(".claude/skills/alpha");
    fs::remove_file(&stale).unwrap();
    symlink(td.join("missing-target"), &stale).unwrap();
    assert!(run_link(&la).unwrap().ok && is_link(&stale, "alpha"));
    let col = home.join(".codex/skills/alpha");
    fs::remove_file(&col).unwrap();
    fs::create_dir_all(&col).unwrap();
    fs::write(col.join("keep.txt"), "safe").unwrap();
    let (c_ref, r_ref) = j::<LinkReport>(&lcmd(""));
    assert!(c_ref == 2 && !r_ref.ok && !r_ref.errors.is_empty() && r_ref.linked == 5);
    assert!(col.join("keep.txt").exists());
    let (c_frc, r_frc) = j::<LinkReport>(&lcmd("--force"));
    assert!(c_frc == 0 && r_frc.ok && r_frc.linked == 6 && is_link(&col, "alpha"));
    let (empty_shelf, miss) = (td.join("empty-shelf"), td.join("no"));
    fs::create_dir_all(empty_shelf.join("nope")).unwrap();
    for bad in [&miss, &empty_shelf] {
        assert_eq!(c(&format!("link --skills-dir {} --home {hs}", p(bad))), 1);
    }
    assert_eq!(cli(&format!("link --skills-dir {ss}"), &[], true).0, 1);
    // Doctor: all 7 checks, unrelated vs polluted .gemini/config/skills/<skill>, broken link, deslop
    let da = DoctorArgs {
        skills_dir: Some(shelf.clone()),
        home: Some(home.clone()),
        deslop_bin: Some(fake.clone()),
        json: false,
    };
    let doc = run_doctor(&da).unwrap();
    let all7 =
        "git skills_shelf omp_links claude_links codex_links gemini_trunk_clean deslop_please";
    assert!(doc.ok && all7.split_whitespace().all(|k| chk(&doc, k)));
    let gem = home.join(".gemini/config/skills");
    fs::create_dir_all(gem.join("unrelated")).unwrap();
    assert!(run_doctor(&da).unwrap().ok);
    fs::create_dir_all(gem.join("alpha")).unwrap();
    let (c_gem, r_gem) = j::<DoctorReport>(&dcmd(&format!("--deslop-bin {}", p(&fake))));
    assert!(c_gem == 2 && !r_gem.ok && !chk(&r_gem, "gemini_trunk_clean"));
    fs::remove_dir_all(gem.join("alpha")).unwrap();
    let wrong = td.join("wrong-existing");
    fs::create_dir_all(&wrong).unwrap();
    let zeta_link = home.join(".omp/agent/skills/zeta");
    fs::remove_file(&zeta_link).unwrap();
    assert!(!chk(&run_doctor(&da).unwrap(), "omp_links"));
    symlink(&wrong, &zeta_link).unwrap();
    assert!(!chk(&run_doctor(&da).unwrap(), "omp_links"));
    run_link(&la).unwrap();
    let bad = td.join("bad-deslop");
    write_exec(&bad, "#!/bin/sh\nexit 1\n");
    let (c_bad, r_bad) = j::<DoctorReport>(&dcmd(&format!("--deslop-bin {}", p(&bad))));
    assert!(c_bad == 2 && !chk(&r_bad, "deslop_please"));
    assert_eq!(c(&dcmd(&format!("--deslop-bin {}", p(&miss)))), 1);
    let (c_opt, r_opt) = j_clean::<DoctorReport>(&dcmd(""), &git_only_path(td), &home);
    let dc = r_opt
        .checks
        .iter()
        .find(|x| x.name == "deslop_please")
        .unwrap();
    assert!(c_opt == 0 && r_opt.ok && dc.ok && dc.detail == "optional (not found)");
}
