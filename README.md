# Ghost Pipes (`gp`)

Ghost Pipes is a single-binary Rust CLI and vendor-agnostic workflow shelf that compiles task-scoped agent instructions for `claude`, `codex`, `omp`, and `agy` with zero ambient skill leakage. It tracks feature lanes (in-place or in isolated git worktrees) and seals completed work behind a deterministic diff-hygiene and post-gate Exit Lock.

![Ghost Pipes architecture sheet](docs/sheets/ghost-pipes.png)

## Install (1 command)

```sh
cargo install --git https://github.com/jaidenamari/ghost-pipes gp && gp doctor
# Or from a local checkout:
cargo install --path crates/gp && gp doctor
```

All baseline rules and skills are embedded in the `gp` binary and auto-materialized on first run to `$XDG_DATA_HOME/ghost-pipes/assets/<version>-<hash>/` (or `~/.local/share/ghost-pipes/assets/<version>-<hash>/`), so every harness receives real on-disk `SKILL.md` and `references/*.md` paths with no separate setup. Set `GP_HOME` or place files under `~/.local/share/ghost-pipes/` to override.

## Quick Start: In-Place Branch Pilot (Monorepos with `node_modules` / `.env`)

Use `--in-place` when staying in a warm checkout that already has `node_modules`, build caches, or gitignored `.env` files:

```sh
# 1. Start tracking your current feature branch checkout
gp open my-task --in-place --tube surgical --goal "Fix billing edge case"

# 2. Launch your preferred harness imbued with the right tube + path-floor skills
gp imbue --harness claude --tube surgical --for api/src/billing.ts --task "Fix billing edge case"
# Also works with: --harness codex | --harness omp | --harness agy

# 3. Record stage checkpoints and verify diff hygiene anytime
gp stage my-task build --role builder --note "edge case fixed"
gp hygiene --base HEAD~1

# 4. Seal the lane behind Exit Lock (checks hygiene, post-gate tree cleanliness, and gate exit)
gp close my-task --in-place --gate "npm test"
```

## Quick Start: Isolated Worktree Lane

Use worktree lanes (the default, without `--in-place`) for clean parallel tasks or repos where lightweight checkouts build quickly:

```sh
gp open fix-parser --tube core --role builder --harness claude --goal "Harden frame decoder"
gp board --all
gp close fix-parser --gate "cargo test" --remove-worktree
```

### Stacked lanes and one-window review

`--base <ref>` starts a new lane branch at a parent branch or commit instead of `HEAD`. Hygiene, diff counts, and the release valve then cover only the lane's own commits. The base must stay an ancestor of the lane, so after rebasing one, re-run `gp open` with the new `--base` and `--force`.

`gp surface`, or `gp close --surface`, brings a closed lane into the primary working tree for review in an IDE commit window:

```sh
gp open parser-errors --base gp/fix-parser --tube surgical
gp close parser-errors --gate "cargo test" --surface --remove-worktree
```

The primary working tree is now on `gp/parser-errors` at the base commit. Every modified, added, and deleted file is an unstaged change. The verified commit and its message stay at `refs/gp/verified/parser-errors`, recorded under `surfaced` in `lane.json`; to restore the branch to it, run `git reset --hard refs/gp/verified/parser-errors`, which discards any review edits.

Surfacing checks everything before it changes anything, and a checkout that still fails puts both worktrees back. It refuses if:

- the primary or lane working tree has uncommitted or untracked files, or an ignored file sits where the lane adds one;
- the branch has moved, left its base, or is already surfaced;
- a locked, missing, or unrelated worktree has the branch checked out;
- the lane changes a submodule, whose commit an unstaged diff cannot hold.

Open lanes, failed gates, and receipts closed dirty or with failed hygiene need `gp surface --force`.

> **Tip for worktrees with `.env` files:** copy or symlink your local `.env` into the new worktree (`~/.gp/worktrees/<repo>/<lane>`); `gp close --remove-worktree` refuses to remove a worktree that still contains `.env`, `.key`, `.pem`, `.db`, or other non-cache gitignored files.

## Six Control Tubes & Roles

| Tube | Name | Tier | Skills | Stages |
| --- | --- | --- | --- | --- |
| `00` | `design` | Tier-0 Read-Only | `write-plans` | `intake -> design -> human-gate -> spec` |
| `01` | `discovery` | Tier-0 Read-Only | `write-plans` | `intake -> scout -> verify -> report` |
| `02` | `surgical` | Tier-1 Fast Loop | `direct` (+ floors) | `intake -> oracle -> build -> verify` |
| `03` | `ui` | Visual Fidelity | `ui-validate` (+ floors) | `intake -> mock -> human-gate -> oracle -> build -> verify` |
| `04` | `core` | Property & Falsifier Swarms | `write-plans, proptest-praxis, mutation-challenger, root-and-branch` (+ floors) | `intake -> spec -> oracle -> build -> verify -> critic` |
| `05` | `migration` | Schema & Round-Trip | `real-boundary, root-and-branch` (+ floors) | `intake -> generate -> apply -> roundtrip -> sync` |

