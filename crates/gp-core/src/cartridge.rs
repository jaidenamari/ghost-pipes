//! Typed schema v1 of `cartridge.toml`, and its strict parser.
//!
//! A cartridge is the one file a repo commits to plug into `gp`. It makes seven
//! declarations, one of them optional:
//!
//! | Declaration | TOML | Field of [`Cartridge`] |
//! |---|---|---|
//! | worktree links | `[worktree] links` | [`worktree_links`](Cartridge::worktree_links) |
//! | dev-surface hook | `[dev_surface] attach`, `teardown` | [`dev_surface`](Cartridge::dev_surface) |
//! | tube context packs | `[tubes.<tube>] context` | [`tubes`](Cartridge::tubes) |
//! | read-only inspectors | `[[inspectors]] name`, `argv` | [`inspectors`](Cartridge::inspectors) |
//! | protected oracle paths | `[oracle] protected` | [`protected_paths`](Cartridge::protected_paths) |
//! | exit oracle | `[[oracle.exit]] name`, `argv`, `artifacts` | [`exit_oracle`](Cartridge::exit_oracle) |
//! | design kit (optional) | `[artifacts] dir`, `[[artifacts.renderers]]` | [`artifacts`](Cartridge::artifacts) |
//!
//! The whole file, with every key the schema knows:
//!
//! ```toml
//! schema = 1                              # required, must be 1
//!
//! [worktree]                              # optional table
//! links = [".env.local"]                  # required inside it
//!
//! [dev_surface]                           # optional table
//! attach   = ["scripts/dev", "attach"]    # required argv
//! teardown = ["scripts/dev", "teardown"]  # required argv
//!
//! [tubes.surgical]                        # optional, one table per tube:
//! context = ["docs/architecture.md"]      #   design discovery surgical ui swarm migration
//!
//! [[inspectors]]                          # optional array of tables
//! name = "logs"                           # required name, unique among inspectors
//! argv = ["scripts/logs-ro"]              # required argv
//!
//! [oracle]                                # required table
//! protected = ["tests/**"]                # optional, default []
//!
//! [[oracle.exit]]                         # required, at least one
//! name = "hygiene"                        # required name, unique among exit oracles
//! argv = ["cargo", "test"]                # required argv
//! artifacts = ["proptest-regressions/**"] # optional, default []
//!
//! [artifacts]                             # optional table: the design / spec kit
//! dir = "docs/design"                     # required inside it
//!
//! [[artifacts.renderers]]                 # optional array of tables
//! name = "sheet"                          # required name, unique among renderers
//! kinds = ["architecture"]                # required, at least one, no repeats:
//!                                         #   sequence architecture flow ui-mock
//! render = ["node", "render.mjs"]         # optional argv
//! check  = ["node", "check.mjs"]          # optional argv
//! self_contained = true                   # optional, default false
//! ```
//!
//! # Strictness
//!
//! The parser accepts exactly the keys above. Anything else is a hard error that names
//! the offending key by its dotted path and its 1-based line: see [`ParseError`].
//!
//! - A **name** is a slug: `[a-z][a-z0-9_-]{0,31}`.
//! - An **argv** is a non-empty array of strings whose first element is not empty.
//! - Every other string is taken as written, the empty string included.
//! - Any TOML spelling of the same data is the same cartridge: dotted keys, inline
//!   tables, literal strings, multi-line arrays, comments.
//!
//! # Paths
//!
//! Parsing never touches the filesystem, so [`parse_str`] and [`parse_bytes`] keep path
//! strings as written. [`load_from_repo`] also checks that each one stays under the repo
//! root, by the rule of [`crate::paths`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::fs;
use std::io;
use std::path::Path;

use toml::Spanned;
use toml::de::{DeArray, DeTable, DeValue};

use crate::paths::{PathError, resolve_contained_path};

/// The name of the cartridge file, directly under the repo root.
pub const FILE_NAME: &str = "cartridge.toml";

/// The only `schema` value this parser reads.
pub const SCHEMA_VERSION: i64 = 1;

/// A parsed, valid `cartridge.toml`.
///
/// Every value returned by [`parse_str`] satisfies the rules of the [module docs](self).
/// The fields are public so that policy code can read them; a value built by hand has to
/// keep those rules itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cartridge {
    /// `[worktree] links`: repo-relative paths shared from the main checkout into a fresh worktree.
    pub worktree_links: Vec<String>,
    /// `[dev_surface]`: the hook that attaches and tears down a live dev-surface.
    pub dev_surface: Option<DevSurface>,
    /// `[tubes.<tube>]`: what each tube reads first.
    pub tubes: BTreeMap<TubeId, Tube>,
    /// `[[inspectors]]`: read-only batch CLIs a Tier 0 agent may run, in file order.
    pub inspectors: Vec<Inspector>,
    /// `[oracle] protected`: path patterns sealed read-only during the Build step.
    pub protected_paths: Vec<String>,
    /// `[[oracle.exit]]`: the gates `gp` runs itself before an exit unlocks, in file order. Never empty.
    pub exit_oracle: Vec<ExitOracle>,
    /// `[artifacts]`: the project's design / spec kit, if it declares one.
    pub artifacts: Option<Artifacts>,
}

/// `[dev_surface]`: how a worktree gets, and gives back, its live dev-surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevSurface {
    /// `attach`: the argv `gp` runs to mount or proxy the surface.
    pub attach: Vec<String>,
    /// `teardown`: the argv `gp` runs to release it.
    pub teardown: Vec<String>,
}

