//! Properties of the strict `cartridge.toml` parser.
//!
//! Expected results never come from `gp_core`. The tests hold their own statement of the
//! schema (`blocks`, `known_keys`, `model_table`), their own TOML writer that knows the
//! line every key lands on (`lay_out`), and a reference TOML parser (the `toml` crate)
//! to keep that writer honest.
//!
//! 1. Round trip: `parse(render(c)) == c`, with and without `[artifacts]`, and `render`
//!    writes the canonical document.
//! 2. Strictness: one unknown key, at the root or at any table or array-of-tables depth,
//!    is refused with its exact dotted path and line.
//! 3. One wrong-typed value, one missing required key or one rule-breaking value is
//!    refused with its exact path and line.
//! 4. Totality: no bytes make the parser panic.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use gp_core::cartridge::{
    ArtifactKind, Artifacts, Cartridge, DevSurface, ExitOracle, Inspector, KeyPath, KeySegment,
    ParseError, ParseErrorKind, Renderer, Tube, TubeId, ValueRejection, ValueType, parse_bytes,
    parse_str, render,
};
use proptest::collection::{btree_map, btree_set, vec};
use proptest::prelude::*;
use proptest::sample::{Index, select};

// ---------------------------------------------------------------------------------------
// The schema, restated
// ---------------------------------------------------------------------------------------

const TUBES: [TubeId; 6] = [
    TubeId::Design,
    TubeId::Discovery,
    TubeId::Surgical,
    TubeId::Ui,
    TubeId::Swarm,
    TubeId::Migration,
];

const KINDS: [ArtifactKind; 4] = [
    ArtifactKind::Sequence,
    ArtifactKind::Architecture,
    ArtifactKind::Flow,
    ArtifactKind::UiMock,
];

fn tube_key(tube: TubeId) -> &'static str {
    match tube {
        TubeId::Design => "design",
        TubeId::Discovery => "discovery",
        TubeId::Surgical => "surgical",
        TubeId::Ui => "ui",
        TubeId::Swarm => "swarm",
        TubeId::Migration => "migration",
    }
}

fn kind_word(kind: ArtifactKind) -> &'static str {
    match kind {
        ArtifactKind::Sequence => "sequence",
        ArtifactKind::Architecture => "architecture",
        ArtifactKind::Flow => "flow",
        ArtifactKind::UiMock => "ui-mock",
    }
}

/// The keys the schema knows in the table at `path` (indexes do not matter).
fn known_keys(path: &[KeySegment]) -> &'static [&'static str] {
    match keys_of(path).as_slice() {
        [] => &[
            "schema",
            "worktree",
            "dev_surface",
            "tubes",
            "inspectors",
            "oracle",
            "artifacts",
        ],
        ["worktree"] => &["links"],
        ["dev_surface"] => &["attach", "teardown"],
        ["tubes"] => &[
            "design",
            "discovery",
            "surgical",
            "ui",
            "swarm",
            "migration",
        ],
        ["tubes", _] => &["context"],
        ["inspectors"] => &["name", "argv"],
        ["oracle"] => &["protected", "exit"],
        ["oracle", "exit"] => &["name", "argv", "artifacts"],
        ["artifacts"] => &["dir", "renderers"],
        ["artifacts", "renderers"] => &["name", "kinds", "render", "check", "self_contained"],
        other => panic!("harness bug: the schema has no table {other:?}"),
    }
}

/// Whether the key at this key-only path holds an array of tables (otherwise: a table).
fn is_array_of_tables(keys: &[&str]) -> bool {
    matches!(
        keys,
        ["inspectors"] | ["oracle", "exit"] | ["artifacts", "renderers"]
    )
}

// ---------------------------------------------------------------------------------------
// Generators of valid cartridges
// ---------------------------------------------------------------------------------------

/// Any string a cartridge may hold: path-like ones, hostile ones, and whatever `char` offers.
fn text() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => "[a-z0-9_.*/-]{0,16}",
        2 => vec(any::<char>(), 0..8).prop_map(|chars| chars.into_iter().collect::<String>()),
        1 => select(vec![
            "", " ", "a b", "# not a comment", "back\\slash", "say \"hi\"", "tab\there",
            "line\nbreak", "cr\r\nlf", "\u{e9}\u{2713} \u{fc}n\u{ef}code", "'single'", "\u{7f}",
            "[table]", "k = v", "\"\"\"", "\u{0}",
        ])
        .prop_map(str::to_owned),
    ]
}

/// An argv: at least one element, and the first one not empty.
fn argv() -> impl Strategy<Value = Vec<String>> {
    (text(), vec(text(), 0..3)).prop_map(|(head, tail)| {
        let head = if head.is_empty() {
            "run".to_owned()
        } else {
            head
        };
        std::iter::once(head).chain(tail).collect()
    })
}

/// A slug, with both length limits (1 and 32) well represented.
fn name() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => "[a-z][a-z0-9_-]{0,7}",
        1 => "[a-z]",
        1 => "[a-z][a-z0-9_-]{31}",
    ]
}

/// Distinct names, in no particular order.
fn names(min: usize, max: usize) -> impl Strategy<Value = Vec<String>> {
    btree_set(name(), min..=max)
        .prop_map(|set| set.into_iter().collect::<Vec<_>>())
        .prop_shuffle()
}

fn inspectors() -> impl Strategy<Value = Vec<Inspector>> {
    names(0, 3).prop_flat_map(|names| {
        names
            .into_iter()
            .map(|name| {
                argv().prop_map(move |argv| Inspector {
                    name: name.clone(),
                    argv,
                })
            })
            .collect::<Vec<_>>()
    })
}

fn exit_oracles() -> impl Strategy<Value = Vec<ExitOracle>> {
    names(1, 3).prop_flat_map(|names| {
        names
            .into_iter()
            .map(|name| {
                (argv(), vec(text(), 0..3)).prop_map(move |(argv, artifacts)| ExitOracle {
                    name: name.clone(),
                    argv,
                    artifacts,
                })
            })
            .collect::<Vec<_>>()
    })
}

fn renderer(name: String) -> impl Strategy<Value = Renderer> {
    (
        btree_set(select(KINDS.to_vec()), 1..=4),
        proptest::option::of(argv()),
        proptest::option::of(argv()),
        any::<bool>(),
    )
        .prop_map(move |(kinds, render, check, self_contained)| Renderer {
            name: name.clone(),
            kinds,
            render,
            check,
            self_contained,
        })
}

fn artifacts() -> impl Strategy<Value = Artifacts> {
    (
        text(),
        names(0, 3).prop_flat_map(|names| names.into_iter().map(renderer).collect::<Vec<_>>()),
    )
        .prop_map(|(dir, renderers)| Artifacts { dir, renderers })
}

fn cartridge_with(
    artifacts: impl Strategy<Value = Option<Artifacts>>,
) -> impl Strategy<Value = Cartridge> {
    (
        vec(text(), 0..4),
        proptest::option::of((argv(), argv())),
        btree_map(select(TUBES.to_vec()), vec(text(), 0..3), 0..=6),
        inspectors(),
        vec(text(), 0..4),
        exit_oracles(),
        artifacts,
    )
        .prop_map(
            |(
                worktree_links,
                dev_surface,
                tubes,
                inspectors,
                protected_paths,
                exit_oracle,
                artifacts,
            )| {
                Cartridge {
                    worktree_links,
                    dev_surface: dev_surface
                        .map(|(attach, teardown)| DevSurface { attach, teardown }),
                    tubes: tubes
                        .into_iter()
                        .map(|(tube, context_packs)| (tube, Tube { context_packs }))
                        .collect(),
                    inspectors,
                    protected_paths,
                    exit_oracle,
                    artifacts,
                }
            },
        )
}

fn any_cartridge() -> impl Strategy<Value = Cartridge> {
    cartridge_with(proptest::option::of(artifacts()))
}

