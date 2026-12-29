# Ghost Pipes

Small read-only Rust diff-gate (`gp`), live-read skill shelf, and cross-vendor SwarmBase audit deck.

## Commands

| Purpose | Command |
| --- | --- |
| Build release | `cargo build --release` |
| Test & lint | `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` |
| Install local | `rm -f ~/.local/bin/gp && install -m 0755 target/release/gp ~/.local/bin/gp && codesign -f -s - ~/.local/bin/gp && ~/.local/bin/gp link && ~/.local/bin/gp doctor` |

## Layout

| Path | Owns |
| --- | --- |
| `FIELD-NOTES.md` | Working heuristics distilled from `agent-skills`, `herdr`, `deslop-please`, and production scars |
| `skills/<name>/SKILL.md` | Live-read workflow skills + `references/*.md` (never compiled into `gp`) |
| `swarm/break-and-cut.js` | Three-mode cross-vendor SwarmBase review engine: `self` (3x Break-It + 2x Subtractive Scalpel), `peer` (bug-only teammate review), `claims` (inbound comment verification) |
| `crates/gp` | Read-only Rust diff-gate and skill linker (`gp gate`, `gp link`, `gp doctor`) |
| `UPSTREAM.md` | Pinned upstream provenance and MIT attribution |

## Craft

- **Keep `crates/gp` small enough to read over tea**: zero `include_str!` embedded prompts, zero `.gp` shadow state directories, zero agent-CLI wrappers, and zero destructive git mutations.
- **Rust quality**: `unsafe_code = "forbid"`, no `unwrap()` / `expect()` in non-test paths, clean `cargo fmt` + `clippy::pedantic` + `deslop-please`.
- **Hygiene**: `CLAUDE.md` stays `@AGENTS.md`; no bare `TODO`/`FIXME`, private names, or `Co-Authored-By` trailers.