/// The pipes a ticket can ride: the design pipe and the five control tubes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TubeId {
    /// `design`: pipe 00, Design & Spec.
    Design,
    /// `discovery`: tube 01.
    Discovery,
    /// `surgical`: tube 02.
    Surgical,
    /// `ui`: tube 03.
    Ui,
    /// `swarm`: tube 04.
    Swarm,
    /// `migration`: tube 05.
    Migration,
}

/// `[tubes.<tube>]`: one tube's settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tube {
    /// `context`: repo-relative paths the tube reads first, in file order.
    pub context_packs: Vec<String>,
}

/// One `[[inspectors]]` entry: a read-only batch CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspector {
    /// `name`: a slug, unique among inspectors.
    pub name: String,
    /// `argv`: the command, never passed through a shell.
    pub argv: Vec<String>,
}

/// One `[[oracle.exit]]` entry: a gate `gp` runs out of band.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitOracle {
    /// `name`: a slug, unique among exit oracles.
    pub name: String,
    /// `argv`: the command, never passed through a shell.
    pub argv: Vec<String>,
    /// `artifacts`: path patterns whose digests go into the receipt.
    pub artifacts: Vec<String>,
}

/// `[artifacts]`: the design / spec kit the Design & Spec pipe draws with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifacts {
    /// `dir`: the repo-relative directory approved artifacts live in.
    pub dir: String,
    /// `[[artifacts.renderers]]`: the renderers the project uses, in file order.
    pub renderers: Vec<Renderer>,
}

/// One `[[artifacts.renderers]]` entry: a way to draw a kind of design artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renderer {
    /// `name`: a slug, unique among renderers.
    pub name: String,
    /// `kinds`: what this renderer draws. Never empty.
    pub kinds: BTreeSet<ArtifactKind>,
    /// `render`: the argv `gp` runs to draw an artifact, if drawing needs a command.
    pub render: Option<Vec<String>>,
    /// `check`: the argv `gp` runs before the human design gate; it must exit 0.
    pub check: Option<Vec<String>>,
    /// `self_contained`: whether the output is one file with no outside references.
    pub self_contained: bool,
}

/// What a design artifact shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArtifactKind {
    /// `sequence`: a sequence diagram.
    Sequence,
    /// `architecture`: an architecture sheet.
    Architecture,
    /// `flow`: a flow chart.
    Flow,
    /// `ui-mock`: a UI mock.
    UiMock,
}

/// Where in the document a value sits: `oracle.exit[1].argv[0]`.
///
/// The empty path is the document root.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct KeyPath(pub Vec<KeySegment>);

/// One step of a [`KeyPath`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeySegment {
    /// A table key, unquoted and unescaped.
    Key(String),
    /// A 0-based position in an array or an array of tables.
    Index(usize),
}

/// Writes the path the way a person would type it into the file.
///
/// - Keys are joined with `.`; an index follows its array as `[n]`: `oracle.exit[1].bogus`.
/// - A key that is not a bare TOML key (`[A-Za-z0-9_-]+`) is written as a basic string,
///   with `\` and `"` escaped by a backslash: `tubes."my tube"`.
/// - The root is written `<root>`.
impl fmt::Display for KeyPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return f.write_str("<root>");
        }
        for (idx, segment) in self.0.iter().enumerate() {
            match segment {
                KeySegment::Key(name) => {
                    if idx > 0 {
                        f.write_str(".")?;
                    }
                    if is_bare_toml_key(name) {
                        f.write_str(name)?;
                    } else {
                        write_basic_string(f, name)?;
                    }
                }
                KeySegment::Index(n) => {
                    write!(f, "[{n}]")?;
                }
            }
        }
        Ok(())
    }
}

/// The type of a TOML value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValueType {
    /// A string of any of the four TOML spellings.
    String,
    /// An integer.
    Integer,
    /// A float.
    Float,
    /// A boolean.
    Boolean,
    /// An offset date-time, local date-time, local date or local time.
    Datetime,
    /// An array, an array of tables included.
    Array,
    /// A table, an inline table included.
    Table,
}

/// Why a document is not a cartridge: what is wrong, at which key, on which line.
///
/// # Which key
///
/// `key` is the exact path of the offending key or value. For an unknown key it is the
/// outermost key the schema does not know, never something inside it. For a missing key
/// it is the path the key would have had. For [`InvalidUtf8`](ParseErrorKind::InvalidUtf8)
/// and [`Syntax`](ParseErrorKind::Syntax) it is the root.
///
/// # Which line
///
/// `line` is 1-based and counts `\n`.
///
/// | Kind | Line |
/// |---|---|
/// | `InvalidUtf8` | the line holding the first invalid byte |
/// | `Syntax` | the line the TOML error is on |
/// | `UnknownKey` | the line of the key, or of the `[header]` that introduces it |
/// | `MissingKey` | the line of the enclosing table's `[header]`, `[[header]]` or opening `{`; 1 for the root; for a table that has no header of its own, the first line that implies it |
/// | everything else | the line the offending value starts on (for a table, as for `MissingKey`) |
///
/// # Which error
///
/// A document with one defect gets exactly that defect's error. When there are several:
/// invalid UTF-8 and TOML syntax come first, then `schema` (missing, mistyped or
/// unsupported), and the order among the rest is not part of the contract.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{key}: {kind} (line {line})")]
pub struct ParseError {
    /// What is wrong.
    pub kind: ParseErrorKind,
    /// The dotted path of the offending key or value.
    pub key: KeyPath,
    /// The 1-based line.
    pub line: usize,
}

