mod deslop;
mod gate;
mod shelf;

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};

pub use gate::run_gate;
pub use shelf::{run_doctor, run_link};

#[derive(Debug, Parser)]
#[command(
    name = "gp",
    version,
    about = "Read-only diff gate and skill shelf linker"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Check a git worktree against role-lane, micro-file, blast-radius, and deslop-please fences.
    Gate(GateArgs),
    /// Symlink live skills/* into ~/.omp/agent/skills, ~/.claude/skills, and ~/.codex/skills.
    Link(LinkArgs),
    /// Verify git, deslop-please, and skill symlink health.
    Doctor(DoctorArgs),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Full,
    Builder,
    Oracle,
}

#[derive(Debug, Clone, Args)]
pub struct GateArgs {
    #[arg(long, value_enum, default_value_t = Role::Full)]
    pub role: Role,
    #[arg(long, default_value = "HEAD")]
    pub base: String,
    #[arg(long, default_value = ".")]
    pub cwd: PathBuf,
    #[arg(long, default_value_t = 25)]
    pub max_files: usize,
    #[arg(long, default_value_t = 1000)]
    pub max_lines: usize,
    #[arg(long, default_value_t = 15)]
    pub min_code_lines: usize,
    #[arg(long)]
    pub allow_micro: bool,
    #[arg(long)]
    pub skip_deslop: bool,
    #[arg(long)]
    pub deslop_bin: Option<PathBuf>,
    #[arg(long)]
    pub cmd: Option<String>,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViolationKind {
    RoleFence,
    MicroFile,
    MaxFiles,
    MaxLines,
    DeslopRegression,
    CommandFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Violation {
    pub kind: ViolationKind,
    pub path: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateReport {
    pub ok: bool,
    pub role: Role,
    pub base: String,
    pub base_sha: String,
    pub changed_files: usize,
    pub added_lines: usize,
    pub deleted_lines: usize,
    pub deslop_status: String,
    pub cmd_exit: Option<i32>,
    pub violations: Vec<Violation>,
}

#[derive(Debug, Clone, Args)]
pub struct LinkArgs {
    #[arg(long)]
    pub skills_dir: Option<PathBuf>,
    #[arg(long)]
    pub home: Option<PathBuf>,
    #[arg(long)]
    pub force: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkReport {
    pub ok: bool,
    pub skills_dir: String,
    pub skills: Vec<String>,
    pub targets: Vec<String>,
    pub linked: usize,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Args)]
pub struct DoctorArgs {
    #[arg(long)]
    pub skills_dir: Option<PathBuf>,
    #[arg(long)]
    pub home: Option<PathBuf>,
    #[arg(long)]
    pub deslop_bin: Option<PathBuf>,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorCheck {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorReport {
    pub ok: bool,
    pub checks: Vec<DoctorCheck>,
}

#[must_use]
pub fn is_test_path(rel_path: &str) -> bool {
    // A leading `./` or `/` only adds `.` or empty segments, which match nothing below.
    let path = rel_path.replace('\\', "/").to_ascii_lowercase();
    let (dirs, file) = path.rsplit_once('/').unwrap_or(("", &path));
    let is_test_dir = |dir| {
        matches!(
            dir,
            "test" | "tests" | "__tests__" | "e2e" | "spec" | "specs"
        ) || matches!(dir, "benches" | "fixtures" | "test-utils" | "testing")
    };
    let (stem, ext) = file.rsplit_once('.').unwrap_or((file, ""));
    dirs.split('/').any(is_test_dir)
        || matches!(file, "test.rs" | "tests.rs")
        || (stem.ends_with("_test") && matches!(ext, "rs" | "go" | "py"))
        || (stem.ends_with("_tests") && ext == "rs")
        || (stem.starts_with("test_") && ext == "py")
        || file.contains(".test.")
        || file.contains(".spec.")
}

/// Count lines holding at least one non-whitespace character outside comments.
#[must_use]
pub fn count_substantive_code_lines(ext: &str, content: &str) -> usize {
    let ext = ext.strip_prefix('.').unwrap_or(ext).to_ascii_lowercase();
    match ext.as_str() {
        "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "go" | "java" | "kt" | "swift"
        | "c" | "cc" | "cpp" | "py" => {}
        _ => return 0,
    }
    let (mut lines, mut line_has_code, mut rest) = (0, false, content);
    while !rest.is_empty() {
        let (len, is_code) = next_token(&ext, rest);
        let (token, tail) = rest.split_at(len);
        for (index, piece) in token.split('\n').enumerate() {
            if index > 0 {
                lines += usize::from(line_has_code);
                line_has_code = false;
            }
            line_has_code |= is_code && !piece.trim().is_empty();
        }
        rest = tail;
    }
    lines + usize::from(line_has_code)
}

/// Byte length of the comment, string, or single char opening `rest`, and whether it is code.
fn next_token(ext: &str, rest: &str) -> (usize, bool) {
    let python = ext == "py";
    if rest.starts_with(if python { "#" } else { "//" }) {
        return (rest.find('\n').unwrap_or(rest.len()), false);
    }
    if !python && rest.starts_with("/*") {
        return (
            rest[2..].find("*/").map_or(rest.len(), |end| end + 4),
            false,
        );
    }
    let quotes: &[&str] = if python {
        &["\"\"\"", "'''", "\"", "'"]
    } else {
        &["\"", "`", "'"]
    };
    let len = match quotes.iter().find(|quote| rest.starts_with(**quote)) {
        Some(&"'") if ext == "rs" => rust_quote_len(rest),
        Some(quote) => string_len(
            rest,
            quote,
            if python {
                quote.len() == 3
            } else {
                *quote != "'"
            },
        ),
        None => char_len(rest),
    };
    (len, true)
}

fn char_len(rest: &str) -> usize {
    rest.chars().next().map_or(0, char::len_utf8)
}

/// An unclosed string runs to the end of its line, or of the input if `multiline`.
fn string_len(rest: &str, quote: &str, multiline: bool) -> usize {
    let mut len = quote.len();
    while len < rest.len() && (multiline || !rest[len..].starts_with('\n')) {
        if rest[len..].starts_with(quote) {
            return len + quote.len();
        }
        let escape = usize::from(rest[len..].starts_with('\\'));
        len += escape + char_len(&rest[len + escape..]);
    }
    len
}

/// Length of a char literal, or 1 when the quote merely starts a lifetime or label.
fn rust_quote_len(rest: &str) -> usize {
    let mut body = rest.char_indices().skip(1).take_while(|(_, c)| *c != '\n');
    let close = match body.next() {
        Some((_, '\\')) => body.skip(1).find(|(_, c)| *c == '\''),
        Some((_, c)) if c != '\'' => body.next().filter(|(_, c)| *c == '\''),
        _ => None,
    };
    close
        .filter(|(end, _)| *end < 12)
        .map_or(1, |(end, _)| end + 1)
}