/// A cartridge that uses every declaration, with two of everything that can repeat.
fn full_cartridge() -> Cartridge {
    let words = |items: &[&str]| {
        items
            .iter()
            .map(|&item| item.to_owned())
            .collect::<Vec<_>>()
    };
    Cartridge {
        worktree_links: words(&[".env.local", "node_modules"]),
        dev_surface: Some(DevSurface {
            attach: words(&["scripts/dev-surface", "attach"]),
            teardown: words(&["scripts/dev-surface", "teardown"]),
        }),
        tubes: BTreeMap::from([
            (
                TubeId::Design,
                Tube {
                    context_packs: words(&["docs/sheets/SPEC.md"]),
                },
            ),
            (
                TubeId::Surgical,
                Tube {
                    context_packs: words(&["docs/architecture.md", "docs/ROADMAP.md"]),
                },
            ),
        ]),
        inspectors: vec![
            Inspector {
                name: "logs".to_owned(),
                argv: words(&["scripts/logs-ro"]),
            },
            Inspector {
                name: "db".to_owned(),
                argv: words(&["scripts/db-ro", "--json"]),
            },
        ],
        protected_paths: words(&["tests/**", "proptest-regressions/**"]),
        exit_oracle: vec![
            ExitOracle {
                name: "hygiene".to_owned(),
                argv: words(&["cargo", "test", "--locked"]),
                artifacts: words(&["proptest-regressions/**"]),
            },
            ExitOracle {
                name: "lint".to_owned(),
                argv: words(&["cargo", "clippy"]),
                artifacts: Vec::new(),
            },
        ],
        artifacts: Some(Artifacts {
            dir: "docs/design".to_owned(),
            renderers: vec![
                Renderer {
                    name: "sheet".to_owned(),
                    kinds: BTreeSet::from([ArtifactKind::Architecture, ArtifactKind::UiMock]),
                    render: Some(words(&["node", "docs/sheets/bundle.mjs"])),
                    check: Some(words(&["node", "docs/sheets/shot.mjs"])),
                    self_contained: true,
                },
                Renderer {
                    name: "mermaid".to_owned(),
                    kinds: BTreeSet::from([ArtifactKind::Sequence, ArtifactKind::Flow]),
                    render: Some(words(&["mmdc", "--input"])),
                    check: None,
                    self_contained: false,
                },
            ],
        }),
    }
}

// ---------------------------------------------------------------------------------------
// The reference TOML writer: one key per line, and it knows which line
// ---------------------------------------------------------------------------------------

/// A TOML value the writer can spell on one line.
#[derive(Debug, Clone)]
enum Val {
    Str(String),
    Int(i64),
    Bool(bool),
    Arr(Vec<Val>),
    /// Verbatim TOML of the given type: floats, date-times, inline tables.
    Raw(&'static str, ValueType),
}

impl Val {
    fn strings(items: &[String]) -> Self {
        Self::Arr(items.iter().cloned().map(Self::Str).collect())
    }

    fn ty(&self) -> ValueType {
        match self {
            Self::Str(_) => ValueType::String,
            Self::Int(_) => ValueType::Integer,
            Self::Bool(_) => ValueType::Boolean,
            Self::Arr(_) => ValueType::Array,
            Self::Raw(_, ty) => *ty,
        }
    }