/// What is wrong with a document.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseErrorKind {
    /// The bytes are not UTF-8.
    #[error("the file is not valid UTF-8")]
    InvalidUtf8,
    /// The text is not TOML: malformed syntax, or a key or table defined twice.
    #[error("not valid TOML: {message}")]
    Syntax {
        /// The TOML parser's own words. Not part of the contract.
        message: String,
    },
    /// A key the schema does not know.
    #[error("unknown key")]
    UnknownKey,
    /// A required key is absent.
    #[error("missing required key")]
    MissingKey,
    /// A value of the wrong TOML type.
    #[error("expected {expected:?}, found {found:?}")]
    WrongType {
        /// The type the schema wants here.
        expected: ValueType,
        /// The type the document has here.
        found: ValueType,
    },
    /// `schema` is an integer other than [`SCHEMA_VERSION`].
    #[error("unsupported schema version {found}, this gp reads {SCHEMA_VERSION}")]
    UnsupportedSchema {
        /// The version the document asks for.
        found: i64,
    },
    /// A value of the right type that breaks a rule of the schema.
    #[error("{reason}")]
    InvalidValue {
        /// The rule it breaks.
        reason: ValueRejection,
    },
}

/// The rule a well-typed value breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
pub enum ValueRejection {
    /// An argv, a `kinds` array or `oracle.exit` with no element, or an argv whose first element is `""`.
    #[error("must not be empty")]
    Empty,
    /// A name that is not a slug `[a-z][a-z0-9_-]{0,31}`.
    #[error("a name is a slug: [a-z][a-z0-9_-]{{0,31}}")]
    MalformedName,
    /// A name already used earlier in the same array of tables, or a kind already listed in the same `kinds`.
    #[error("already used earlier")]
    Duplicate,
    /// A `kinds` element that is not one of `sequence`, `architecture`, `flow`, `ui-mock`.
    #[error("not one of: sequence, architecture, flow, ui-mock")]
    UnknownVariant,
}

/// Parses a `cartridge.toml` held as text.
///
/// Total: every input returns `Ok` or `Err`; none panics.
///
/// # Errors
///
/// A [`ParseError`] naming the kind, the key path and the line, as its docs lay out.
pub fn parse_str(input: &str) -> Result<Cartridge, ParseError> {
    let parser = Parser { input };
    parser.parse()
}

/// Parses a `cartridge.toml` held as bytes, as read from disk.
///
/// Agrees with [`parse_str`] on every UTF-8 input. Total, like it.
///
/// # Errors
///
/// [`ParseErrorKind::InvalidUtf8`] at the root, on the line of the first invalid byte,
/// when the bytes are not UTF-8; otherwise whatever [`parse_str`] returns.
pub fn parse_bytes(input: &[u8]) -> Result<Cartridge, ParseError> {
    match std::str::from_utf8(input) {
        Ok(text) => parse_str(text),
        Err(err) => Err(ParseError {
            kind: ParseErrorKind::InvalidUtf8,
            key: KeyPath::default(),
            line: line_number(&input[..err.valid_up_to()]),
        }),
    }
}

/// Why a repo's cartridge could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LoadError {
    /// The file cannot be read.
    #[error("cannot read `{FILE_NAME}`: {kind}")]
    Read {
        /// What the filesystem said; `NotFound` when the repo has no cartridge.
        kind: io::ErrorKind,
    },
    /// The file is not a cartridge.
    #[error(transparent)]
    Parse(#[from] ParseError),
    /// A path the cartridge names is not contained in the repo.
    #[error("{key}: {source}")]
    Containment {
        /// The dotted path of the offending value: `worktree.links[0]`.
        key: KeyPath,
        /// The path as written, and why it was refused.
        source: PathError,
    },
}

/// Reads, parses and checks the `cartridge.toml` of the repo at `repo_root`.
///
/// Every path the cartridge names is resolved with [`resolve_contained_path`], in this
/// order: `worktree.links`, `tubes.<tube>.context`, `oracle.protected`, the `artifacts` of
/// each `oracle.exit`, `artifacts.dir`. The paths need not exist, and the cartridge keeps
/// them as written. An argv is a command, not a path, and is not checked.
///
/// A pattern such as `tests/**` is checked as a literal path. That refuses a pattern that
/// starts outside the repo; it says nothing about the files the pattern matches later.
///
/// # Errors
///
/// The first [`LoadError`] met: the file cannot be read, is not a cartridge, or names a
/// path that is not contained in the repo.
pub fn load_from_repo(repo_root: &Path) -> Result<Cartridge, LoadError> {
    let bytes =
        fs::read(repo_root.join(FILE_NAME)).map_err(|err| LoadError::Read { kind: err.kind() })?;
    let cartridge = parse_bytes(&bytes)?;
    check_containment(repo_root, &cartridge)?;
    Ok(cartridge)
}

