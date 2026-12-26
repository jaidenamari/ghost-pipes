# Ghost Pipes (`gp`)

Ghost Pipes is a vendor- and harness-agnostic workflow shelf paired with a single-binary Rust CLI (`gp`) for deterministic control tubes, role-scoped worker imbuing, collision-safe worktree lanes, and an unforgeable Exit Lock.

## Architecture

![Ghost Pipes v2 architecture](docs/sheets/ghost-pipes.png)

Source sheet: [docs/sheets/ghost-pipes.html](docs/sheets/ghost-pipes.html).

## Six Named Control Tubes (`--tube <name>`)

| Tube | Name | Tier | Skills | Stages |
| --- | --- | --- | --- | --- |
| `00` | `design` | Tier-0 Read-Only | `write-plans` | `intake -> design -> human-gate -> spec` |
| `01` | `discovery` | Tier-0 Read-Only | `write-plans` | `intake -> scout -> verify -> report` |
| `02` | `surgical` | Tier-1 Fast Loop | `root-and-branch` (+ floors) | `intake -> oracle -> build -> verify` |
| `03` | `ui` | Visual Fidelity | `ui-validate, root-and-branch` (+ floors) | `intake -> mock -> human-gate -> oracle -> build -> verify` |
| `04` | `core` | Property & Falsifier Swarms | `write-plans, proptest-praxis, mutation-challenger, root-and-branch` (+ floors) | `intake -> spec -> oracle -> build -> verify -> critic` |
| `05` | `migration` | Schema & Round-Trip | `real-boundary, root-and-branch` (+ floors) | `intake -> generate -> apply -> roundtrip -> sync` |

`recommended_tube` uses monotonic precedence **`core > migration > ui > surgical`**, so adding a riskier path never drops skills. On `--tube core`, pass `--role <author|oracle|builder|critic>` (`spec` aliases `author`) to keep disjoint worker contexts lean.

## Quick Start

```sh
cargo build --release
rm -f ~/.local/bin/gp && install -m 0755 target/release/gp ~/.local/bin/gp && codesign -f -s - ~/.local/bin/gp

# Print self-describing skill guide
gp --skill

# Resolve tubes, roles, and monotonic path floors
gp workflows --for migrations/001.sql web/app.tsx
gp workflows --tube core --role critic --for deploy/api.service --json

# Imbue and exec a harness in-place (preserving foreground TTY)
gp imbue --harness claude --tube core --role builder --for crates/gp/src/main.rs --print-argv
gp imbue --harness omp --tube surgical --task "Close framing edge cases"

# Switchboard lifecycle (also works from inside linked worktrees and bare+worktree repos)
gp open fix-parser --tube surgical --harness claude --goal "Close framing edge cases"
gp stage fix-parser build --role builder --note "parser hardened"
gp board --all
gp close fix-parser --gate "cargo test" --remove-worktree
gp trash list && gp trash empty

# Fast deterministic diff hygiene
gp hygiene --base HEAD~1 --strict-mass
```

## Exit Lock (`gp close`)

`gp close` stamps `tree_sha` (`HEAD^{tree}` on a clean tree) and 4-state `gate_status` (`passed | failed | skipped | unavailable`) into `receipt.json`, re-checking status and `HEAD^{tree}` *after* `--gate` runs. Unless `--force` is passed, it refuses to close if:

1. The worktree has uncommitted, `skip-worktree`, or gate-mutated edits (commit first so `tree_sha` matches what the gate checked; under `--force`, stamps the post-gate working tree and sets `dirty: true`),
2. `gp hygiene` fails (invalid `--base`, missing/mismatched `CLAUDE.md`, bare `TODO`/`FIXME` without `#<digits>` immune to user diff config and pure renames, scratch files `*.bak|*.orig|*.tmp`, or `--strict-mass`),
3. `--gate` was supplied and `gate_status != "passed"` (signal kills record `128 + signal` as `"failed"`; `126`/`127` or spawn errors record `"unavailable"`),
4. A Tier-0 read-only tube (`design` or `discovery`) touched, renamed, or created any non-doc file outside `*.md|html|png|svg`, `docs/**`, `specs/**`, `notes/**`, `research/**`, or
5. The lane is already closed.

`--remove-worktree` moves the worktree into `~/.gp/trash/` (never permanent `rm -rf`; inspect/clear via `gp trash [list|empty]`) *before* writing `receipt.json`, and only when the worktree is unlocked, has zero uncommitted/`skip-worktree` edits, zero non-cache gitignored files (allowing only whole-directory compiler/package caches like `target/`, `node_modules/`, `.cache/` with zero `.env`/key/local/db files inside, plus `.DS_Store`, while listing exact paths that would be lost), and commits are merged (ancestor or squash/rebase tree-equivalent). Pass `--discard-worktree` to explicitly override.

## Asset Resolution

`gp` resolves its shelf (`baseline/`, `skills/`, `templates/`) in order:

1. `$GP_HOME`
2. `~/.local/share/ghost-pipes` (when present)
3. Compile-time repository root

## License

Dual-licensed under MIT (`LICENSE-MIT`) or Apache-2.0 (`LICENSE-APACHE`). See `UPSTREAM.md` for vendored skill provenance and attribution.
