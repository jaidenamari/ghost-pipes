![Ghost pipes, small white flowers with bowed heads, glowing in the dark among dead leaves](docs/headers/family.jpg)

# Ghost Pipes

A small Rust switchboard (`gp`) for running coding agents without letting them grade their own homework or trample your open editor.

Most agent setups drift toward one huge `CLAUDE.md` that dumps database, browser, and architecture rules into a ten-line fix, then takes the agent's word that the tests passed. Ghost Pipes routes each task through one of six pipes, hands the CLI agent you already use (`claude`, `codex`, `omp`, or `agy`) only the rules that fit the files it touches, runs your real test command outside the agent when it finishes, and drops the standing files back into your main checkout for review.

Everything is compiled into one binary: no background daemon, no config file to adopt, and no global dotfile soup.

![Ghost Pipes architecture sheet](docs/sheets/ghost-pipes.png)

## Install

```sh
cargo install --git https://github.com/jaidenamari/ghost-pipes gp && gp doctor
```

From a local clone, run `cargo install --path crates/gp && gp doctor`.

## A normal run

```sh
# 1. Open an isolated worktree lane so your main editor stays untouched
gp open fix-billing --tube core --goal "Close concurrent delete race"

# 2. Build with one agent, then challenge the diff with a separate critic
gp imbue --harness claude --tube core --role builder --cwd ~/.gp/worktrees/<repo>/fix-billing --task "Close concurrent delete race"
gp imbue --harness codex  --tube core --role critic  --cwd ~/.gp/worktrees/<repo>/fix-billing --task "Try to break the fix"

# 3. Run your real test suite and drop every changed file back into your main checkout
gp close fix-billing --gate "npm test" --surface --remove-worktree
```

After `gp close --surface`, your primary checkout sits on the lane branch with every modified, added, and deleted file unstaged in your IDE's commit window—one flat review instead of a stack of agent commits. The verified commit stays saved at `refs/gp/verified/fix-billing` until you commit your own.

If you are working in a heavy monorepo and want to stay in your warm checkout, pass `--in-place` to `gp open` and `gp close`. If you are stacking one feature branch on top of another, pass `--base <branch>` so diff checks only judge the new work.

## The six pipes

| Pipe | What it is for | What the agent gets |
| --- | --- | --- |
| `design` | Architecture notes and drawings; refuses code edits | Plan structure (`write-plans`) |
| `discovery` | Read-only scouting and bug hunts; refuses code edits | Plan structure (`write-plans`) |
| `surgical` | Small, well-scoped fixes where speed matters | Universal worker laws only |
| `ui` | Pages, styles, and layouts | Live headless browser layout checks (`ui-validate`) |
| `core` | Domain logic, parsers, concurrency, and state machines | Plans, property models, mutation probes, and sibling bug sweeps |
| `migration` | Schema changes and data backfills | Real database checks (`real-boundary`), sibling sweeps, and a required live `up -> down -> up` round-trip |

- **Automatic escalation:** if an agent in a lighter pipe edits UI, migrations, services, or CI workflows, Ghost Pipes raises the bar automatically to match what was touched.
- **Disjoint roles:** on `core`, `--role` (`author`, `oracle`, `builder`, `critic`) splits responsibilities so the critic only receives falsification rules and never inherits the builder's blind spots.
- **Opt-in audits:** `--workflow security-audit` and `--workflow perf-audit` stay off unless requested, and require a live reproduction or measurement for every finding.

## What `gp close` checks

- **Tests after the last edit:** runs your `--gate` command out-of-band and checks the git tree hash afterward, so a last-second edit cannot slip past a green run.
- **Diff hygiene:** rejects bare `TODO` or `FIXME` markers, `.bak`/`.orig`/`.tmp` scratch files, code edits on read-only pipes, and runaway test bloat.
- **Safe worktree cleanup:** `--remove-worktree` moves the worktree to `~/.gp/trash` instead of deleting it, and refuses if a local `.env`, key, or database file is still inside.
- **Release signal:** marks each closed lane as `auto-pr` (small clean surgical fix), `human-review` (larger diff, binary file, or `ui`/`core`/`migration` work), `read-only`, or `hold`.

## Reference & license

Run `gp --help` for commands and `gp --skill` for the full reference.

Dual-licensed under MIT (`LICENSE-MIT`) or Apache-2.0 (`LICENSE-APACHE`). See `UPSTREAM.md` for skill provenance and attribution.