fn check_containment(repo_root: &Path, cartridge: &Cartridge) -> Result<(), LoadError> {
    check_paths(repo_root, &cartridge.worktree_links, || {
        key_path(&["worktree", "links"])
    })?;
    for (tube, settings) in &cartridge.tubes {
        check_paths(repo_root, &settings.context_packs, || {
            key_path(&["tubes", tube_key(*tube), "context"])
        })?;
    }
    check_paths(repo_root, &cartridge.protected_paths, || {
        key_path(&["oracle", "protected"])
    })?;
    for (idx, exit) in cartridge.exit_oracle.iter().enumerate() {
        check_paths(repo_root, &exit.artifacts, || {
            child_key(
                &child_index(&key_path(&["oracle", "exit"]), idx),
                "artifacts",
            )
        })?;
    }
    if let Some(artifacts) = &cartridge.artifacts {
        check_path(repo_root, &artifacts.dir, || {
            key_path(&["artifacts", "dir"])
        })?;
    }
    Ok(())
}

/// Checks every element of the array at `key`.
fn check_paths(
    repo_root: &Path,
    raws: &[String],
    key: impl Fn() -> Vec<KeySegment>,
) -> Result<(), LoadError> {
    for (idx, raw) in raws.iter().enumerate() {
        check_path(repo_root, raw, || child_index(&key(), idx))?;
    }
    Ok(())
}

fn check_path(
    repo_root: &Path,
    raw: &str,
    key: impl FnOnce() -> Vec<KeySegment>,
) -> Result<(), LoadError> {
    match resolve_contained_path(repo_root, raw) {
        Ok(_) => Ok(()),
        Err(source) => Err(LoadError::Containment {
            key: KeyPath(key()),
            source,
        }),
    }
}

/// Writes a cartridge as canonical TOML.
///
/// - `parse_str(&render(c)) == Ok(c)` for every valid `c`.
/// - Canonical means that what equals its default is left out: no `[worktree]` when there
///   are no links, no `[tubes]`, `inspectors`, `protected`, exit `artifacts` or `renderers`
///   when empty, no `self_contained` when false, no `[dev_surface]` or `[artifacts]` when
///   `None`. Everything else is written, in the key names of the [module docs](self).
/// - The same cartridge always renders to the same text.
///
/// A cartridge that breaks the rules of the schema is rendered as it is, not checked.
#[must_use]
pub fn render(cartridge: &Cartridge) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "schema = {SCHEMA_VERSION}");

    if !cartridge.worktree_links.is_empty() {
        out.push_str("\n[worktree]\nlinks = ");
        push_string_array(&mut out, &cartridge.worktree_links);
        out.push('\n');
    }

    if let Some(dev_surface) = &cartridge.dev_surface {
        out.push_str("\n[dev_surface]\nattach = ");
        push_string_array(&mut out, &dev_surface.attach);
        out.push_str("\nteardown = ");
        push_string_array(&mut out, &dev_surface.teardown);
        out.push('\n');
    }

    for (tube, settings) in &cartridge.tubes {
        let _ = writeln!(out, "\n[tubes.{}]", tube_key(*tube));
        out.push_str("context = ");
        push_string_array(&mut out, &settings.context_packs);
        out.push('\n');
    }

    for inspector in &cartridge.inspectors {
        out.push_str("\n[[inspectors]]\nname = ");
        push_basic_string(&mut out, &inspector.name);
        out.push_str("\nargv = ");
        push_string_array(&mut out, &inspector.argv);
        out.push('\n');
    }

    render_oracle(&mut out, cartridge);

    if let Some(artifacts) = &cartridge.artifacts {
        render_artifacts(&mut out, artifacts);
    }

    out
}

fn render_oracle(out: &mut String, cartridge: &Cartridge) {
    if !cartridge.protected_paths.is_empty() || cartridge.exit_oracle.is_empty() {
        out.push_str("\n[oracle]\n");
        if !cartridge.protected_paths.is_empty() {
            out.push_str("protected = ");
            push_string_array(out, &cartridge.protected_paths);
            out.push('\n');
        }
        if cartridge.exit_oracle.is_empty() {
            out.push_str("exit = []\n");
        }
    }

    for exit in &cartridge.exit_oracle {
        out.push_str("\n[[oracle.exit]]\nname = ");
        push_basic_string(out, &exit.name);
        out.push_str("\nargv = ");
        push_string_array(out, &exit.argv);
        out.push('\n');
        if !exit.artifacts.is_empty() {
            out.push_str("artifacts = ");
            push_string_array(out, &exit.artifacts);
            out.push('\n');
        }
    }
}

fn render_artifacts(out: &mut String, artifacts: &Artifacts) {
    out.push_str("\n[artifacts]\ndir = ");
    push_basic_string(out, &artifacts.dir);
    out.push('\n');

    for renderer in &artifacts.renderers {
        out.push_str("\n[[artifacts.renderers]]\nname = ");
        push_basic_string(out, &renderer.name);
        out.push_str("\nkinds = [");
        for (idx, kind) in renderer.kinds.iter().enumerate() {
            if idx > 0 {
                out.push_str(", ");
            }
            push_basic_string(out, kind_word(*kind));
        }
        out.push_str("]\n");
        if let Some(render_argv) = &renderer.render {
            out.push_str("render = ");
            push_string_array(out, render_argv);
            out.push('\n');
        }
        if let Some(check_argv) = &renderer.check {
            out.push_str("check = ");
            push_string_array(out, check_argv);
            out.push('\n');
        }
        if renderer.self_contained {
            out.push_str("self_contained = true\n");
        }
    }
}