- **`direct`:** the universal worker laws in `baseline/WORKER.md` alone, with no extra skill.
- **Migration round trip:** `migration` lanes close only after a live `up -> down -> up` on a disposable database of the target engine, with identical columns, constraints, indexes, and data invariants. The tube writes this rule into every bundle.
- **Monotonic path floors (`--for <paths>` / `--diff <rev>`):** `recommended_tube` follows `core > migration > ui > surgical`, adding `ui-validate` for UI files and `real-boundary` for migrations, services, Dockerfiles, CI pipelines, and PTY code (bypass with `--exact`). CI pipeline files (`.github/workflows/`, `.gitlab-ci.yml`, `Jenkinsfile`, `.circleci/`, and similar) always resolve to `core`.
- **Disjoint roles on `--tube core`:** pass `--role <author|oracle|builder|critic>` (`spec` aliases `author`) so each worker receives only its lane skills (`author`: `write-plans`, `oracle`: `proptest-praxis`, `builder`: `proptest-praxis, root-and-branch`, `critic`: `mutation-challenger`).
- **Opt-in audits (`--workflow security-audit`, `--workflow perf-audit`):** refutation-first checklists where every finding carries a reproduction or a measurement. No tube or path floor adds them; name them explicitly, for example `gp open api-audit --tube discovery --workflow security-audit`.

## Exit Lock & `gp trash` Safety Net

`gp close` stamps `tree_sha` (`HEAD^{tree}` when clean) and 4-state `gate_status` (`passed | failed | skipped | unavailable`) into `receipt.json`, re-verifying status and `HEAD^{tree}` *after* `--gate` runs. Without `--force`, it refuses uncommitted/`skip-worktree`/gate-mutated edits, failed `gp hygiene` (bare `TODO`/`FIXME`, scratch `*.bak|orig|tmp`, invalid `--base`, or non-gitignored `CLAUDE.md != @AGENTS.md`), failed gates, non-doc edits on Tier-0 read-only tubes (`design`/`discovery`), or re-closing.

`--remove-worktree` never runs permanent `rm -rf`: it moves the worktree to `~/.gp/trash/` only after verifying it is unlocked, clean (zero uncommitted or `skip-worktree` edits), merged (ancestor or squash/rebase tree-equivalent), and free of non-cache gitignored files (allowing only regenerable caches like `target/` or `node_modules/` with zero `.env`/key/local/db files inside, listing exact blocking paths otherwise). `--discard-worktree` waives these checks except the lock. Inspect or purge trashed worktrees anytime:

```sh
gp trash list
gp trash empty
```

### Release valve

Workers commit in their lane and never push. `gp close` tells the orchestrator what may happen next by stamping two fields into `receipt.json`, also shown by `gp close` and `gp board --all`:

- `effective_tube`: the declared tube, raised to whatever the diff touches (`core > migration > ui > surgical`) and never lowered.
- `release_valve`:

| `release_valve` | When | Orchestrator action |
| --- | --- | --- |
| `auto-pr` | Gate passed, `effective_tube` is `surgical`, at most 8 files and 250 changed lines, no binary files | After an independent critic pass, push and open or update the PR |
| `human-review` | Gate passed, but the tube is `ui`, `core`, or `migration`, the diff is over either limit, or it changes a binary file | Open a draft or stacked PR for a person to review |
| `read-only` | `design` or `discovery` lane that touched only docs; a gate is optional | Nothing to release |
| `hold` | Dirty or gate-modified tree, failed hygiene, code edits on a read-only tube, or no passing `--gate` | Do not push |

The verdict covers exactly `base_sha..head_sha`. Commits that were on the branch before `gp open` are not judged, so open the PR against `base_sha`'s branch. The board drops the verdict once `HEAD` moves past the receipt.

## Architecture & Reference

Run `gp --skill` for the full command reference, or view the [architecture sheet](docs/sheets/ghost-pipes.html) ([PNG](docs/sheets/ghost-pipes.png)).

## License

Dual-licensed under MIT (`LICENSE-MIT`) or Apache-2.0 (`LICENSE-APACHE`). See `UPSTREAM.md` for vendored skill provenance and attribution.
