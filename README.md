![Ghost pipes, small white flowers with bowed heads, glowing in the dark among dead leaves](docs/headers/family.jpg)

# Ghost Pipes

A small Rust diff-gate (`gp`), live-read skill shelf, and cross-vendor SwarmBase deck for running coding agents without letting them grade their own homework, scatter single-type micro-files, or pull you into maintaining a giant CLI switchboard.

Most agent harnesses fail at the wrong end of the pipe: they wrap the agent CLI in a thick orchestrator, stuff 60 KB of markdown instructions into token zero, and trust the same model that wrote `src/` to write and judge `tests/`. Frontier models have strong gravity toward defensive wrapper classes, tiny pass-through files, and never deleting dead prototype code. Lecturing them at token zero wears off long before the branch is done.

Ghost Pipes stays out of agent wrapping and shadow state directories altogether. You run the CLI agents you already use (`omp`, `agy`, `claude`, `codex`) directly in standard `git worktree`s, keep skills and review scripts as plain editable files on disk (never compiled into the binary with `include_str!`), and let a tiny read-only Rust binary (`gp`) check the diff at the exit muzzle.

Read **[FIELD-NOTES.md](FIELD-NOTES.md)** for the working heuristics behind this setup—patch-blind oracles, executable reference models over wrapper theater, `Spike -> Forge` cadence, and two-barrel review.

## Install

```sh
cargo install --path crates/gp && gp link && gp doctor
```

`gp link` symlinks `skills/*` directly from your checkout into `~/.omp/agent/skills`, `~/.claude/skills`, and `~/.codex/skills` (leaving `~/.gemini/config/` untouched so persistent `agy acp` sessions keep clean KV caches; pass `--add-dir <path-to-ghost-pipes>/skills` when launching ephemeral `agy` workers). Edit any skill or SwarmBase script in place—there is nothing to recompile.

## How a slice runs

Start both sides from `<base>` plus the brief across different model families so the Oracle writes expected laws before seeing the Builder's patch:

```sh
# 1. Patch-Blind Oracle in a worktree off <base> (tests/ only — loads proptest-praxis + mutation-challenger)
gp gate --role oracle --base main --cwd ~/.herdr/worktrees/my-repo/fix-race-oracle

# 2. Builder in a worktree off <base> (src/ only — zero test files touched)
gp gate --role builder --base main --cwd ~/.herdr/worktrees/my-repo/fix-race

# 3. Bring tests/ and src/ together at the exit gate (lane check, micro-file & diff size check, deslop-please delta, native tests)
gp gate --role full --base main --cmd "cargo test" --cwd ~/.herdr/worktrees/my-repo/fix-race
```

For larger diffs or spikes graduating to permanent code (`Spike -> Forge`), run **`swarm/break-and-cut.js`** on SwarmBase to pair a 3x cross-vendor bug-refutation pass with a 2x Subtractive Scalpel that hunts dead scaffolding, pass-through wrappers, and redundant test ceremony.

## What lives here

- **`FIELD-NOTES.md`** — Craft notes and heuristics distilled from Inanna Malick's `agent-skills`, Astra's `herdr` / `deslop-please`, and real-world agent wrecks.
- **`crates/gp/`** — Small read-only Rust diff-gate and skill linker (`gp gate`, `gp link`, `gp doctor`).
- **`skills/`** — Live-read skill shelf (`proptest-praxis`, `mutation-challenger`, `proptest-campaign`, `root-and-branch`, `write-plans`, `write-agent-prompts`, `write-reports`, `ui-validate`, `real-boundary`, `security-audit`, `perf-audit`).
- **`swarm/break-and-cut.js`** — Two-barrel cross-vendor SwarmBase audit (3x Break-It + 2x Subtractive Scalpel).
- **`UPSTREAM.md`** — Provenance and MIT license attribution for vendored `inanna-malick/agent-skills`.

## License

Dual-licensed under MIT and Apache 2.0. Vendored skills under `skills/` carry their upstream MIT license as documented in `UPSTREAM.md`.