fn is_bare_toml_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Writes `text` as a TOML basic string.
fn write_basic_string(out: &mut impl fmt::Write, text: &str) -> fmt::Result {
    out.write_str("\"")?;
    for ch in text.chars() {
        match ch {
            '"' => out.write_str("\\\"")?,
            '\\' => out.write_str("\\\\")?,
            c if u32::from(c) < 0x20 || c == '\u{7f}' => {
                write!(out, "\\u{:04X}", u32::from(c))?;
            }
            c => out.write_char(c)?,
        }
    }
    out.write_str("\"")
}

fn push_basic_string(out: &mut String, text: &str) {
    // Writing to a `String` cannot fail.
    let _ = write_basic_string(out, text);
}

fn push_string_array(out: &mut String, items: &[String]) {
    out.push('[');
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        push_basic_string(out, item);
    }
    out.push(']');
}

const fn tube_key(tube: TubeId) -> &'static str {
    match tube {
        TubeId::Design => "design",
        TubeId::Discovery => "discovery",
        TubeId::Surgical => "surgical",
        TubeId::Ui => "ui",
        TubeId::Swarm => "swarm",
        TubeId::Migration => "migration",
    }
}

fn parse_tube_id(key: &str) -> Option<TubeId> {
    match key {
        "design" => Some(TubeId::Design),
        "discovery" => Some(TubeId::Discovery),
        "surgical" => Some(TubeId::Surgical),
        "ui" => Some(TubeId::Ui),
        "swarm" => Some(TubeId::Swarm),
        "migration" => Some(TubeId::Migration),
        _ => None,
    }
}

const fn kind_word(kind: ArtifactKind) -> &'static str {
    match kind {
        ArtifactKind::Sequence => "sequence",
        ArtifactKind::Architecture => "architecture",
        ArtifactKind::Flow => "flow",
        ArtifactKind::UiMock => "ui-mock",
    }
}

fn parse_artifact_kind(word: &str) -> Option<ArtifactKind> {
    match word {
        "sequence" => Some(ArtifactKind::Sequence),
        "architecture" => Some(ArtifactKind::Architecture),
        "flow" => Some(ArtifactKind::Flow),
        "ui-mock" => Some(ArtifactKind::UiMock),
        _ => None,
    }
}

