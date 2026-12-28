# Ghost Pipes

Vendor-agnostic arcane workflow shelf and deterministic `gp` switchboard & CLI imbuer.

## Commands

| Purpose | Command |
| --- | --- |
| Build release | `cargo build --release` |
| Test & lint | `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` |
| Self-hygiene | `cargo run --release -- hygiene` |
| Install local | `rm -f ~/.local/bin/gp && install -m 0755 target/release/gp ~/.local/bin/gp && codesign -f -s - ~/.local/bin/gp` |

## Layout

| Path | Owns |
| --- | --- |
| `baseline/WORKER.md` | Universal worker laws imbued on every task (`<= 28` lines) |
| `skills/<name>/SKILL.md` | Composable workflow skills + `references/*.md` |
| `templates/AGENTS.md` | Starter repo contract (`@AGENTS.md` convention) |
| `crates/gp` | Single-binary `gp` CLI (`skill`, `workflows`, `imbue`, `open`, `stage`, `board`, `close`, `surface`, `trash`, `hygiene`, `doctor`) |
| `UPSTREAM.md` | Pinned upstream provenance and MIT attribution |

## Laws

- **One clean tree (`ΔConcepts <= 0`)**: Extend existing modules instead of spawning parallel files. Keep `crates/gp` compact and test-to-source byte ratio `<= 0.55:1`.
- **Promise-based tests**: Every test guards a named contract against a plausible breaking edit; no happy-path padding or mock theater.
- **Rust craft**: Forbid `unsafe`, zero `unwrap()`/`expect()` in library/CLI error paths, clean `fmt` + `clippy -D warnings`.
- **Hygiene**: `CLAUDE.md` stays `@AGENTS.md`; zero bare `TODO`/`FIXME`, scratch files, private names, or `Co-Authored-By` trailers. Keep state-frame comments per `baseline/WORKER.md`.
- **Local git only**: Never push without explicit instruction; keep repo-local author configured.
