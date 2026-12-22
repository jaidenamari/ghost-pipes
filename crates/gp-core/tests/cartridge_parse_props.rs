//! Properties and conformance checks for the strict `cartridge.toml` parser.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use gp_core::cartridge::{
    ArtifactKind, Artifacts, Cartridge, DevSurface, ExitOracle, Inspector, KeyPath, KeySegment,
    ParseError, ParseErrorKind, Renderer, Tube, TubeId, ValueRejection, ValueType, parse_bytes,
    parse_str, render,
};
use proptest::collection::{btree_map, btree_set, vec};
use proptest::prelude::*;
use proptest::sample::{Index, select};

const TUBES: [TubeId; 6] = [
    TubeId::Design,
    TubeId::Discovery,
    TubeId::Surgical,
    TubeId::Ui,
    TubeId::Swarm,
    TubeId::Migration,
];

fn key(name: &str) -> KeySegment {
    KeySegment::Key(name.to_owned())
}

fn child(path: &[KeySegment], name: &str) -> Vec<KeySegment> {
    path.iter().cloned().chain([key(name)]).collect()
}

fn keys_of(path: &[KeySegment]) -> Vec<&str> {
    path.iter()
        .filter_map(|seg| match seg {
            KeySegment::Key(name) => Some(name.as_str()),
            KeySegment::Index(_) => None,
        })
        .collect()
}

fn parse_path(spec: &str) -> Vec<KeySegment> {
    if spec.is_empty() {
        return Vec::new();
    }
    spec.split('.')
        .map(|p| {
            p.parse::<usize>()
                .map_or_else(|_| key(p), KeySegment::Index)
        })
        .collect()
}

fn text() -> impl Strategy<Value = String> {
    let tricky: Vec<&str> = "| |# c|a\\b|say \"hi\"|t\tx|a\nb|a\r\nb|\u{e9}\u{2713}|[t]|\"\"\"|\0"
        .split('|')
        .collect();
    prop_oneof![
        4 => "[a-z0-9_.*/-]{0,16}",
        2 => vec(any::<char>(), 0..8).prop_map(|cs| cs.into_iter().collect::<String>()),
        1 => select(tricky).prop_map(str::to_owned),
    ]
}

fn argv() -> impl Strategy<Value = Vec<String>> {
    (text(), vec(text(), 0..3)).prop_map(|(h, tail)| {
        std::iter::once(if h.is_empty() { "run".to_owned() } else { h })
            .chain(tail)
            .collect()
    })
}

fn slug() -> impl Strategy<Value = String> {
    prop_oneof![4 => "[a-z][a-z0-9_-]{0,7}", 1 => "[a-z]", 1 => "[a-z][a-z0-9_-]{31}"]
}