fn is_valid_slug(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 32 {
        return false;
    }
    if !bytes[0].is_ascii_lowercase() {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

const fn value_type(val: &DeValue<'_>) -> ValueType {
    match val {
        DeValue::String(_) => ValueType::String,
        DeValue::Integer(_) => ValueType::Integer,
        DeValue::Float(_) => ValueType::Float,
        DeValue::Boolean(_) => ValueType::Boolean,
        DeValue::Datetime(_) => ValueType::Datetime,
        DeValue::Array(_) => ValueType::Array,
        DeValue::Table(_) => ValueType::Table,
    }
}

fn key_path(names: &[&str]) -> Vec<KeySegment> {
    names
        .iter()
        .map(|name| KeySegment::Key((*name).to_owned()))
        .collect()
}

fn child_key(base: &[KeySegment], name: &str) -> Vec<KeySegment> {
    let mut path = Vec::with_capacity(base.len() + 1);
    path.extend_from_slice(base);
    path.push(KeySegment::Key(name.to_owned()));
    path
}

fn child_index(base: &[KeySegment], idx: usize) -> Vec<KeySegment> {
    let mut path = Vec::with_capacity(base.len() + 1);
    path.extend_from_slice(base);
    path.push(KeySegment::Index(idx));
    path
}

fn line_number(prefix: &[u8]) -> usize {
    prefix.split(|&byte| byte == b'\n').count()
}

struct Parser<'a> {
    input: &'a str,
}

impl Parser<'_> {
    fn line_of(&self, offset: usize) -> usize {
        let clamped = offset.min(self.input.len());
        line_number(&self.input.as_bytes()[..clamped])
    }

    fn err(&self, kind: ParseErrorKind, path: Vec<KeySegment>, offset: usize) -> ParseError {
        ParseError {
            kind,
            key: KeyPath(path),
            line: self.line_of(offset),
        }
    }

    fn syntax_err(&self, message: String, offset: usize) -> ParseError {
        ParseError {
            kind: ParseErrorKind::Syntax { message },
            key: KeyPath::default(),
            line: self.line_of(offset),
        }
    }

    fn parse(&self) -> Result<Cartridge, ParseError> {
        let root_spanned = DeTable::parse(self.input).map_err(|err| {
            let offset = err.span().map_or(0, |span| span.start);
            self.syntax_err(err.message().to_owned(), offset)
        })?;
        let root = root_spanned.get_ref();
        self.validate_table_scalars(root)?;

        // Check `schema` before anything else.
        self.parse_schema(root)?;

        self.reject_unknown_keys(
            root,
            &[],
            &[
                "schema",
                "worktree",
                "dev_surface",
                "tubes",
                "inspectors",
                "oracle",
                "artifacts",
            ],
        )?;

        let worktree_links = match root.get("worktree") {
            Some(val) => self.parse_worktree(val)?,
            None => Vec::new(),
        };
        let dev_surface = match root.get("dev_surface") {
            Some(val) => Some(self.parse_dev_surface(val)?),
            None => None,
        };
        let tubes = match root.get("tubes") {
            Some(val) => self.parse_tubes(val)?,
            None => BTreeMap::new(),
        };
        let inspectors = match root.get("inspectors") {
            Some(val) => self.parse_inspectors(val)?,
            None => Vec::new(),
        };
        let oracle_val = root
            .get("oracle")
            .ok_or_else(|| self.err(ParseErrorKind::MissingKey, child_key(&[], "oracle"), 0))?;
        let (protected_paths, exit_oracle) = self.parse_oracle(oracle_val)?;
        let artifacts = match root.get("artifacts") {
            Some(val) => Some(self.parse_artifacts(val)?),
            None => None,
        };

        Ok(Cartridge {
            worktree_links,
            dev_surface,
            tubes,
            inspectors,
            protected_paths,
            exit_oracle,
            artifacts,
        })
    }

    fn validate_table_scalars(&self, table: &DeTable<'_>) -> Result<(), ParseError> {
        for (_, val) in table {
            self.validate_value_scalars(val)?;
        }
        Ok(())
    }

    fn validate_value_scalars(&self, val: &Spanned<DeValue<'_>>) -> Result<(), ParseError> {
        match val.get_ref() {
            DeValue::Integer(int) => {
                if i64::from_str_radix(int.as_str(), int.radix()).is_err() {
                    return Err(self.syntax_err(
                        format!("integer `{int}` is out of 64-bit signed range"),
                        val.span().start,
                    ));
                }
            }
            DeValue::Float(float) => {
                let raw = float.as_str();
                let valid = raw
                    .parse::<f64>()
                    .is_ok_and(|f| !f.is_infinite() || raw.contains("inf"));
                if !valid {
                    return Err(self.syntax_err(
                        format!("floating-point number `{raw}` overflowed"),
                        val.span().start,
                    ));
                }
            }
            DeValue::Array(arr) => {
                for item in arr {
                    self.validate_value_scalars(item)?;
                }
            }
            DeValue::Table(tbl) => self.validate_table_scalars(tbl)?,
            DeValue::String(_) | DeValue::Boolean(_) | DeValue::Datetime(_) => {}
        }
        Ok(())
    }

    fn parse_schema(&self, root: &DeTable<'_>) -> Result<(), ParseError> {
        let path = child_key(&[], "schema");
        let val = root
            .get("schema")
            .ok_or_else(|| self.err(ParseErrorKind::MissingKey, path.clone(), 0))?;
        let Some(int) = val.get_ref().as_integer() else {
            return Err(self.err(
                ParseErrorKind::WrongType {
                    expected: ValueType::Integer,
                    found: value_type(val.get_ref()),
                },
                path,
                val.span().start,
            ));
        };
        let version = i64::from_str_radix(int.as_str(), int.radix()).map_err(|_| {
            self.syntax_err(
                format!("integer `{int}` is out of 64-bit signed range"),
                val.span().start,
            )
        })?;
        if version != SCHEMA_VERSION {
            return Err(self.err(
                ParseErrorKind::UnsupportedSchema { found: version },
                path,
                val.span().start,
            ));
        }
        Ok(())
    }

    fn reject_unknown_keys(
        &self,
        table: &DeTable<'_>,
        base: &[KeySegment],
        allowed: &[&str],
    ) -> Result<(), ParseError> {
        for (key, _) in table {
            let name = key.get_ref().as_ref();
            if !allowed.contains(&name) {
                return Err(self.err(
                    ParseErrorKind::UnknownKey,
                    child_key(base, name),
                    key.span().start,
                ));
            }
        }
        Ok(())
    }

    fn expect_table<'v>(
        &self,
        val: &'v Spanned<DeValue<'v>>,
        path: &[KeySegment],
    ) -> Result<&'v DeTable<'v>, ParseError> {
        val.get_ref().as_table().ok_or_else(|| {
            self.err(
                ParseErrorKind::WrongType {
                    expected: ValueType::Table,
                    found: value_type(val.get_ref()),
                },
                path.to_vec(),
                val.span().start,
            )
        })
    }

    fn expect_array<'v>(
        &self,
        val: &'v Spanned<DeValue<'v>>,
        path: &[KeySegment],
    ) -> Result<&'v DeArray<'v>, ParseError> {
        val.get_ref().as_array().ok_or_else(|| {
            self.err(
                ParseErrorKind::WrongType {
                    expected: ValueType::Array,
                    found: value_type(val.get_ref()),
                },
                path.to_vec(),
                val.span().start,
            )
        })
    }

    fn expect_string<'v>(
        &self,
        val: &'v Spanned<DeValue<'v>>,
        path: &[KeySegment],
    ) -> Result<&'v str, ParseError> {
        val.get_ref().as_str().ok_or_else(|| {
            self.err(
                ParseErrorKind::WrongType {
                    expected: ValueType::String,
                    found: value_type(val.get_ref()),
                },
                path.to_vec(),
                val.span().start,
            )
        })
    }

    fn expect_bool(
        &self,
        val: &Spanned<DeValue<'_>>,
        path: &[KeySegment],
    ) -> Result<bool, ParseError> {
        val.get_ref().as_bool().ok_or_else(|| {
            self.err(
                ParseErrorKind::WrongType {
                    expected: ValueType::Boolean,
                    found: value_type(val.get_ref()),
                },
                path.to_vec(),
                val.span().start,
            )
        })
    }

    fn require_field<'v>(
        &self,
        table: &'v DeTable<'v>,
        table_offset: usize,
        base: &[KeySegment],
        name: &str,
    ) -> Result<&'v Spanned<DeValue<'v>>, ParseError> {
        table.get(name).ok_or_else(|| {
            self.err(
                ParseErrorKind::MissingKey,
                child_key(base, name),
                table_offset,
            )
        })
    }

    fn parse_string_array(
        &self,
        val: &Spanned<DeValue<'_>>,
        path: &[KeySegment],
    ) -> Result<Vec<String>, ParseError> {
        let arr = self.expect_array(val, path)?;
        let mut out = Vec::with_capacity(arr.len());
        for (idx, item) in arr.iter().enumerate() {
            let item_path = child_index(path, idx);
            let text = self.expect_string(item, &item_path)?;
            out.push(text.to_owned());
        }
        Ok(out)
    }

    fn parse_argv(
        &self,
        val: &Spanned<DeValue<'_>>,
        path: &[KeySegment],
    ) -> Result<Vec<String>, ParseError> {
        let arr = self.expect_array(val, path)?;
        if arr.is_empty() {
            return Err(self.err(
                ParseErrorKind::InvalidValue {
                    reason: ValueRejection::Empty,
                },
                path.to_vec(),
                val.span().start,
            ));
        }
        let mut out = Vec::with_capacity(arr.len());
        for (idx, item) in arr.iter().enumerate() {
            let item_path = child_index(path, idx);
            let text = self.expect_string(item, &item_path)?;
            if idx == 0 && text.is_empty() {
                return Err(self.err(
                    ParseErrorKind::InvalidValue {
                        reason: ValueRejection::Empty,
                    },
                    item_path,
                    item.span().start,
                ));
            }
            out.push(text.to_owned());
        }
        Ok(out)
    }

    fn parse_unique_name(
        &self,
        table: &DeTable<'_>,
        table_offset: usize,
        base: &[KeySegment],
        seen: &mut BTreeSet<String>,
    ) -> Result<String, ParseError> {
        let val = self.require_field(table, table_offset, base, "name")?;
        let path = child_key(base, "name");
        let name = self.expect_string(val, &path)?;
        if !is_valid_slug(name) {
            return Err(self.err(
                ParseErrorKind::InvalidValue {
                    reason: ValueRejection::MalformedName,
                },
                path,
                val.span().start,
            ));
        }
        let owned = name.to_owned();
        if !seen.insert(owned.clone()) {
            return Err(self.err(
                ParseErrorKind::InvalidValue {
                    reason: ValueRejection::Duplicate,
                },
                path,
                val.span().start,
            ));
        }
        Ok(owned)
    }

    fn parse_worktree(&self, val: &Spanned<DeValue<'_>>) -> Result<Vec<String>, ParseError> {
        let base = child_key(&[], "worktree");
        let table = self.expect_table(val, &base)?;
        self.reject_unknown_keys(table, &base, &["links"])?;
        let links = self.require_field(table, val.span().start, &base, "links")?;
        self.parse_string_array(links, &child_key(&base, "links"))
    }

    fn parse_dev_surface(&self, val: &Spanned<DeValue<'_>>) -> Result<DevSurface, ParseError> {
        let base = child_key(&[], "dev_surface");
        let table = self.expect_table(val, &base)?;
        self.reject_unknown_keys(table, &base, &["attach", "teardown"])?;
        let attach_val = self.require_field(table, val.span().start, &base, "attach")?;
        let attach = self.parse_argv(attach_val, &child_key(&base, "attach"))?;
        let teardown_val = self.require_field(table, val.span().start, &base, "teardown")?;
        let teardown = self.parse_argv(teardown_val, &child_key(&base, "teardown"))?;
        Ok(DevSurface { attach, teardown })
    }

    fn parse_tubes(
        &self,
        val: &Spanned<DeValue<'_>>,
    ) -> Result<BTreeMap<TubeId, Tube>, ParseError> {
        let base = child_key(&[], "tubes");
        let table = self.expect_table(val, &base)?;
        let mut out = BTreeMap::new();
        for (key, tube_val) in table {
            let name = key.get_ref().as_ref();
            let Some(tube_id) = parse_tube_id(name) else {
                return Err(self.err(
                    ParseErrorKind::UnknownKey,
                    child_key(&base, name),
                    key.span().start,
                ));
            };
            let tube_path = child_key(&base, name);
            let tube_table = self.expect_table(tube_val, &tube_path)?;
            self.reject_unknown_keys(tube_table, &tube_path, &["context"])?;
            let context_val =
                self.require_field(tube_table, tube_val.span().start, &tube_path, "context")?;
            let context_packs =
                self.parse_string_array(context_val, &child_key(&tube_path, "context"))?;
            out.insert(tube_id, Tube { context_packs });
        }
        Ok(out)
    }

    fn parse_inspectors(&self, val: &Spanned<DeValue<'_>>) -> Result<Vec<Inspector>, ParseError> {
        let base = child_key(&[], "inspectors");
        let arr = self.expect_array(val, &base)?;
        let mut seen = BTreeSet::new();
        let mut out = Vec::with_capacity(arr.len());
        for (idx, elem) in arr.iter().enumerate() {
            let elem_path = child_index(&base, idx);
            let table = self.expect_table(elem, &elem_path)?;
            self.reject_unknown_keys(table, &elem_path, &["name", "argv"])?;
            let name = self.parse_unique_name(table, elem.span().start, &elem_path, &mut seen)?;
            let argv_val = self.require_field(table, elem.span().start, &elem_path, "argv")?;
            let argv = self.parse_argv(argv_val, &child_key(&elem_path, "argv"))?;
            out.push(Inspector { name, argv });
        }
        Ok(out)
    }

    fn parse_oracle(
        &self,
        val: &Spanned<DeValue<'_>>,
    ) -> Result<(Vec<String>, Vec<ExitOracle>), ParseError> {
        let base = child_key(&[], "oracle");
        let table = self.expect_table(val, &base)?;
        self.reject_unknown_keys(table, &base, &["protected", "exit"])?;

        let protected = match table.get("protected") {
            Some(v) => self.parse_string_array(v, &child_key(&base, "protected"))?,
            None => Vec::new(),
        };

        let exit_val = self.require_field(table, val.span().start, &base, "exit")?;
        let exit_path = child_key(&base, "exit");
        let exit_arr = self.expect_array(exit_val, &exit_path)?;
        if exit_arr.is_empty() {
            return Err(self.err(
                ParseErrorKind::InvalidValue {
                    reason: ValueRejection::Empty,
                },
                exit_path,
                exit_val.span().start,
            ));
        }

        let mut seen = BTreeSet::new();
        let mut exits = Vec::with_capacity(exit_arr.len());
        for (idx, elem) in exit_arr.iter().enumerate() {
            let elem_path = child_index(&exit_path, idx);
            let elem_table = self.expect_table(elem, &elem_path)?;
            self.reject_unknown_keys(elem_table, &elem_path, &["name", "argv", "artifacts"])?;
            let name =
                self.parse_unique_name(elem_table, elem.span().start, &elem_path, &mut seen)?;
            let argv_val = self.require_field(elem_table, elem.span().start, &elem_path, "argv")?;
            let argv = self.parse_argv(argv_val, &child_key(&elem_path, "argv"))?;
            let artifacts = match elem_table.get("artifacts") {
                Some(v) => self.parse_string_array(v, &child_key(&elem_path, "artifacts"))?,
                None => Vec::new(),
            };
            exits.push(ExitOracle {
                name,
                argv,
                artifacts,
            });
        }

        Ok((protected, exits))
    }

    fn parse_artifacts(&self, val: &Spanned<DeValue<'_>>) -> Result<Artifacts, ParseError> {
        let base = child_key(&[], "artifacts");
        let table = self.expect_table(val, &base)?;
        self.reject_unknown_keys(table, &base, &["dir", "renderers"])?;

        let dir_val = self.require_field(table, val.span().start, &base, "dir")?;
        let dir = self
            .expect_string(dir_val, &child_key(&base, "dir"))?
            .to_owned();

        let renderers = match table.get("renderers") {
            Some(v) => self.parse_renderers(v, &child_key(&base, "renderers"))?,
            None => Vec::new(),
        };

        Ok(Artifacts { dir, renderers })
    }

    fn parse_renderers(
        &self,
        val: &Spanned<DeValue<'_>>,
        base: &[KeySegment],
    ) -> Result<Vec<Renderer>, ParseError> {
        let arr = self.expect_array(val, base)?;
        let mut seen = BTreeSet::new();
        let mut out = Vec::with_capacity(arr.len());

        for (idx, elem) in arr.iter().enumerate() {
            let elem_path = child_index(base, idx);
            let table = self.expect_table(elem, &elem_path)?;
            self.reject_unknown_keys(
                table,
                &elem_path,
                &["name", "kinds", "render", "check", "self_contained"],
            )?;
            let name = self.parse_unique_name(table, elem.span().start, &elem_path, &mut seen)?;
            let kinds_val = self.require_field(table, elem.span().start, &elem_path, "kinds")?;
            let kinds = self.parse_kinds(kinds_val, &child_key(&elem_path, "kinds"))?;
            let render = match table.get("render") {
                Some(v) => Some(self.parse_argv(v, &child_key(&elem_path, "render"))?),
                None => None,
            };
            let check = match table.get("check") {
                Some(v) => Some(self.parse_argv(v, &child_key(&elem_path, "check"))?),
                None => None,
            };
            let self_contained = match table.get("self_contained") {
                Some(v) => self.expect_bool(v, &child_key(&elem_path, "self_contained"))?,
                None => false,
            };
            out.push(Renderer {
                name,
                kinds,
                render,
                check,
                self_contained,
            });
        }

        Ok(out)
    }

    fn parse_kinds(
        &self,
        val: &Spanned<DeValue<'_>>,
        path: &[KeySegment],
    ) -> Result<BTreeSet<ArtifactKind>, ParseError> {
        let arr = self.expect_array(val, path)?;
        if arr.is_empty() {
            return Err(self.err(
                ParseErrorKind::InvalidValue {
                    reason: ValueRejection::Empty,
                },
                path.to_vec(),
                val.span().start,
            ));
        }
        let mut out = BTreeSet::new();
        for (idx, item) in arr.iter().enumerate() {
            let item_path = child_index(path, idx);
            let word = self.expect_string(item, &item_path)?;
            let Some(kind) = parse_artifact_kind(word) else {
                return Err(self.err(
                    ParseErrorKind::InvalidValue {
                        reason: ValueRejection::UnknownVariant,
                    },
                    item_path,
                    item.span().start,
                ));
            };
            if !out.insert(kind) {
                return Err(self.err(
                    ParseErrorKind::InvalidValue {
                        reason: ValueRejection::Duplicate,
                    },
                    item_path,
                    item.span().start,
                ));
            }
        }
        Ok(out)
    }
}
