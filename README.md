# Ghost Pipes (`gp`)

Ghost Pipes is a vendor- and harness-agnostic workflow shelf paired with a single-binary Rust CLI (`gp`) for deterministic worker imbuing, worktree lane management, and mechanical diff hygiene.

## Why Ghost Pipes

- **One workflow shelf, any harness:** Compile `baseline/WORKER.md` plus selected `skills/<name>/SKILL.md` into a self-contained `BUNDLE.md` with absolute reference paths, then launch `omp`, `agy`, `claude`, or `codex` in-place via `exec` without wrapper processes or broken TTY ownership.
- **Monotonic care ratchet:** Touched UI or OS/runtime boundary files automatically add `ui-validate` or `real-boundary` on top of explicit workflows unless `--exact` is passed.
- **Zero-theater switchboard:** Open isolated git worktree lanes (`gp open`), inspect live `src`/`test` line deltas across repos (`gp board`), and close lanes with hygiene checks, optional verification gates, JSON receipts, and safe worktree removal (`gp close`).

## Quick Start

```sh
cargo build --release
rm -f ~/.local/bin/gp && install -m 0755 target/release/gp ~/.local/bin/gp && codesign -f -s - ~/.local/bin/gp

# Print self-describing skill guide
gp --skill

# Resolve workflows for touched paths or git diff
gp workflows --for src/site/app.tsx deploy/api.service
gp workflows --diff main

# Imbue and exec a harness in-place (or inspect argv with --print-argv / --json)
gp imbue --harness claude --workflow root-and-branch --for crates/gp/src/main.rs --print-argv
gp imbue --harness omp --workflow proptest-praxis --task "Harden codec parser"

# Manage isolated worktree lanes
gp open fix-parser --workflow root-and-branch --harness claude --goal "Close framing edge cases"
gp board --all
gp close fix-parser --gate "cargo test" --remove-worktree

# Run mechanical repo & diff hygiene (<100ms)
gp hygiene --base HEAD~1 --strict-mass
```

## Workflow Shelf

| Workflow | Scope |
| --- | --- |
| `direct` | Universal `baseline/WORKER.md` laws only |
| `proptest-praxis` | Executable reference models, refinement mappings, stateful property tests |
| `mutation-challenger` | Non-equivalent semantic probes driving suites to mutation adequacy |
| `root-and-branch` | Upslope root-cause tracing and sibling-path defect closure |
| `write-plans` | Cold-executor implementation and investigation plans with causal links |
| `ui-validate` | Isolated headless `--mute-audio` browser verification and layout/flow proofs |
| `real-boundary` | Real PTY, target OS userland, service bind/install, and time-window boundary checks |

## Asset Resolution

`gp` resolves its shelf directory (`baseline/`, `skills/`, `templates/`) in order:

1. `$GP_HOME` environment variable
2. `~/.local/share/ghost-pipes` (when present)
3. Compile-time repository root

To keep installed binaries independent of a working checkout, sync `baseline/`, `skills/`, `templates/`, and `UPSTREAM.md` into `~/.local/share/ghost-pipes/`.

## License

Dual-licensed under MIT (`LICENSE-MIT`) or Apache-2.0 (`LICENSE-APACHE`). See `UPSTREAM.md` for vendored skill provenance and attribution.
