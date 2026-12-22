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
//! - Every other string is taken as written, the empty string included. Path strings are
//!   not resolved here; that is [`crate::paths::resolve_contained_path`].
//! - Any TOML spelling of the same data is the same cartridge: dotted keys, inline
//!   tables, literal strings, multi-line arrays, comments.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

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
        let _ = f;
        todo!("M1 builder")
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
    let _ = input;
    todo!("M1 builder")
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
    let _ = input;
    todo!("M1 builder")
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
    let _ = cartridge;
    todo!("M1 builder")
}
