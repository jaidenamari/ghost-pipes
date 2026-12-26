# Ghost Pipes (`gp`)

Ghost Pipes is a vendor- and harness-agnostic workflow shelf paired with a single-binary Rust CLI (`gp`) for deterministic control tubes, role-scoped worker imbuing, worktree lane tracking, and an unforgeable Exit Lock.

## Architecture

![Ghost Pipes v2 architecture](docs/sheets/ghost-pipes.png)

Source sheet: [docs/sheets/ghost-pipes.html](docs/sheets/ghost-pipes.html).

## Six Named Control Tubes (`--tube <name>`)

| Tube | Name | Tier | Skills | Stages |
| --- | --- | --- | --- | --- |
| `00` | `design` | Tier-0 Read-Only | `write-plans` | `intake -> design -> human-gate -> spec` |
| `01` | `discovery` | Tier-0 Read-Only | `write-plans` | `intake -> scout -> verify -> report` |
| `02` | `surgical` | Tier-1 Fast Loop | `root-and-branch` (+ floors) | `intake -> oracle -> build -> verify` |
| `03` | `ui` | Visual Fidelity | `ui-validate` (+ floors) | `intake -> mock -> human-gate -> oracle -> build -> verify` |
| `04` | `core` | Property & Falsifier Swarms | `write-plans, proptest-praxis, mutation-challenger, root-and-branch` (+ floors) | `intake -> spec -> oracle -> build -> verify -> critic` |
| `05` | `migration` | Schema & Round-Trip | `real-boundary, root-and-branch` (+ floors) | `intake -> generate -> apply -> roundtrip -> sync` |

On `--tube core`, pass `--role <author|oracle|builder|critic>` (`spec` aliases `author`) to keep disjoint worker contexts lean (`author` -> `write-plans`; `oracle` -> `proptest-praxis`; `builder` -> `proptest-praxis,root-and-branch` + floors; `critic` -> `mutation-challenger` + floors).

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

# Switchboard lifecycle with stage stamps and Exit Lock
gp open fix-parser --tube surgical --harness claude --goal "Close framing edge cases"
gp stage fix-parser build --role builder --note "parser hardened"
gp board --all
gp close fix-parser --gate "cargo test" --remove-worktree

# Fast mechanical diff hygiene (<100ms)
gp hygiene --base HEAD~1 --strict-mass
```

## Exit Lock (`gp close`)

`gp close` stamps `HEAD^{tree}` (`tree_sha`) and 4-state `gate_status` (`passed | failed | skipped | unavailable`) into `receipt.json`. Unless `--force` is passed, it refuses to close if:

1. `gp hygiene` fails (contract drift, bare `TODO`/`FIXME`, changelog narration comments, test sleep-polls, scratch files),
2. `--gate` was supplied and `gate_status != "passed"`,
3. A Tier-0 read-only tube (`design` or `discovery`) modified any non-doc file outside `*.md|html|png|svg`, `docs/**`, `specs/**`, `notes/**`, `research/**`, or
4. `--remove-worktree` is passed on a dirty or unmerged worktree.

## Asset Resolution

`gp` resolves its shelf (`baseline/`, `skills/`, `templates/`) in order:

1. `$GP_HOME`
2. `~/.local/share/ghost-pipes` (when present)
3. Compile-time repository root

## License

Dual-licensed under MIT (`LICENSE-MIT`) or Apache-2.0 (`LICENSE-APACHE`). See `UPSTREAM.md` for vendored skill provenance and attribution.