    fn toml(&self) -> String {
        match self {
            Self::Str(text) => basic_string(text),
            Self::Int(int) => int.to_string(),
            Self::Bool(flag) => flag.to_string(),
            Self::Arr(items) => {
                let items: Vec<String> = items.iter().map(Self::toml).collect();
                format!("[{}]", items.join(", "))
            }
            Self::Raw(text, _) => (*text).to_owned(),
        }
    }
}

/// A TOML basic string: `"` and `\` escaped, control characters as `\uXXXX`.
fn basic_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if u32::from(c) < 0x20 || c == '\u{7f}' => {
                write!(out, "\\u{:04X}", u32::from(c)).expect("write to a String");
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A TOML key: bare when it can be, a basic string otherwise.
fn key_toml(key: &str) -> String {
    let bare = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare {
        key.to_owned()
    } else {
        basic_string(key)
    }
}

/// What the schema asks of a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    Schema,
    Text,
    Texts,
    Argv,
    Name,
    Kinds,
    Flag,
    /// An array of tables, spelled inline (only ever written empty).
    Tables,
}

impl Rule {
    fn ty(self) -> ValueType {
        match self {
            Self::Schema => ValueType::Integer,
            Self::Text | Self::Name => ValueType::String,
            Self::Texts | Self::Argv | Self::Kinds | Self::Tables => ValueType::Array,
            Self::Flag => ValueType::Boolean,
        }
    }
}

/// One `key = value` line.
#[derive(Debug, Clone)]
struct Entry {
    key: String,
    val: Val,
    rule: Rule,
    required: bool,
}

impl Entry {
    fn new(key: &str, val: Val, rule: Rule, required: bool) -> Self {
        Self {
            key: key.to_owned(),
            val,
            rule,
            required,
        }
    }
}

/// One table: the root (empty path), a `[header]`, or one `[[header]]` element.
#[derive(Debug, Clone)]
struct Block {
    path: Vec<KeySegment>,
    entries: Vec<Entry>,
}

fn key(name: &str) -> KeySegment {
    KeySegment::Key(name.to_owned())
}

fn keys_of(path: &[KeySegment]) -> Vec<&str> {
    path.iter()
        .filter_map(|segment| match segment {
            KeySegment::Key(name) => Some(name.as_str()),
            KeySegment::Index(_) => None,
        })
        .collect()
}

/// The cartridge as tables of lines. With `spell_defaults`, values equal to their
/// default are written out instead of left out; the cartridge is the same.
fn blocks(cartridge: &Cartridge, spell_defaults: bool) -> Vec<Block> {
    let mut root = vec![Entry::new("schema", Val::Int(1), Rule::Schema, true)];
    let mut out = Vec::new();

    if !cartridge.worktree_links.is_empty() || spell_defaults {
        out.push(Block {
            path: vec![key("worktree")],
            entries: vec![Entry::new(
                "links",
                Val::strings(&cartridge.worktree_links),
                Rule::Texts,
                true,
            )],
        });
    }
    if let Some(dev_surface) = &cartridge.dev_surface {
        out.push(Block {
            path: vec![key("dev_surface")],
            entries: vec![
                Entry::new(
                    "attach",
                    Val::strings(&dev_surface.attach),
                    Rule::Argv,
                    true,
                ),
                Entry::new(
                    "teardown",
                    Val::strings(&dev_surface.teardown),
                    Rule::Argv,
                    true,
                ),
            ],
        });
    }
    if cartridge.tubes.is_empty() && spell_defaults {
        out.push(Block {
            path: vec![key("tubes")],
            entries: Vec::new(),
        });
    }
    for (tube, settings) in &cartridge.tubes {
        out.push(Block {
            path: vec![key("tubes"), key(tube_key(*tube))],
            entries: vec![Entry::new(
                "context",
                Val::strings(&settings.context_packs),
                Rule::Texts,
                true,
            )],
        });
    }
    if cartridge.inspectors.is_empty() && spell_defaults {
        root.push(Entry::new(
            "inspectors",
            Val::Arr(Vec::new()),
            Rule::Tables,
            false,
        ));
    }
    for (n, inspector) in cartridge.inspectors.iter().enumerate() {
        out.push(Block {
            path: vec![key("inspectors"), KeySegment::Index(n)],
            entries: vec![
                Entry::new("name", Val::Str(inspector.name.clone()), Rule::Name, true),
                Entry::new("argv", Val::strings(&inspector.argv), Rule::Argv, true),
            ],
        });
    }

    oracle_blocks(cartridge, spell_defaults, &mut out);
    if let Some(artifacts) = &cartridge.artifacts {
        artifact_blocks(artifacts, spell_defaults, &mut out);
    }
    out.insert(
        0,
        Block {
            path: Vec::new(),
            entries: root,
        },
    );
    out
}

/// `[oracle]` (always written) and one `[[oracle.exit]]` per exit oracle.
fn oracle_blocks(cartridge: &Cartridge, spell_defaults: bool, out: &mut Vec<Block>) {
    let mut oracle = Vec::new();
    if !cartridge.protected_paths.is_empty() || spell_defaults {
        oracle.push(Entry::new(
            "protected",
            Val::strings(&cartridge.protected_paths),
            Rule::Texts,
            false,
        ));
    }
    out.push(Block {
        path: vec![key("oracle")],
        entries: oracle,
    });
    for (n, exit) in cartridge.exit_oracle.iter().enumerate() {
        let mut entries = vec![
            Entry::new("name", Val::Str(exit.name.clone()), Rule::Name, true),
            Entry::new("argv", Val::strings(&exit.argv), Rule::Argv, true),
        ];
        if !exit.artifacts.is_empty() || spell_defaults {
            entries.push(Entry::new(
                "artifacts",
                Val::strings(&exit.artifacts),
                Rule::Texts,
                false,
            ));
        }
        out.push(Block {
            path: vec![key("oracle"), key("exit"), KeySegment::Index(n)],
            entries,
        });
    }
}

/// `[artifacts]` and one `[[artifacts.renderers]]` per renderer.
fn artifact_blocks(artifacts: &Artifacts, spell_defaults: bool, out: &mut Vec<Block>) {
    let mut entries = vec![Entry::new(
        "dir",
        Val::Str(artifacts.dir.clone()),
        Rule::Text,
        true,
    )];
    if artifacts.renderers.is_empty() && spell_defaults {
        entries.push(Entry::new(
            "renderers",
            Val::Arr(Vec::new()),
            Rule::Tables,
            false,
        ));
    }
    out.push(Block {
        path: vec![key("artifacts")],
        entries,
    });
    for (n, renderer) in artifacts.renderers.iter().enumerate() {
        let kinds: Vec<String> = renderer
            .kinds
            .iter()
            .map(|kind| kind_word(*kind).to_owned())
            .collect();
        let mut entries = vec![
            Entry::new("name", Val::Str(renderer.name.clone()), Rule::Name, true),
            Entry::new("kinds", Val::strings(&kinds), Rule::Kinds, true),
        ];
        if let Some(argv) = &renderer.render {
            entries.push(Entry::new("render", Val::strings(argv), Rule::Argv, false));
        }
        if let Some(argv) = &renderer.check {
            entries.push(Entry::new("check", Val::strings(argv), Rule::Argv, false));
        }
        if renderer.self_contained || spell_defaults {
            entries.push(Entry::new(
                "self_contained",
                Val::Bool(renderer.self_contained),
                Rule::Flag,
                false,
            ));
        }
        out.push(Block {
            path: vec![key("artifacts"), key("renderers"), KeySegment::Index(n)],
            entries,
        });
    }
}

/// `[a.b]` for a table, `[[a.b]]` for an element of an array of tables, nothing for the root.
fn header(path: &[KeySegment]) -> Option<String> {
    let last = path.last()?;
    let dotted = keys_of(path)
        .into_iter()
        .map(key_toml)
        .collect::<Vec<_>>()
        .join(".");
    Some(match last {
        KeySegment::Index(_) => format!("[[{dotted}]]"),
        KeySegment::Key(_) => format!("[{dotted}]"),
    })
}

/// A written document, and the 1-based line of every table and every key in it.
struct Laid {
    text: String,
    /// The header line of each block; 1 for the root.
    block_line: Vec<usize>,
    entry_line: Vec<Vec<usize>>,
}

fn lay_out(blocks: &[Block]) -> Laid {
    let mut lines: Vec<String> = Vec::new();
    let mut block_line = Vec::new();
    let mut entry_line = Vec::new();
    for block in blocks {
        if let Some(header) = header(&block.path) {
            lines.push(String::new());
            lines.push(header);
            block_line.push(lines.len());
        } else {
            block_line.push(1);
        }
        let mut at = Vec::new();
        for entry in &block.entries {
            lines.push(format!("{} = {}", key_toml(&entry.key), entry.val.toml()));
            at.push(lines.len());
        }
        entry_line.push(at);
    }
    let mut text = lines.join("\n");
    text.push('\n');
    Laid {
        text,
        block_line,
        entry_line,
    }
}

/// The canonical document as the reference parser's value: defaults left out.
fn model_table(cartridge: &Cartridge) -> toml::Table {
    use toml::Value;
    let texts = |items: &[String]| Value::Array(items.iter().cloned().map(Value::String).collect());
    let mut root = toml::Table::new();
    root.insert("schema".to_owned(), Value::Integer(1));
    if !cartridge.worktree_links.is_empty() {
        let mut worktree = toml::Table::new();
        worktree.insert("links".to_owned(), texts(&cartridge.worktree_links));
        root.insert("worktree".to_owned(), Value::Table(worktree));
    }
    if let Some(dev_surface) = &cartridge.dev_surface {
        let mut table = toml::Table::new();
        table.insert("attach".to_owned(), texts(&dev_surface.attach));
        table.insert("teardown".to_owned(), texts(&dev_surface.teardown));
        root.insert("dev_surface".to_owned(), Value::Table(table));
    }
    if !cartridge.tubes.is_empty() {
        let mut tubes = toml::Table::new();
        for (tube, settings) in &cartridge.tubes {
            let mut table = toml::Table::new();
            table.insert("context".to_owned(), texts(&settings.context_packs));
            tubes.insert(tube_key(*tube).to_owned(), Value::Table(table));
        }
        root.insert("tubes".to_owned(), Value::Table(tubes));
    }
    if !cartridge.inspectors.is_empty() {
        let inspectors = cartridge.inspectors.iter().map(|inspector| {
            let mut table = toml::Table::new();
            table.insert("name".to_owned(), Value::String(inspector.name.clone()));
            table.insert("argv".to_owned(), texts(&inspector.argv));
            Value::Table(table)
        });
        root.insert("inspectors".to_owned(), Value::Array(inspectors.collect()));
    }
    let mut oracle = toml::Table::new();
    if !cartridge.protected_paths.is_empty() {
        oracle.insert("protected".to_owned(), texts(&cartridge.protected_paths));
    }
    let exits = cartridge.exit_oracle.iter().map(|exit| {
        let mut table = toml::Table::new();
        table.insert("name".to_owned(), Value::String(exit.name.clone()));
        table.insert("argv".to_owned(), texts(&exit.argv));
        if !exit.artifacts.is_empty() {
            table.insert("artifacts".to_owned(), texts(&exit.artifacts));
        }
        Value::Table(table)
    });
    oracle.insert("exit".to_owned(), Value::Array(exits.collect()));
    root.insert("oracle".to_owned(), Value::Table(oracle));
    if let Some(artifacts) = &cartridge.artifacts {
        let mut table = toml::Table::new();
        table.insert("dir".to_owned(), Value::String(artifacts.dir.clone()));
        if !artifacts.renderers.is_empty() {
            let renderers = artifacts.renderers.iter().map(|renderer| {
                let mut table = toml::Table::new();
                table.insert("name".to_owned(), Value::String(renderer.name.clone()));
                let kinds = renderer
                    .kinds
                    .iter()
                    .map(|kind| Value::String(kind_word(*kind).to_owned()));
                table.insert("kinds".to_owned(), Value::Array(kinds.collect()));
                if let Some(argv) = &renderer.render {
                    table.insert("render".to_owned(), texts(argv));
                }
                if let Some(argv) = &renderer.check {
                    table.insert("check".to_owned(), texts(argv));
                }
                if renderer.self_contained {
                    table.insert("self_contained".to_owned(), Value::Boolean(true));
                }
                Value::Table(table)
            });
            table.insert("renderers".to_owned(), Value::Array(renderers.collect()));
        }
        root.insert("artifacts".to_owned(), Value::Table(table));
    }
    root
}

// ---------------------------------------------------------------------------------------
// Single defects, and the exact error each one must get
// ---------------------------------------------------------------------------------------

/// Where the error's line is, in terms of the document as laid out.
#[derive(Debug, Clone, Copy)]
enum At {
    /// The header line of a block (line 1 for the root block).
    Table(usize),
    /// The line of a block's entry.
    Entry(usize, usize),
}

/// The one thing wrong with a document.
#[derive(Debug, Clone)]
struct Defect {
    kind: ParseErrorKind,
    key: Vec<KeySegment>,
    at: At,
}

type Check = Result<(), TestCaseError>;

/// The document must still be TOML (or the harness is wrong), and the parser must
/// return exactly the defect's error, from text and from bytes alike.
fn check_defect(blocks: &[Block], defect: &Defect) -> Check {
    let laid = lay_out(blocks);
    prop_assert!(
        laid.text.parse::<toml::Table>().is_ok(),
        "harness bug: the defective document is not TOML:\n{}",
        laid.text
    );
    let want = ParseError {
        kind: defect.kind.clone(),
        key: KeyPath(defect.key.clone()),
        line: match defect.at {
            At::Table(block) => laid.block_line[block],
            At::Entry(block, entry) => laid.entry_line[block][entry],
        },
    };
    prop_assert_eq!(parse_str(&laid.text), Err(want.clone()), "\n{}", laid.text);
    prop_assert_eq!(
        parse_bytes(laid.text.as_bytes()),
        Err(want),
        "\n{}",
        laid.text
    );
    Ok(())
}

fn child(path: &[KeySegment], name: &str) -> Vec<KeySegment> {
    let mut path = path.to_vec();
    path.push(key(name));
    path
}

/// `name`, unless the schema knows it in this table: then something it does not know.
fn fresh(name: String, table: &[KeySegment]) -> String {
    if known_keys(table).contains(&name.as_str()) {
        format!("{name}_x")
    } else {
        name
    }
}

/// Keys the schema does not know: slugs, near misses of real keys, and keys that need quotes.
fn bogus_key() -> impl Strategy<Value = String> {
    prop_oneof![
        3 => "[a-z_][a-z0-9_-]{0,11}",
        3 => select(vec![
            "link", "argvs", "Name", "NAME", "self-contained", "self_contain", "artifact",
            "renderer", "kind", "exits", "protect", "tube", "Schema", "schemas", "dev-surface",
            "contexts", "ui_mock", "tier", "oracles", "inspector", "version", "exit_oracle",
            "worktree_links", "protected_paths", "context_packs", "command", "cmd", "path",
        ])
        .prop_map(str::to_owned),
        1 => vec(any::<char>(), 1..6).prop_map(|chars| chars.into_iter().collect::<String>()),
        1 => select(vec!["a.b", "a b", "\"", "1", "-", "oracle.exit", "[x]"]).prop_map(str::to_owned),
    ]
}

/// One value of every TOML type.
fn sample_values() -> Vec<Val> {
    vec![
        Val::Int(7),
        Val::Str("seven".to_owned()),
        Val::Bool(true),
        Val::Raw("7.5", ValueType::Float),
        Val::Raw("1979-05-27T07:32:00Z", ValueType::Datetime),
        Val::Raw("1979-05-27", ValueType::Datetime),
        Val::Arr(Vec::new()),
        Val::Arr(vec![Val::Int(1), Val::Str("two".to_owned())]),
        Val::Raw("{}", ValueType::Table),
        Val::Raw("{ a = 1, b = { c = [] } }", ValueType::Table),
    ]
}

fn any_value() -> impl Strategy<Value = Val> {
    select(sample_values())
}

/// A sample value of any type but `not`.
fn value_not_of(not: ValueType, pick: Index) -> Val {
    let wrong: Vec<Val> = sample_values()
        .into_iter()
        .filter(|val| val.ty() != not)
        .collect();
    wrong[pick.index(wrong.len())].clone()
}

/// Puts `name = val` into block `block` at entry position `slot`.
fn inject_key(blocks: &mut [Block], block: usize, slot: usize, name: &str, val: Val) -> Defect {
    blocks[block]
        .entries
        .insert(slot, Entry::new(name, val, Rule::Text, false));
    Defect {
        kind: ParseErrorKind::UnknownKey,
        key: child(&blocks[block].path, name),
        at: At::Entry(block, slot),
    }
}

/// Adds `[parent.name]` (or `[[parent.name]]`) right after block `parent`. `parent ==
/// blocks.len()` stands for `tubes`, the one table that has no header of its own.
fn inject_table(blocks: &mut Vec<Block>, parent: usize, name: &str, array: bool) -> Defect {
    let (parent_path, at) = if parent == blocks.len() {
        (vec![key("tubes")], 1)
    } else {
        (blocks[parent].path.clone(), parent + 1)
    };
    let name = fresh(name.to_owned(), &parent_path);
    let unknown = child(&parent_path, &name);
    let mut path = unknown.clone();
    if array {
        path.push(KeySegment::Index(0));
    }
    blocks.insert(
        at,
        Block {
            path,
            entries: vec![Entry::new("x", Val::Int(1), Rule::Text, false)],
        },
    );
    Defect {
        kind: ParseErrorKind::UnknownKey,
        key: unknown,
        at: At::Table(at),
    }
}

/// Replaces the value of an entry, or with `element` one element of its array, by `wrong`.
fn mistype(
    blocks: &mut [Block],
    block: usize,
    entry: usize,
    element: Option<usize>,
    wrong: Val,
) -> Defect {
    let target = &mut blocks[block].entries[entry];
    let mut path = child(&blocks[block].path.clone(), &target.key.clone());
    let found = wrong.ty();
    let expected = match (&mut target.val, element) {
        (Val::Arr(items), Some(n)) => {
            path.push(KeySegment::Index(n));
            items[n] = wrong;
            ValueType::String
        }
        (val, _) => {
            *val = wrong;
            target.rule.ty()
        }
    };
    Defect {
        kind: ParseErrorKind::WrongType { expected, found },
        key: path,
        at: At::Entry(block, entry),
    }
}

/// Every table and array of tables the document has, as key-only paths: `oracle`,
/// `oracle.exit`, `tubes`, `tubes.surgical`, ...
fn sections(blocks: &[Block]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    for block in blocks {
        let keys = keys_of(&block.path);
        for len in 1..=keys.len() {
            let prefix: Vec<String> = keys[..len].iter().map(|&k| k.to_owned()).collect();
            if !out.contains(&prefix) {
                out.push(prefix);
            }
        }
    }
    out
}

fn is_under(block: &Block, section: &[String]) -> bool {
    let keys = keys_of(&block.path);
    keys.len() >= section.len() && keys.iter().zip(section).all(|(a, b)| a == b)
}

/// What a section must be: an array (of tables) or a table.
fn section_type(section: &[String]) -> ValueType {
    let keys: Vec<&str> = section.iter().map(String::as_str).collect();
    if is_array_of_tables(&keys) {
        ValueType::Array
    } else {
        ValueType::Table
    }
}

/// Replaces a whole table or array of tables by `name = wrong` in its parent table.
fn mistype_section(blocks: &mut Vec<Block>, section: &[String], wrong: Val) -> Defect {
    blocks.retain(|block| !is_under(block, section));
    let (name, parent_keys) = section.split_last().expect("a section has a name");
    let expected = section_type(section);
    let found = wrong.ty();
    let parent_path: Vec<KeySegment> = parent_keys.iter().map(|k| key(k)).collect();
    let parent = if let Some(parent) = blocks.iter().position(|block| block.path == parent_path) {
        parent
    } else {
        // Only `tubes` has no block of its own; give it one, ahead of any `[tubes.x]`.
        blocks.insert(
            1,
            Block {
                path: parent_path.clone(),
                entries: Vec::new(),
            },
        );
        1
    };
    blocks[parent]
        .entries
        .push(Entry::new(name, wrong, Rule::Text, false));
    Defect {
        kind: ParseErrorKind::WrongType { expected, found },
        key: child(&parent_path, name),
        at: At::Entry(parent, blocks[parent].entries.len() - 1),
    }
}

/// Removes a required entry.
fn drop_key(blocks: &mut [Block], block: usize, entry: usize) -> Defect {
    let removed = blocks[block].entries.remove(entry);
    Defect {
        kind: ParseErrorKind::MissingKey,
        key: child(&blocks[block].path, &removed.key),
        at: At::Table(block),
    }
}

/// Every `(block, entry)` whose entry satisfies `keep`.
fn sites(blocks: &[Block], keep: impl Fn(&Entry) -> bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (b, block) in blocks.iter().enumerate() {
        for (e, entry) in block.entries.iter().enumerate() {
            if keep(entry) {
                out.push((b, e));
            }
        }
    }
    out
}

/// A value of the right type that breaks one rule.
#[derive(Debug, Clone)]
enum Break {
    MalformedName(String),
    DuplicateName,
    EmptyArgv,
    EmptyArgvHead,
    NoKinds,
    UnknownKind(String),
    DuplicateKind,
    Schema(i64),
}

fn any_break() -> impl Strategy<Value = Break> {
    let malformed_name = prop_oneof![
        Just(String::new()),
        "[A-Z][a-z0-9]{0,6}",
        "[0-9_-][a-z0-9]{0,6}",
        "[a-z]{1,6}[ .:/@A-Z][a-z]{0,6}",
        "[a-z][a-z0-9_-]{32,40}",
        "[a-z]{1,6}[\u{e9}\u{df}\u{2713}]",
        " [a-z]{1,6}",
        "[a-z]{1,6} ",
    ];
    let unknown_kind = select(vec![
        "",
        "Sequence",
        "ui_mock",
        "uimock",
        "ui mock",
        "diagram",
        "flows",
        "arch",
        "sequence ",
        "sheet",
    ])
    .prop_map(str::to_owned);
    let other_schema = prop_oneof![
        Just(0_i64),
        Just(2),
        Just(-1),
        Just(i64::MAX),
        Just(i64::MIN),
        any::<i64>().prop_map(|n| if n == 1 { 11 } else { n }),
    ];
    prop_oneof![
        3 => malformed_name.prop_map(Break::MalformedName),
        2 => Just(Break::DuplicateName),
        1 => Just(Break::EmptyArgv),
        1 => Just(Break::EmptyArgvHead),
        1 => Just(Break::NoKinds),
        2 => unknown_kind.prop_map(Break::UnknownKind),
        1 => Just(Break::DuplicateKind),
        2 => other_schema.prop_map(Break::Schema),
    ]
}

fn invalid(reason: ValueRejection) -> ParseErrorKind {
    ParseErrorKind::InvalidValue { reason }
}

/// Applies `brk` somewhere it can apply; `None` when this document has no such place.
fn break_value(
    blocks: &mut [Block],
    brk: &Break,
    pick: Index,
    pick_element: Index,
) -> Option<Defect> {
    let rule = match brk {
        Break::MalformedName(_) | Break::DuplicateName => Rule::Name,
        Break::EmptyArgv | Break::EmptyArgvHead => Rule::Argv,
        Break::NoKinds | Break::UnknownKind(_) | Break::DuplicateKind => Rule::Kinds,
        Break::Schema(_) => Rule::Schema,
    };
    let candidates = sites(blocks, |entry| entry.rule == rule);
    if candidates.is_empty() {
        return None;
    }
    let (b, e) = candidates[pick.index(candidates.len())];
    let mut path = child(&blocks[b].path, &blocks[b].entries[e].key);
    let mut at = At::Entry(b, e);
    let reason = match brk {
        Break::Schema(found) => {
            blocks[b].entries[e].val = Val::Int(*found);
            return Some(Defect {
                kind: ParseErrorKind::UnsupportedSchema { found: *found },
                key: path,
                at,
            });
        }
        Break::MalformedName(name) => {
            blocks[b].entries[e].val = Val::Str(name.clone());
            ValueRejection::MalformedName
        }
        Break::DuplicateName => {
            // An earlier element of the same array of tables lends its name to a later one.
            let pairs: Vec<((usize, usize), (usize, usize))> = candidates
                .iter()
                .flat_map(|&first| candidates.iter().map(move |&second| (first, second)))
                .filter(|&((b1, _), (b2, _))| {
                    b1 < b2 && keys_of(&blocks[b1].path) == keys_of(&blocks[b2].path)
                })
                .collect();
            if pairs.is_empty() {
                return None;
            }
            let ((b1, e1), (b2, e2)) = pairs[pick.index(pairs.len())];
            blocks[b2].entries[e2].val = blocks[b1].entries[e1].val.clone();
            path = child(&blocks[b2].path, "name");
            at = At::Entry(b2, e2);
            ValueRejection::Duplicate
        }
        Break::EmptyArgv | Break::NoKinds => {
            blocks[b].entries[e].val = Val::Arr(Vec::new());
            ValueRejection::Empty
        }
        Break::EmptyArgvHead => {
            let Val::Arr(items) = &mut blocks[b].entries[e].val else {
                panic!("harness bug: an argv is an array");
            };
            items[0] = Val::Str(String::new());
            path.push(KeySegment::Index(0));
            ValueRejection::Empty
        }
        Break::UnknownKind(word) => {
            let Val::Arr(items) = &mut blocks[b].entries[e].val else {
                panic!("harness bug: kinds is an array");
            };
            let n = pick_element.index(items.len());
            items[n] = Val::Str(word.clone());
            path.push(KeySegment::Index(n));
            ValueRejection::UnknownVariant
        }
        Break::DuplicateKind => {
            let Val::Arr(items) = &mut blocks[b].entries[e].val else {
                panic!("harness bug: kinds is an array");
            };
            let repeated = items[pick_element.index(items.len())].clone();
            items.push(repeated);
            path.push(KeySegment::Index(items.len() - 1));
            ValueRejection::Duplicate
        }
    };
    Some(Defect {
        kind: invalid(reason),
        key: path,
        at,
    })
}

// ---------------------------------------------------------------------------------------
// 1. Round trip
// ---------------------------------------------------------------------------------------

proptest! {
    #[test]
    fn render_then_parse_round_trips_without_artifacts(cartridge in cartridge_with(Just(None))) {
        let text = render(&cartridge);
        prop_assert_eq!(parse_str(&text), Ok(cartridge.clone()), "\n{}", text);
        prop_assert_eq!(parse_bytes(text.as_bytes()), Ok(cartridge), "\n{}", text);
    }

    #[test]
    fn render_then_parse_round_trips_with_artifacts(
        cartridge in cartridge_with(artifacts().prop_map(Some)),
    ) {
        let text = render(&cartridge);
        prop_assert_eq!(parse_str(&text), Ok(cartridge.clone()), "\n{}", text);
        prop_assert_eq!(parse_bytes(text.as_bytes()), Ok(cartridge), "\n{}", text);
    }

    /// `render` is checked without `parse`: a reference TOML parser must read its output
    /// as exactly the canonical document, and the same cartridge renders the same text.
    #[test]
    fn render_writes_the_canonical_document(cartridge in any_cartridge()) {
        let text = render(&cartridge);
        let read = text.parse::<toml::Table>();
        prop_assert_eq!(read.ok(), Some(model_table(&cartridge)), "\n{}", text);
        prop_assert_eq!(render(&cartridge.clone()), text);
    }

    /// `parse` is checked without `render`: documents written by the reference writer,
    /// with defaults left out or spelled out, with `\n` or `\r\n`.
    #[test]
    fn a_document_written_by_hand_parses_to_its_cartridge(
        cartridge in any_cartridge(),
        spell_defaults in any::<bool>(),
        crlf in any::<bool>(),
    ) {
        let mut text = lay_out(&blocks(&cartridge, spell_defaults)).text;
        if crlf {
            text = text.replace('\n', "\r\n");
        }
        prop_assert_eq!(parse_str(&text), Ok(cartridge.clone()), "\n{}", text);
        prop_assert_eq!(parse_bytes(text.as_bytes()), Ok(cartridge), "\n{}", text);
    }
}

// ---------------------------------------------------------------------------------------
// 2. Strictness: unknown keys
// ---------------------------------------------------------------------------------------

proptest! {
    #[test]
    fn an_unknown_key_at_any_depth_is_refused_with_its_path_and_line(
        cartridge in any_cartridge(),
        spell_defaults in any::<bool>(),
        table in any::<Index>(),
        slot in any::<Index>(),
        name in bogus_key(),
        val in any_value(),
    ) {
        let mut blocks = blocks(&cartridge, spell_defaults);
        let block = table.index(blocks.len());
        let slot = slot.index(blocks[block].entries.len() + 1);
        let name = fresh(name, &blocks[block].path);
        let defect = inject_key(&mut blocks, block, slot, &name, val);
        check_defect(&blocks, &defect)?;
    }

    #[test]
    fn an_unknown_table_header_at_any_depth_is_refused_with_its_path_and_line(
        cartridge in any_cartridge(),
        spell_defaults in any::<bool>(),
        parent in any::<Index>(),
        name in bogus_key(),
        array in any::<bool>(),
    ) {
        let mut blocks = blocks(&cartridge, spell_defaults);
        let parent = parent.index(blocks.len() + 1);
        let defect = inject_table(&mut blocks, parent, &name, array);
        check_defect(&blocks, &defect)?;
    }
}

/// Bounded and exhaustive: in a document that uses every declaration, an unknown key
/// in every table, at every position, and an unknown header under every table.
#[test]
fn an_unknown_key_is_refused_in_every_table_of_a_full_cartridge() {
    let full = blocks(&full_cartridge(), true);
    let mut tables_seen = BTreeSet::new();
    for block in 0..full.len() {
        tables_seen.insert(
            keys_of(&full[block].path)
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        );
        for slot in 0..=full[block].entries.len() {
            let mut blocks = full.clone();
            let defect = inject_key(&mut blocks, block, slot, "bogus", Val::Int(1));
            check_defect(&blocks, &defect).unwrap();
        }
    }
    for parent in 0..=full.len() {
        for array in [false, true] {
            let mut blocks = full.clone();
            let defect = inject_table(&mut blocks, parent, "bogus", array);
            check_defect(&blocks, &defect).unwrap();
        }
    }
    // The full cartridge really does reach every table the schema has.
    let words = |keys: &[&str]| keys.iter().map(|&k| k.to_owned()).collect::<Vec<_>>();
    assert_eq!(
        tables_seen,
        BTreeSet::from([
            words(&[]),
            words(&["worktree"]),
            words(&["dev_surface"]),
            words(&["tubes", "design"]),
            words(&["tubes", "surgical"]),
            words(&["inspectors"]),
            words(&["oracle"]),
            words(&["oracle", "exit"]),
            words(&["artifacts"]),
            words(&["artifacts", "renderers"]),
        ])
    );
}

// ---------------------------------------------------------------------------------------
// 3. Wrong types, missing keys, rule-breaking values
// ---------------------------------------------------------------------------------------

proptest! {
    #[test]
    fn a_value_of_the_wrong_type_is_refused_with_its_path_and_line(
        cartridge in any_cartridge(),
        spell_defaults in any::<bool>(),
        site in any::<Index>(),
        inside in any::<bool>(),
        element in any::<Index>(),
        pick in any::<Index>(),
    ) {
        let mut blocks = blocks(&cartridge, spell_defaults);
        let all = sites(&blocks, |_| true);
        let (block, entry) = all[site.index(all.len())];
        let target = &blocks[block].entries[entry];
        let (element, expected) = match &target.val {
            Val::Arr(items) if inside && !items.is_empty() => {
                (Some(element.index(items.len())), ValueType::String)
            }
            _ => (None, target.rule.ty()),
        };
        let defect = mistype(&mut blocks, block, entry, element, value_not_of(expected, pick));
        check_defect(&blocks, &defect)?;
    }

    #[test]
    fn a_table_of_the_wrong_type_is_refused_with_its_path_and_line(
        cartridge in any_cartridge(),
        spell_defaults in any::<bool>(),
        section in any::<Index>(),
        pick in any::<Index>(),
    ) {
        let mut blocks = blocks(&cartridge, spell_defaults);
        let all = sections(&blocks);
        let section = all[section.index(all.len())].clone();
        let wrong = value_not_of(section_type(&section), pick);
        let defect = mistype_section(&mut blocks, &section, wrong);
        check_defect(&blocks, &defect)?;
    }

    #[test]
    fn a_missing_required_key_is_refused_with_its_path_and_the_line_of_its_table(
        cartridge in any_cartridge(),
        spell_defaults in any::<bool>(),
        site in any::<Index>(),
    ) {
        let mut blocks = blocks(&cartridge, spell_defaults);
        let required = sites(&blocks, |entry| entry.required);
        let (block, entry) = required[site.index(required.len())];
        let defect = drop_key(&mut blocks, block, entry);
        check_defect(&blocks, &defect)?;
    }

    #[test]
    fn a_missing_exit_oracle_is_refused(
        cartridge in any_cartridge(),
        spell_defaults in any::<bool>(),
        whole_table in any::<bool>(),
    ) {
        let mut blocks = blocks(&cartridge, spell_defaults);
        let defect = if whole_table {
            blocks.retain(|block| keys_of(&block.path).first() != Some(&"oracle"));
            Defect { kind: ParseErrorKind::MissingKey, key: vec![key("oracle")], at: At::Table(0) }
        } else {
            blocks.retain(|block| keys_of(&block.path) != ["oracle", "exit"]);
            let oracle = blocks
                .iter()
                .position(|block| block.path == [key("oracle")])
                .expect("the writer always writes [oracle]");
            Defect {
                kind: ParseErrorKind::MissingKey,
                key: vec![key("oracle"), key("exit")],
                at: At::Table(oracle),
            }
        };
        check_defect(&blocks, &defect)?;
    }

    #[test]
    fn a_value_that_breaks_a_rule_is_refused_with_its_path_and_line(
        cartridge in any_cartridge(),
        spell_defaults in any::<bool>(),
        brk in any_break(),
        pick in any::<Index>(),
        pick_element in any::<Index>(),
    ) {
        let mut blocks = blocks(&cartridge, spell_defaults);
        // A document without a place for this break gets one that always has a place.
        let defect = match break_value(&mut blocks, &brk, pick, pick_element) {
            Some(defect) => defect,
            None => break_value(&mut blocks, &Break::EmptyArgv, pick, pick_element)
                .expect("every cartridge has an exit oracle argv"),
        };
        check_defect(&blocks, &defect)?;
    }
}

/// Bounded and exhaustive on the full cartridge: every key mistyped as every other type,
/// every array element mistyped, every table mistyped, every required key removed.
#[test]
fn every_key_of_a_full_cartridge_is_type_checked_and_every_required_key_is_required() {
    let full = blocks(&full_cartridge(), true);
    for (block, entry) in sites(&full, |_| true) {
        let target = &full[block].entries[entry];
        for wrong in sample_values() {
            if wrong.ty() != target.rule.ty() {
                let mut blocks = full.clone();
                let defect = mistype(&mut blocks, block, entry, None, wrong.clone());
                check_defect(&blocks, &defect).unwrap();
            }
            if let Val::Arr(items) = &target.val {
                for element in 0..items.len() {
                    if wrong.ty() != ValueType::String {
                        let mut blocks = full.clone();
                        let defect =
                            mistype(&mut blocks, block, entry, Some(element), wrong.clone());
                        check_defect(&blocks, &defect).unwrap();
                    }
                }
            }
        }
        if target.required {
            let mut blocks = full.clone();
            let defect = drop_key(&mut blocks, block, entry);
            check_defect(&blocks, &defect).unwrap();
        }
    }
    let all = sections(&full);
    assert_eq!(all.len(), 10, "{all:?}");
    for section in &all {
        for wrong in sample_values() {
            if wrong.ty() != section_type(section) {
                let mut blocks = full.clone();
                let defect = mistype_section(&mut blocks, section, wrong);
                check_defect(&blocks, &defect).unwrap();
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// 4. Totality
// ---------------------------------------------------------------------------------------

/// Whatever the bytes: no panic, bytes and text agree, an error stays inside the
/// document, and anything accepted is a cartridge that round-trips.
fn check_total(bytes: &[u8]) -> Check {
    let newlines = |bytes: &[u8]| bytes.split(|&byte| byte == b'\n').count() - 1;
    let got = parse_bytes(bytes);
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => {
            let want = ParseError {
                kind: ParseErrorKind::InvalidUtf8,
                key: KeyPath::default(),
                line: 1 + newlines(&bytes[..error.valid_up_to()]),
            };
            prop_assert_eq!(got, Err(want));
            return Ok(());
        }
    };
    prop_assert_eq!(&got, &parse_str(text));
    match got {
        Ok(cartridge) => {
            prop_assert_ne!(&cartridge.exit_oracle, &Vec::<ExitOracle>::new());
            prop_assert_eq!(parse_str(&render(&cartridge)), Ok(cartridge));
        }
        Err(error) => {
            prop_assert!(
                (1..=newlines(bytes) + 1).contains(&error.line),
                "line {} is outside the document: {:?}",
                error.line,
                error
            );
            prop_assert!(
                !matches!(error.kind, ParseErrorKind::InvalidUtf8),
                "{:?}",
                error
            );
            let syntax = matches!(error.kind, ParseErrorKind::Syntax { .. });
            prop_assert_eq!(error.key.0.is_empty(), syntax, "{:?}", error);
        }
    }
    Ok(())
}

/// One byte-level injury to a document.
#[derive(Debug, Clone)]
enum Injury {
    Delete(Index, Index),
    Insert(Index, Vec<u8>),
    Replace(Index, u8),
    Truncate(Index),
    Repeat(Index, Index),
}

fn any_injury() -> impl Strategy<Value = Injury> {
    let loud = select(b"\"'[]{}=,.#\\\n\r \t\x00\x7f\xff\xc3-_0aZ".to_vec());
    let byte = prop_oneof![3 => loud, 1 => any::<u8>()];
    prop_oneof![
        (any::<Index>(), any::<Index>()).prop_map(|(a, b)| Injury::Delete(a, b)),
        (any::<Index>(), vec(byte.clone(), 1..4)).prop_map(|(at, bytes)| Injury::Insert(at, bytes)),
        (any::<Index>(), byte).prop_map(|(at, byte)| Injury::Replace(at, byte)),
        any::<Index>().prop_map(Injury::Truncate),
        (any::<Index>(), any::<Index>()).prop_map(|(a, b)| Injury::Repeat(a, b)),
    ]
}

fn injure(mut bytes: Vec<u8>, injuries: &[Injury]) -> Vec<u8> {
    for injury in injuries {
        let span = |a: &Index, b: &Index, len: usize| {
            let (a, b) = (a.index(len + 1), b.index(len + 1));
            (a.min(b), a.max(b).min(a.min(b) + 24))
        };
        match injury {
            Injury::Delete(a, b) => {
                let (from, to) = span(a, b, bytes.len());
                bytes.drain(from..to);
            }
            Injury::Insert(at, extra) => {
                let at = at.index(bytes.len() + 1);
                bytes.splice(at..at, extra.iter().copied());
            }
            Injury::Replace(at, byte) => {
                if !bytes.is_empty() {
                    let at = at.index(bytes.len());
                    bytes[at] = *byte;
                }
            }
            Injury::Truncate(at) => bytes.truncate(at.index(bytes.len() + 1)),
            Injury::Repeat(a, b) => {
                let (from, to) = span(a, b, bytes.len());
                let copy = bytes[from..to].to_vec();
                bytes.splice(to..to, copy);
            }
        }
    }
    bytes
}

proptest! {
    #[test]
    fn parsing_arbitrary_bytes_never_panics(bytes in vec(any::<u8>(), 0..256)) {
        check_total(&bytes)?;
    }

    #[test]
    fn parsing_arbitrary_text_never_panics(text in "\\PC{0,64}|[ -~\n\t]{0,200}") {
        check_total(text.as_bytes())?;
    }

    #[test]
    fn parsing_toml_shaped_noise_never_panics(
        tokens in vec(
            select(vec![
                "schema", " = ", "=", "1", "2", "\n", "\r\n", "[", "]", "[[", "]]", "oracle", "exit",
                ".", "\"", "name", "argv", "\"x\"", "'x'", ",", "{", "}", "#", "'", "\"\"\"", "'''",
                "true", "artifacts", "renderers", "kinds", "\"flow\"", "\\", " ", "\t", "1979-05-27",
                "1e400", "inf", "nan", "-", "0x", "9223372036854775808", "\u{0}", "tubes", "ui",
                "[oracle]", "[[oracle.exit]]", "name = \"t\"", "argv = [\"true\"]", "schema = 1",
            ]),
            0..40,
        ),
    ) {
        check_total(tokens.concat().as_bytes())?;
    }

    #[test]
    fn parsing_an_injured_cartridge_never_panics(
        cartridge in any_cartridge(),
        spell_defaults in any::<bool>(),
        injuries in vec(any_injury(), 1..4),
    ) {
        let text = lay_out(&blocks(&cartridge, spell_defaults)).text;
        check_total(&injure(text.into_bytes(), &injuries))?;
    }
}

// ---------------------------------------------------------------------------------------
// The harness, checked against the reference parser alone
// ---------------------------------------------------------------------------------------

proptest! {
    /// The reference writer says what it means: the reference parser reads its documents
    /// as the canonical value, and every line it claims for a header or a key holds it.
    #[test]
    fn harness_the_writer_agrees_with_the_reference_parser(
        cartridge in any_cartridge(),
        spell_defaults in any::<bool>(),
    ) {
        let canonical = lay_out(&blocks(&cartridge, false));
        prop_assert_eq!(
            canonical.text.parse::<toml::Table>().ok(),
            Some(model_table(&cartridge)),
            "\n{}",
            canonical.text
        );
        let blocks = blocks(&cartridge, spell_defaults);
        let laid = lay_out(&blocks);
        prop_assert!(laid.text.parse::<toml::Table>().is_ok(), "\n{}", laid.text);
        let lines: Vec<&str> = laid.text.lines().collect();
        for (b, block) in blocks.iter().enumerate() {
            if let Some(header) = header(&block.path) {
                prop_assert_eq!(lines[laid.block_line[b] - 1], header);
            }
            for (e, entry) in block.entries.iter().enumerate() {
                let start = format!("{} = ", key_toml(&entry.key));
                prop_assert!(lines[laid.entry_line[b][e] - 1].starts_with(&start));
            }
        }
    }

    /// Every defect the harness plants is where it says, by the reference parser's
    /// reading: an unknown key is present at its path, a dropped key is absent.
    #[test]
    fn harness_planted_keys_are_where_the_reference_parser_finds_them(
        cartridge in any_cartridge(),
        table in any::<Index>(),
        slot in any::<Index>(),
        name in bogus_key(),
        parent in any::<Index>(),
        array in any::<bool>(),
    ) {
        let clean = blocks(&cartridge, true);
        let block = table.index(clean.len());
        let slot = slot.index(clean[block].entries.len() + 1);
        let keyed = fresh(name.clone(), &clean[block].path);
        let mut with_key = clean.clone();
        let by_key = inject_key(&mut with_key, block, slot, &keyed, Val::Int(1));
        let mut with_table = clean;
        let parent = parent.index(with_table.len() + 1);
        let by_table = inject_table(&mut with_table, parent, &name, array);
        for (blocks, defect) in [(with_key, by_key), (with_table, by_table)] {
            let text = lay_out(&blocks).text;
            let read: toml::Value = toml::Value::Table(text.parse::<toml::Table>().expect("still TOML"));
            let mut here = &read;
            for segment in &defect.key {
                here = match segment {
                    KeySegment::Key(name) => here.get(name.as_str()),
                    KeySegment::Index(n) => here.get(*n),
                }
                .expect("the planted key is at its path");
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// Examples: other spellings, and the lines they put errors on
// ---------------------------------------------------------------------------------------

fn error(kind: ParseErrorKind, path: &[KeySegment], line: usize) -> Result<Cartridge, ParseError> {
    Err(ParseError {
        kind,
        key: KeyPath(path.to_vec()),
        line,
    })
}

/// The smallest cartridge there is.
const MINIMAL: &str = "schema = 1\n\n[[oracle.exit]]\nname = \"t\"\nargv = [\"true\"]\n";

#[test]
fn the_smallest_cartridge_has_one_exit_oracle_and_defaults_everywhere_else() {
    let want = Cartridge {
        worktree_links: Vec::new(),
        dev_surface: None,
        tubes: BTreeMap::new(),
        inspectors: Vec::new(),
        protected_paths: Vec::new(),
        exit_oracle: vec![ExitOracle {
            name: "t".to_owned(),
            argv: vec!["true".to_owned()],
            artifacts: Vec::new(),
        }],
        artifacts: None,
    };
    assert_eq!(parse_str(MINIMAL), Ok(want));
}

/// The slug limit is 32 bytes: every named table takes 32 and refuses 33.
#[test]
fn a_name_of_32_bytes_is_accepted_and_one_of_33_is_refused() {
    use KeySegment::Index as I;
    let k = key;
    let longest = "a".repeat(32);
    let too_long = "a".repeat(33);
    let document = |inspector: &str, exit: &str, renderer: &str| {
        format!(
            "schema = 1\n\
             [[inspectors]]\nname = \"{inspector}\"\nargv = [\"a\"]\n\
             [[oracle.exit]]\nname = \"{exit}\"\nargv = [\"a\"]\n\
             [artifacts]\ndir = \"d\"\n\
             [[artifacts.renderers]]\nname = \"{renderer}\"\nkinds = [\"flow\"]\n"
        )
    };
    let accepted = parse_str(&document(&longest, &longest, &longest)).expect("32 bytes is a slug");
    assert_eq!(accepted.inspectors[0].name, longest);
    assert_eq!(accepted.exit_oracle[0].name, longest);
    for (text, path, line) in [
        (
            document(&too_long, "b", "c"),
            vec![k("inspectors"), I(0), k("name")],
            3,
        ),
        (
            document("a", &too_long, "c"),
            vec![k("oracle"), k("exit"), I(0), k("name")],
            6,
        ),
        (
            document("a", "b", &too_long),
            vec![k("artifacts"), k("renderers"), I(0), k("name")],
            11,
        ),
    ] {
        assert_eq!(
            parse_str(&text),
            error(invalid(ValueRejection::MalformedName), &path, line)
        );
    }
}

#[test]
fn any_toml_spelling_of_the_same_data_is_the_same_cartridge() {
    let otherwise = r#"# Comments, dotted keys, inline tables, literal strings, multi-line arrays.
schema = 1
worktree.links = ['.env.local', "node_modules"] # a literal string
dev_surface = { attach = ["scripts/dev-surface", "attach"], teardown = ["scripts/dev-surface", "teardown"] }
tubes.design.context = ["docs/sheets/SPEC.md"]
tubes.surgical.context = [
  "docs/architecture.md", # one per line
  "docs/ROADMAP.md",
]
inspectors = [
  { name = "logs", argv = ["scripts/logs-ro"] },
  { name = "db", argv = ["scripts/db-ro", "--json"] },
]

[artifacts]
"dir" = "docs/design"
renderers = [
  { name = "sheet", kinds = ["ui-mock", "architecture"], render = ["node", "docs/sheets/bundle.mjs"], check = ["node", "docs/sheets/shot.mjs"], self_contained = true },
  { name = "mermaid", kinds = ["sequence", "flow"], render = ["mmdc", "--input"], self_contained = false },
]

[oracle]
protected = ["""tests/**""", 'proptest-regressions/**']

[[oracle.exit]]
argv = ["cargo", "test", "--locked"]
artifacts = ["proptest-regressions/**"]
name = "hygiene"

[[oracle.exit]]
name = "lint"
argv = ["cargo", "clippy"]
artifacts = []
"#;
    assert_eq!(parse_str(otherwise), Ok(full_cartridge()));
    let canonical = lay_out(&blocks(&full_cartridge(), false)).text;
    assert_eq!(parse_str(&canonical), Ok(full_cartridge()));
}

#[test]
fn the_readme_sketch_is_a_cartridge_that_makes_all_seven_declarations() {
    let readme = include_str!("../../../README.md");
    let (_, rest) = readme
        .split_once("```toml\n")
        .expect("the README has a TOML sketch");
    let (sketch, _) = rest.split_once("```").expect("the sketch is closed");
    let cartridge = parse_str(sketch).expect("the README sketch is a valid cartridge");
    assert_ne!(cartridge.worktree_links, Vec::<String>::new());
    assert!(cartridge.dev_surface.is_some());
    assert!(!cartridge.tubes.is_empty());
    assert_ne!(cartridge.inspectors, Vec::<Inspector>::new());
    assert_ne!(cartridge.protected_paths, Vec::<String>::new());
    assert_ne!(cartridge.exit_oracle, Vec::<ExitOracle>::new());
    assert!(
        cartridge
            .artifacts
            .is_some_and(|artifacts| !artifacts.renderers.is_empty())
    );
}

#[test]
fn error_lines_follow_the_value_in_inline_and_multi_line_spellings() {
    use KeySegment::Index as I;
    let k = key;
    // An unknown key inside an inline table.
    assert_eq!(
        parse_str(&format!(
            "schema = 1\ndev_surface = {{ attach = [\"a\"], teardown = [\"b\"], bogus = 1 }}\n{}",
            &MINIMAL["schema = 1\n".len()..]
        )),
        error(
            ParseErrorKind::UnknownKey,
            &[k("dev_surface"), k("bogus")],
            2
        )
    );
    // A mistyped element on its own line of a multi-line array.
    assert_eq!(
        parse_str(&format!(
            "{MINIMAL}\n[worktree]\nlinks = [\n  \"a\",\n  7,\n]\n"
        )),
        error(
            ParseErrorKind::WrongType {
                expected: ValueType::String,
                found: ValueType::Integer
            },
            &[k("worktree"), k("links"), I(1)],
            10
        )
    );
    // A key missing from an inline table: the line of its opening brace.
    assert_eq!(
        parse_str(
            "schema = 1\n\n[oracle]\nexit = [\n  { name = \"a\", argv = [\"true\"] },\n  { name = \"b\" },\n]\n"
        ),
        error(
            ParseErrorKind::MissingKey,
            &[k("oracle"), k("exit"), I(1), k("argv")],
            6
        )
    );
    // Comments and blank lines count as lines.
    assert_eq!(
        parse_str(
            "# one\n\n# three\nschema = 1\n\n[oracle]\n# seven\nbogus = 1\n\n[[oracle.exit]]\nname = \"t\"\nargv = [\"true\"]\n"
        ),
        error(ParseErrorKind::UnknownKey, &[k("oracle"), k("bogus")], 8)
    );
    // A table with no header of its own: the first line that implies it.
    assert_eq!(
        parse_str(&format!(
            "{MINIMAL}\n[[artifacts.renderers]]\nname = \"m\"\nkinds = [\"flow\"]\n"
        )),
        error(ParseErrorKind::MissingKey, &[k("artifacts"), k("dir")], 7)
    );
    // An empty array where at least one table is required.
    assert_eq!(
        parse_str("schema = 1\n\n[oracle]\nexit = []\n"),
        error(
            ParseErrorKind::InvalidValue {
                reason: ValueRejection::Empty
            },
            &[k("oracle"), k("exit")],
            4
        )
    );
    // An unknown tube is an unknown key.
    assert_eq!(
        parse_str(&format!("{MINIMAL}\n[tubes.deploy]\ncontext = []\n")),
        error(ParseErrorKind::UnknownKey, &[k("tubes"), k("deploy")], 7)
    );
}

#[test]
fn schema_is_judged_before_anything_else() {
    let k = key;
    assert_eq!(
        parse_str(""),
        error(ParseErrorKind::MissingKey, &[k("schema")], 1)
    );
    assert_eq!(
        parse_str("# nothing but a comment\n\n"),
        error(ParseErrorKind::MissingKey, &[k("schema")], 1)
    );
    assert_eq!(
        parse_str("bogus = 1\n"),
        error(ParseErrorKind::MissingKey, &[k("schema")], 1)
    );
    assert_eq!(
        parse_str("bogus = 1\nschema = 2\n\n[future]\nkey = true\n"),
        error(
            ParseErrorKind::UnsupportedSchema { found: 2 },
            &[k("schema")],
            2
        )
    );
    assert_eq!(
        parse_str("bogus = 1\n\nschema = \"1\"\n"),
        error(
            ParseErrorKind::WrongType {
                expected: ValueType::Integer,
                found: ValueType::String
            },
            &[k("schema")],
            3
        )
    );
}

#[test]
fn text_that_is_not_toml_is_a_syntax_error_at_the_root() {
    let syntax_line = |text: &str| match parse_str(text) {
        Err(ParseError {
            kind: ParseErrorKind::Syntax { .. },
            key,
            line,
        }) if key == KeyPath::default() => line,
        other => panic!("expected a syntax error at the root, got {other:?}"),
    };
    assert_eq!(syntax_line("schema = 1\n\n[oracle]\n= 3\n"), 4);
    assert_eq!(syntax_line("schema = 1\nargv = [\"a\" \"b\"]\n"), 2);
    // A key defined twice is not TOML either; which of the two lines is named is free.
    assert!((1..=2).contains(&syntax_line("schema = 1\nschema = 1\n")));
}

#[test]
fn bytes_that_are_not_utf8_name_the_line_of_the_first_bad_byte() {
    let invalid_utf8 = |line| error(ParseErrorKind::InvalidUtf8, &[], line);
    assert_eq!(parse_bytes(b"\xff"), invalid_utf8(1));
    assert_eq!(
        parse_bytes(b"schema = 1\n\n[oracle]\nprotected = [\"\xff\"]\n\xfe\n"),
        invalid_utf8(4)
    );
    // A multi-byte character cut short by the end of the file.
    assert_eq!(parse_bytes(b"schema = 1\n# \xe2\x9c"), invalid_utf8(2));
}

#[test]
fn a_key_path_is_displayed_the_way_it_is_typed() {
    use KeySegment::Index as I;
    let k = key;
    for (path, shown) in [
        (vec![], "<root>"),
        (vec![k("schema")], "schema"),
        (
            vec![k("oracle"), k("exit"), I(1), k("bogus")],
            "oracle.exit[1].bogus",
        ),
        (vec![k("worktree"), k("links"), I(0)], "worktree.links[0]"),
        (
            vec![k("dev-surface"), k("a_b"), k("X9")],
            "dev-surface.a_b.X9",
        ),
        (vec![k("tubes"), k("my tube")], "tubes.\"my tube\""),
        (vec![k("a.b"), k("")], "\"a.b\".\"\""),
        (
            vec![k("say \"hi\""), k("back\\slash")],
            "\"say \\\"hi\\\"\".\"back\\\\slash\"",
        ),
    ] {
        assert_eq!(KeyPath(path).to_string(), shown);
    }
    let shown = ParseError {
        kind: ParseErrorKind::UnknownKey,
        key: KeyPath(vec![k("oracle"), k("exit"), I(1), k("bogus")]),
        line: 14,
    }
    .to_string();
    assert!(shown.contains("oracle.exit[1].bogus"), "{shown}");
    assert!(shown.contains("line 14"), "{shown}");
}