fn any_cartridge() -> impl Strategy<Value = Cartridge> {
    let ins = btree_map(slug(), argv(), 0..=2).prop_map(|m| {
        m.into_iter()
            .map(|(name, argv)| Inspector { name, argv })
            .collect()
    });
    let exits = btree_map(slug(), (argv(), vec(text(), 0..2)), 0..=2).prop_map(|m| {
        m.into_iter()
            .map(|(name, (argv, artifacts))| ExitOracle {
                name,
                argv,
                artifacts,
            })
            .collect::<Vec<_>>()
    });
    let kinds = btree_set(
        select(
            &[
                ArtifactKind::Sequence,
                ArtifactKind::Architecture,
                ArtifactKind::Flow,
                ArtifactKind::UiMock,
            ][..],
        ),
        1..=4,
    );
    let rends = btree_map(
        slug(),
        (
            kinds,
            proptest::option::of(argv()),
            proptest::option::of(argv()),
            any::<bool>(),
        ),
        0..=2,
    )
    .prop_map(|m| {
        m.into_iter()
            .map(|(name, (kinds, render, check, self_contained))| Renderer {
                name,
                kinds,
                render,
                check,
                self_contained,
            })
            .collect()
    });
    let arts = proptest::option::of(
        (text(), rends).prop_map(|(dir, renderers)| Artifacts { dir, renderers }),
    );
    (
        vec(text(), 0..3),
        proptest::option::of((argv(), argv())),
        btree_map(select(&TUBES[..]), vec(text(), 0..2), 0..=4),
        ins,
        vec(text(), 0..3),
        exits,
        arts,
    )
        .prop_map(
            |(
                worktree_links,
                dev,
                tubes,
                inspectors,
                mut protected_paths,
                exit_oracle,
                artifacts,
            )| {
                if exit_oracle.is_empty() && protected_paths.is_empty() {
                    protected_paths.push("tests/**".to_owned());
                }
                Cartridge {
                    worktree_links,
                    dev_surface: dev.map(|(attach, teardown)| DevSurface { attach, teardown }),
                    tubes: tubes
                        .into_iter()
                        .map(|(id, context_packs)| (id, Tube { context_packs }))
                        .collect(),
                    inspectors,
                    protected_paths,
                    exit_oracle,
                    artifacts,
                }
            },
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    Schema,
    Text,
    Texts,
    Argv,
    Name,
    Kinds,
    Flag,
}

impl Rule {
    const fn ty(self) -> ValueType {
        match self {
            Self::Schema => ValueType::Integer,
            Self::Text | Self::Name => ValueType::String,
            Self::Flag => ValueType::Boolean,
            Self::Texts | Self::Argv | Self::Kinds => ValueType::Array,
        }
    }
}

#[derive(Clone)]
struct Kv {
    key: String,
    val: String,
    elems: Vec<String>,
    rule: Rule,
    required: bool,
}

#[derive(Clone)]
struct Section {
    header: Option<String>,
    path: Vec<KeySegment>,
    kvs: Vec<Kv>,
}

fn kv(k: &str, raw: &str, rule: Rule, required: bool) -> Kv {
    let is_arr = matches!(rule, Rule::Texts | Rule::Argv | Rule::Kinds);
    let items: Vec<&str> = if raw.is_empty() && is_arr {
        Vec::new()
    } else {
        raw.split('|').collect()
    };
    let quoted: Vec<String> = items.iter().map(|s| format!("\"{s}\"")).collect();
    let val = match rule {
        Rule::Schema | Rule::Flag => raw.to_owned(),
        Rule::Text | Rule::Name => quoted[0].clone(),
        _ => format!("[{}]", quoted.join(", ")),
    };
    Kv {
        key: k.to_owned(),
        val,
        elems: if is_arr { quoted } else { Vec::new() },
        rule,
        required,
    }
}

const FULL_SPEC: &[(&str, &str, &str)] = &[
    ("", "", "schema:I:1:1"),
    (
        "worktree",
        "[worktree]",
        "links:L:1:.env.local|node_modules",
    ),
    (
        "dev_surface",
        "[dev_surface]",
        "attach:A:1:scripts/dev-surface|attach;teardown:A:1:scripts/dev-surface|teardown",
    ),
    (
        "tubes.design",
        "[tubes.design]",
        "context:L:1:docs/sheets/SPEC.md",
    ),
    (
        "tubes.surgical",
        "[tubes.surgical]",
        "context:L:1:docs/architecture.md|docs/ROADMAP.md",
    ),
    (
        "inspectors.0",
        "[[inspectors]]",
        "name:N:1:logs;argv:A:1:scripts/logs-ro",
    ),
    (
        "inspectors.1",
        "[[inspectors]]",
        "name:N:1:db;argv:A:1:scripts/db-ro|--json",
    ),
    (
        "oracle",
        "[oracle]",
        "protected:L:0:tests/**|proptest-regressions/**",
    ),
    (
        "oracle.exit.0",
        "[[oracle.exit]]",
        "name:N:1:hygiene;argv:A:1:cargo|test|--locked;artifacts:L:0:proptest-regressions/**",
    ),
    (
        "oracle.exit.1",
        "[[oracle.exit]]",
        "name:N:1:lint;argv:A:1:cargo|clippy;artifacts:L:0:",
    ),
    ("artifacts", "[artifacts]", "dir:S:1:docs/design"),
    (
        "artifacts.renderers.0",
        "[[artifacts.renderers]]",
        "name:N:1:sheet;kinds:K:1:architecture|ui-mock;render:A:0:node|docs/sheets/bundle.mjs;check:A:0:node|docs/sheets/shot.mjs;self_contained:B:0:true",
    ),
    (
        "artifacts.renderers.1",
        "[[artifacts.renderers]]",
        "name:N:1:mermaid;kinds:K:1:sequence|flow;render:A:0:mmdc|--input;self_contained:B:0:false",
    ),
];

fn full_sections() -> Vec<Section> {
    FULL_SPEC
        .iter()
        .map(|&(p, hdr, fields)| {
            let kvs = fields
                .split(';')
                .map(|e| {
                    let parts: Vec<&str> = e.splitn(4, ':').collect();
                    let rule = match parts[1] {
                        "I" => Rule::Schema,
                        "S" => Rule::Text,
                        "L" => Rule::Texts,
                        "A" => Rule::Argv,
                        "N" => Rule::Name,
                        "K" => Rule::Kinds,
                        _ => Rule::Flag,
                    };
                    kv(parts[0], parts[3], rule, parts[2] == "1")
                })
                .collect();
            Section {
                header: (!hdr.is_empty()).then(|| hdr.to_owned()),
                path: parse_path(p),
                kvs,
            }
        })
        .collect()
}

fn render_sections(sections: &[Section]) -> (String, Vec<usize>, Vec<Vec<usize>>) {
    let (mut lines, mut hdr_lines, mut kv_lines) = (Vec::new(), Vec::new(), Vec::new());
    for sec in sections {
        if let Some(hdr) = &sec.header {
            lines.extend([String::new(), hdr.clone()]);
            hdr_lines.push(lines.len());
        } else {
            hdr_lines.push(1);
        }
        kv_lines.push(
            sec.kvs
                .iter()
                .map(|it| {
                    lines.push(format!("{} = {}", it.key, it.val));
                    lines.len()
                })
                .collect(),
        );
    }
    (format!("{}\n", lines.join("\n")), hdr_lines, kv_lines)
}

fn assert_err(doc: &str, kind: ParseErrorKind, path: Vec<KeySegment>, line: usize) {
    assert!(doc.parse::<toml::Table>().is_ok(), "not valid TOML:\n{doc}");
    let want = ParseError {
        kind,
        key: KeyPath(path),
        line,
    };
    assert_eq!(parse_str(doc), Err(want.clone()), "\n{doc}");
    assert_eq!(parse_bytes(doc.as_bytes()), Err(want), "\n{doc}");
}

const SAMPLES: [(&str, ValueType); 7] = [
    ("7", ValueType::Integer),
    ("\"seven\"", ValueType::String),
    ("true", ValueType::Boolean),
    ("7.5", ValueType::Float),
    ("1979-05-27T07:32:00Z", ValueType::Datetime),
    ("[\"two\"]", ValueType::Array),
    ("{ a = 1 }", ValueType::Table),
];

proptest! {
    #![proptest_config(common::proptest_cases(192))]

    #[test]
    fn valid_cartridges_round_trip(cartridge in any_cartridge(), crlf in any::<bool>()) {
        let mut text = render(&cartridge);
        if crlf {
            text = text.replace('\n', "\r\n");
        }
        prop_assert_eq!(parse_str(&text), Ok(cartridge.clone()), "\n{}", text);
        prop_assert_eq!(parse_bytes(text.as_bytes()), Ok(cartridge.clone()), "\n{}", text);
        prop_assert_eq!(render(&cartridge), render(&cartridge.clone()));
    }
}

fn wrong_ty(expected: ValueType, found: ValueType) -> ParseErrorKind {
    ParseErrorKind::WrongType { expected, found }
}

#[test]
fn full_cartridge_refuses_unknown_keys_and_headers_in_every_table() {
    let base = full_sections();
    let parsed = parse_str(&render_sections(&base).0).expect("full cartridge parses");
    assert_eq!(parsed.artifacts.as_ref().unwrap().renderers.len(), 2);
    assert_eq!(parse_str(&render(&parsed)), Ok(parsed));

    for s in 0..base.len() {
        let bogus_path = child(&base[s].path, "bogus");
        for slot in 0..=base[s].kvs.len() {
            let mut secs = base.clone();
            secs[s]
                .kvs
                .insert(slot, kv("bogus", "1", Rule::Schema, false));
            let (text, _, kv_lines) = render_sections(&secs);
            assert_err(
                &text,
                ParseErrorKind::UnknownKey,
                bogus_path.clone(),
                kv_lines[s][slot],
            );
        }
        let dotted = keys_of(&base[s].path)
            .into_iter()
            .chain(["bogus"])
            .collect::<Vec<_>>()
            .join(".");
        for hdr in [format!("[{dotted}]"), format!("[[{dotted}]]")] {
            let mut secs = base.clone();
            secs.insert(
                s + 1,
                Section {
                    header: Some(hdr),
                    path: bogus_path.clone(),
                    kvs: vec![kv("x", "1", Rule::Schema, false)],
                },
            );
            let (text, hdr_lines, _) = render_sections(&secs);
            assert_err(
                &text,
                ParseErrorKind::UnknownKey,
                bogus_path.clone(),
                hdr_lines[s + 1],
            );
        }
    }
    let mut bad_tube = base;
    bad_tube.push(Section {
        header: Some("[tubes.deploy]".into()),
        path: parse_path("tubes.deploy"),
        kvs: vec![kv("context", "", Rule::Texts, true)],
    });
    let (text, hdr_lines, _) = render_sections(&bad_tube);
    assert_err(
        &text,
        ParseErrorKind::UnknownKey,
        parse_path("tubes.deploy"),
        *hdr_lines.last().unwrap(),
    );
}

#[test]
fn full_cartridge_checks_every_type_required_key_and_value_rule() {
    let base = full_sections();
    for (s, sec) in base.iter().enumerate() {
        for (i, item) in sec.kvs.iter().enumerate() {
            let path = child(&sec.path, &item.key);
            for (raw, found) in SAMPLES {
                if found != item.rule.ty() {
                    let mut secs = base.clone();
                    raw.clone_into(&mut secs[s].kvs[i].val);
                    let (doc, _, kv_lines) = render_sections(&secs);
                    assert_err(
                        &doc,
                        wrong_ty(item.rule.ty(), found),
                        path.clone(),
                        kv_lines[s][i],
                    );
                }
                for idx in 0..item.elems.len() {
                    if found != ValueType::String {
                        let mut secs = base.clone();
                        let mut elems = item.elems.clone();
                        elems[idx] = raw.to_owned();
                        secs[s].kvs[i].val = format!("[{}]", elems.join(", "));
                        let (doc, _, kv_lines) = render_sections(&secs);
                        let ep = path
                            .iter()
                            .cloned()
                            .chain([KeySegment::Index(idx)])
                            .collect();
                        assert_err(&doc, wrong_ty(ValueType::String, found), ep, kv_lines[s][i]);
                    }
                }
            }
            if item.required {
                let mut secs = base.clone();
                secs[s].kvs.remove(i);
                let (doc, hdr_lines, _) = render_sections(&secs);
                assert_err(&doc, ParseErrorKind::MissingKey, path.clone(), hdr_lines[s]);
            }
            check_field_rules(&base, s, i, item.rule, &path);
        }
    }
    check_section_types(&base);
}

fn check_field_rules(base: &[Section], s: usize, i: usize, rule: Rule, path: &[KeySegment]) {
    let check = |val: &str, kind: ParseErrorKind, target: Vec<KeySegment>| {
        let mut secs = base.to_vec();
        val.clone_into(&mut secs[s].kvs[i].val);
        let (doc, _, lines) = render_sections(&secs);
        assert_err(&doc, kind, target, lines[s][i]);
    };
    let inv = |reason| ParseErrorKind::InvalidValue { reason };
    let idx_path = |n| path.iter().cloned().chain([KeySegment::Index(n)]).collect();
    match rule {
        Rule::Schema => {
            for bad in [0_i64, 2, -1] {
                check(
                    &bad.to_string(),
                    ParseErrorKind::UnsupportedSchema { found: bad },
                    path.to_vec(),
                );
            }
        }
        Rule::Name => {
            for bad in ["\"\"", "\"Bad\"", "\"1bad\"", "\"bad name\""] {
                check(bad, inv(ValueRejection::MalformedName), path.to_vec());
            }
            if matches!(base[s].path.last(), Some(KeySegment::Index(1))) {
                check(
                    &base[s - 1].kvs[0].val,
                    inv(ValueRejection::Duplicate),
                    path.to_vec(),
                );
            }
        }
        Rule::Argv => {
            check("[]", inv(ValueRejection::Empty), path.to_vec());
            check("[\"\"]", inv(ValueRejection::Empty), idx_path(0));
        }
        Rule::Kinds => {
            check("[]", inv(ValueRejection::Empty), path.to_vec());
            check(
                "[\"diagram\"]",
                inv(ValueRejection::UnknownVariant),
                idx_path(0),
            );
            check(
                "[\"flow\", \"flow\"]",
                inv(ValueRejection::Duplicate),
                idx_path(1),
            );
        }
        Rule::Text | Rule::Texts | Rule::Flag => {}
    }
}

fn check_section_types(base: &[Section]) {
    for (spec, expected) in [
        ("worktree", ValueType::Table),
        ("dev_surface", ValueType::Table),
        ("tubes", ValueType::Table),
        ("tubes.design", ValueType::Table),
        ("inspectors", ValueType::Array),
        ("oracle", ValueType::Table),
        ("oracle.exit", ValueType::Array),
        ("artifacts", ValueType::Table),
        ("artifacts.renderers", ValueType::Array),
    ] {
        let target: Vec<&str> = spec.split('.').collect();
        for (raw, found) in SAMPLES.into_iter().filter(|(_, f)| *f != expected) {
            let mut secs: Vec<Section> = base
                .iter()
                .filter(|sec| !keys_of(&sec.path).starts_with(&target))
                .cloned()
                .collect();
            let (name, parent_keys) = target.split_last().unwrap();
            let parent_path: Vec<KeySegment> = parent_keys.iter().map(|k| key(k)).collect();
            let p_idx = secs
                .iter()
                .position(|sec| sec.path == parent_path)
                .unwrap_or_else(|| {
                    secs.insert(
                        1,
                        Section {
                            header: Some("[tubes]".into()),
                            path: parent_path.clone(),
                            kvs: Vec::new(),
                        },
                    );
                    1
                });
            secs[p_idx].kvs.push(Kv {
                key: (*name).into(),
                val: raw.into(),
                elems: Vec::new(),
                rule: Rule::Text,
                required: false,
            });
            let (doc, _, kv_lines) = render_sections(&secs);
            assert_err(
                &doc,
                wrong_ty(expected, found),
                child(&parent_path, name),
                *kv_lines[p_idx].last().unwrap(),
            );
        }
    }
}

fn fuzz_bytes() -> impl Strategy<Value = Vec<u8>> {
    let byte = prop_oneof![3 => select(b"\"'[]{}=,.#\\\n\r \t\x00\x7f\xff\xc3-_0aZ".to_vec()), 1 => any::<u8>()];
    let mutated = (
        any_cartridge(),
        vec((0..4_u8, any::<Index>(), any::<Index>(), byte), 1..4),
    )
        .prop_map(|(cart, edits)| {
            let mut bytes = render(&cart).into_bytes();
            for (op, a, b, ch) in edits {
                match op {
                    0 => {
                        let (x, y) = (a.index(bytes.len() + 1), b.index(bytes.len() + 1));
                        bytes.drain(x.min(y)..x.max(y).min(x.min(y) + 20));
                    }
                    1 => bytes.insert(a.index(bytes.len() + 1), ch),
                    2 if !bytes.is_empty() => {
                        let idx = a.index(bytes.len());
                        bytes[idx] = ch;
                    }
                    _ => bytes.truncate(a.index(bytes.len() + 1)),
                }
            }
            bytes
        });
    let vocab: Vec<&str> =
        "schema| = |1|2|\n|\r\n|[|]|[[|]]|oracle|exit|protected|.|\"|name|argv|\"x\"|,|{|}|#|1e400"
            .split('|')
            .collect();
    let tokens = vec(select(vocab), 0..32).prop_map(|ts| ts.concat().into_bytes());
    prop_oneof![2 => mutated, 1 => tokens, 1 => vec(any::<u8>(), 0..256)]
}

proptest! {
    #![proptest_config(common::proptest_cases(256))]

    #[test]
    fn parsing_arbitrary_or_mutated_bytes_is_total(bytes in fuzz_bytes()) {
        let newlines = |buf: &[u8]| buf.split(|&b| b == b'\n').count() - 1;
        let got = parse_bytes(&bytes);
        let Ok(text) = std::str::from_utf8(&bytes) else {
            let line = 1 + newlines(&bytes[..std::str::from_utf8(&bytes).unwrap_err().valid_up_to()]);
            prop_assert_eq!(got, Err(ParseError { kind: ParseErrorKind::InvalidUtf8, key: KeyPath::default(), line }));
            return Ok(());
        };
        prop_assert_eq!(&got, &parse_str(text));
        match got {
            Ok(cartridge) => prop_assert_eq!(parse_str(&render(&cartridge)), Ok(cartridge)),
            Err(error) => {
                prop_assert!((1..=newlines(&bytes) + 1).contains(&error.line), "{:?}", error);
                prop_assert!(!matches!(error.kind, ParseErrorKind::InvalidUtf8), "{:?}", error);
                prop_assert_eq!(error.key.0.is_empty(), matches!(error.kind, ParseErrorKind::Syntax { .. }));
            }
        }
    }
}

fn expect_parse_err(doc: &str, kind: ParseErrorKind, path: &str, line: usize) {
    assert_eq!(
        parse_str(doc),
        Err(ParseError {
            kind,
            key: KeyPath(parse_path(path)),
            line
        })
    );
}

#[test]
fn oracle_protected_without_exit_is_valid_while_present_exit_validates_fields() {
    let doc = "schema = 1\n\n[oracle]\nprotected = [\"tests/**\", \"fixtures/*.snap\"]\n";
    let parsed = parse_str(doc).expect("protected-only oracle is valid");
    assert_eq!(parsed.protected_paths, ["tests/**", "fixtures/*.snap"]);
    assert_eq!(parsed.exit_oracle, Vec::<ExitOracle>::new());
    assert_eq!(parse_str(&render(&parsed)), Ok(parsed));

    let exit_doc = |body: &str| format!("schema = 1\n\n[[oracle.exit]]\n{body}\n");
    let empty = ParseErrorKind::InvalidValue {
        reason: ValueRejection::Empty,
    };
    let bad = ParseErrorKind::InvalidValue {
        reason: ValueRejection::MalformedName,
    };
    expect_parse_err(
        &exit_doc("argv = [\"true\"]"),
        ParseErrorKind::MissingKey,
        "oracle.exit.0.name",
        3,
    );
    expect_parse_err(
        &exit_doc("name = \"t\""),
        ParseErrorKind::MissingKey,
        "oracle.exit.0.argv",
        3,
    );
    expect_parse_err(
        &exit_doc("name = \"t\"\nargv = []"),
        empty,
        "oracle.exit.0.argv",
        5,
    );
    expect_parse_err(
        &exit_doc("name = \"Bad\"\nargv = [\"true\"]"),
        bad,
        "oracle.exit.0.name",
        4,
    );
}

#[test]
fn slug_length_boundary_spellings_and_error_diagnostics() {
    let (ok, long) = ("a".repeat(32), "a".repeat(33));
    let doc = |i: &str, e: &str, r: &str| {
        format!(
            "schema = 1\n[[inspectors]]\nname = \"{i}\"\nargv = [\"a\"]\n\
             [[oracle.exit]]\nname = \"{e}\"\nargv = [\"a\"]\n\
             [artifacts]\ndir = \"d\"\n[[artifacts.renderers]]\nname = \"{r}\"\nkinds = [\"flow\"]\n"
        )
    };
    assert!(parse_str(&doc(&ok, &ok, &ok)).is_ok());
    let bad = ParseErrorKind::InvalidValue {
        reason: ValueRejection::MalformedName,
    };
    expect_parse_err(&doc(&long, "b", "c"), bad.clone(), "inspectors.0.name", 3);
    expect_parse_err(&doc("a", &long, "c"), bad.clone(), "oracle.exit.0.name", 6);
    expect_parse_err(&doc("a", "b", &long), bad, "artifacts.renderers.0.name", 11);

    let (_, rest) = include_str!("../../../README.md")
        .split_once("```toml\n")
        .unwrap();
    let cartridge = parse_str(rest.split_once("```").unwrap().0).expect("README sketch parses");
    assert!(!cartridge.protected_paths.is_empty() && !cartridge.exit_oracle.is_empty());

    expect_parse_err("bogus = 1\n", ParseErrorKind::MissingKey, "schema", 1);
    expect_parse_err(
        "bogus = 1\nschema = 2\n",
        ParseErrorKind::UnsupportedSchema { found: 2 },
        "schema",
        2,
    );
    let bad_utf8 = parse_bytes(b"schema = 1\n\n[oracle]\nprotected = [\"\xff\"]\n").unwrap_err();
    assert_eq!(
        (bad_utf8.kind, bad_utf8.key, bad_utf8.line),
        (ParseErrorKind::InvalidUtf8, KeyPath::default(), 4)
    );
    assert_eq!(KeyPath::default().to_string(), "<root>");
    assert_eq!(
        KeyPath(parse_path("oracle.exit.1.bogus")).to_string(),
        "oracle.exit[1].bogus"
    );
    assert_eq!(
        KeyPath(vec![key("tubes"), key("my \"tube\"")]).to_string(),
        "tubes.\"my \\\"tube\\\"\""
    );
}
