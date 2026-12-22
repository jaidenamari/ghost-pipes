# Ghost Pipes

`gp` is a standalone CLI spine for multi-agent engineering loops. It routes a ticket into one control tube, cages the agents inside a kernel-enforced envelope, isolates the worktree and its live dev-surface, and lets a PR out only when oracle receipts match `HEAD`.

> **Status: specified, not built.** The Cargo workspace compiles and the oracles of slices `M1.1` to `M1.3` are committed. Every implementation body is still a `todo!`, so `cargo test` is red until those slices are built. The architecture below is what the roadmap builds; the slices are in [docs/ROADMAP.md](docs/ROADMAP.md).

[![Ghost Pipes architecture sheet](docs/sheets/ghost-pipes.png)](docs/sheets/ghost-pipes.html)

Full size: [`docs/sheets/ghost-pipes.png`](docs/sheets/ghost-pipes.png) · one-file copy: [`docs/sheets/ghost-pipes.bundle.html`](docs/sheets/ghost-pipes.bundle.html)

## The four ideas

1. **Standalone spine + repo cartridge.** `gp` is one project-agnostic Rust binary. A repo plugs in with one thin `cartridge.toml`. No terminal multiplexer or GUI is baked in: `gp` behaves identically under a human in a terminal (`claude`, `omp`, `codex`, `agy`) or a persistent orchestrator over any PTY supervisor (`herdr-core`, `tmux`, CI), and reports through native `OSC 7501` status.
2. **OS boundary envelopes, not command micromanagement.** Command-flag allowlists fail: an agent denied one tool rebuilds it from 10,000 `curl` calls, and embedded coreutils never consult a `PATH` shim. `gp` instead compiles a kernel envelope (`sandbox-exec` Seatbelt on macOS, Landlock + `bwrap` on Linux): full compiler, browser/WebGL and batch-CLI freedom inside, hard walls outside.
3. **Split-role exit oracles.** Three disjoint contexts: one writes the oracle, one builds against it while it is sealed read-only, and a blind critic from another model family validates. No context grades its own work.
4. **Receipts, not claims.** `gp` runs the exit oracle itself and records a receipt bound to the git tree SHA. `skipped` and `unavailable` are not `passed`. The PR exit stays locked until the receipts match `HEAD`.

## Three layers

| Layer | Where | Holds |
|---|---|---|
| Spine | the `gp` binary, shared across projects | switchboard, OS sandbox, worktree + dev-surface lifecycle, split-role oracle ledger |
| Repo cartridge | `cartridge.toml`, committed per repo | worktree links, `dev_surface` mount/proxy hook, tube context packs, read-only batch inspector CLIs, protected oracle paths, exit-oracle argv; optionally an `[artifacts]` design kit |
| Compounding repo memory | `investigations/` `analysis/` `specs/` `.chainlink/` | what runs wrote, read at the next intake |

## Envelope tiers

| Tier | Writes | Kernel-denied | Used for |
|---|---|---|---|
| 0 Read-Only Lens | none | every write path | investigation, data audits, spec drafting, with scoped read-only batch inspectors |
| 1 Sibling Worktree + Ephemeral Dev-Surface | `worktrees/<branch>` only | main checkout, sibling repos, `.git/hooks`, dotfiles | parallel API, bugfix and UI loops; the cartridge `dev_surface` makes live browser and API validators hit the worktree, not the main checkout |
| 2 Isolated Stack / Ephemeral VM | its own stack | everything shared | migrations, parallel E2E and fuzzing on a cloned template DB with isolated containers and ports |

**Phase-locked oracle seal.** During the Build step, test suites, property generators and `cartridge.toml` are `0444` and Seatbelt deny-write. A builder cannot weaken a test to pass.

## Design pipe + five tubes

While a ticket's shape is still open it goes through `00 Design & Spec` first: a human + agent design dialogue that ends in a human-approved visual artifact (sequence diagram, architecture sheet, flow chart or UI mock) and a buildable spec. No code or oracle tube runs before that approval. The ticket then rides exactly one of the five tubes.

| Tube | Tier | Exit oracle |
|---|---|---|
| 00 Design & Spec | 0 | human-approved visual artifact + buildable spec, 0 code edits |
| 01 Discovery | 0 | evidence report + buildable spec, 0 code edits |
| 02 Surgical | 1 | hygiene gate + the sealed repro probe no longer reproduces |
| 03 UI & Visual Fidelity | 1 | human-approved mock + blind DOM / screenshot fidelity measurement at 1920x1080 |
| 04 Feature & Property Swarms | 1–2 | property swarm against a reference model + blind cross-family diff attack |
| 05 Schema & Round-Trip Migration | 2 | revert → re-apply leaves every invariant intact |

**Pluggable design kit.** The artifact is drawn with whatever the cartridge's optional `[artifacts]` section declares: a custom HTML/CSS sheet renderer (this repo's own is [`docs/sheets/`](docs/sheets/SPEC.md)), sequence and flow diagrams via Mermaid, D2 or SVG, UI mocks, or self-contained files compatible with Claude Artifacts. Each renderer is an argv `gp` runs. A project keeps one consistent set of design artifacts without being locked to one renderer.

## Three disjoint contexts

| Context | Writes | Never |
|---|---|---|
| Oracle / Spec Author | executable reference models, stateful `proptest` / `fast-check` scenario generators, Given/When/Then browser probes | writes the implementation |
| Caged Builder | the implementation, against the sealed oracle | edits the oracle; its prose claims of done carry zero weight |
| Blind Cross-Family Critic & Validator | live DOM / screenshot fidelity measurement, diff attack, invariant checks | shares the builder's model family or context |

## Receipts and exit

An oracle receipt records `argv`, the git tree SHA, the exit code, the status (`passed`, `failed`, `skipped` or `unavailable`) and artifact hashes such as 1920x1080 screenshot PNGs or proptest seeds. When every required oracle has a `passed` receipt for the tree at `HEAD`, the exit manifold opens:

1. Atomic commit slices
2. Contract PR + visual / oracle receipts
3. Post-PR review zeroing
4. Safe worktree & dev-surface reap, then durable findings graduate into repo memory

## A cartridge, sketched

Draft shape only. The strict parser of slice `M1.2` is the source of truth and will reject anything it does not know.

```toml
schema = 1

[worktree]
links = [".env.local", "node_modules"]            # shared into a fresh worktree

[dev_surface]
attach   = ["scripts/dev-surface", "attach"]      # gp passes the worktree path
teardown = ["scripts/dev-surface", "teardown"]

[tubes.surgical]
context = ["docs/architecture.md"]                # what the tube reads first

[[inspectors]]                                    # Tier 0, read-only
name = "logs"
argv = ["scripts/logs-ro"]

[oracle]
protected = ["tests/**", "proptest-regressions/**"]   # sealed during Build

[[oracle.exit]]
name = "hygiene"
argv = ["cargo", "test", "--locked"]
artifacts = ["proptest-regressions/**"]

[artifacts]                                       # optional: the project's design / spec kit
dir = "docs/design"                               # approved artifacts live here

[[artifacts.renderers]]                           # a custom HTML/CSS sheet renderer
name   = "sheet"
kinds  = ["architecture"]
render = ["node", "docs/sheets/bundle.mjs"]       # gp runs the argv; no renderer is baked in
check  = ["node", "docs/sheets/shot.mjs"]         # must exit 0 before the human gate
self_contained = true                             # one file, attachable anywhere

[[artifacts.renderers]]                           # diagrams as text
name   = "mermaid"
kinds  = ["sequence", "flow"]
render = ["mmdc", "--input"]
```

## Roadmap

36 slices in 5 milestones. Each slice names its exact invariant or property-test oracle; see [docs/ROADMAP.md](docs/ROADMAP.md).

| Milestone | Slices | Scope |
|---|---|---|
| M1 Cartridge Schema & OS Sandbox Envelope | 8 | strict `cartridge.toml` parser, Seatbelt profile compiler, Landlock + `bwrap` backend, 17-path escape suite, oracle-seal tests |
| M2 Worktree & Ephemeral Dev-Surface Manager | 6 | safe worktree bootstrap, `dev_surface` attach/teardown lease, dirty/unpushed reap guard |
| M3 Unbribable Oracle Runner & Receipt Ledger | 7 | out-of-band gate execution, tree-SHA binding, 4-valued status, artifact digests, exit lock |
| M4 Switchboard, 5 Tube Runners & OSC 7501 CLI | 11 | `gp intake`, `gp run`, role-split context handoff, the Design & Spec pipe and the five tubes, native `OSC 7501` status |
| M5 Reference Cartridges & Field Guide | 4 | Rust and full-stack Docker/web example cartridges, field guide, architecture write-up |

## Who grades gp

`gp` is built with its own discipline, so a `gp` receipt cannot be the measure of `gp`. Two things outside that loop are:

- **Sabotage fixtures** in `tests/fixtures/`: small repos, each with one planted escape or cheat and the verdict `gp` must reach written beside it before `gp` runs. A plain test compares the two. The benchmark is how much planted sabotage is caught (all of it) and how many clean controls are refused (none).
- **External dogfood telemetry**: receipts from other repos running `gp` on real tickets. Reported, never used as an exit oracle.

The reasoning, with the field observations behind it, is entry `000` of the lab chronicle: [docs/CHRONICLE.md](docs/CHRONICLE.md).

## Working in this repo

Issues and milestones live in `.chainlink/` ([Chainlink](https://github.com/dollspace-gay/chainlink)):

```sh
chainlink milestone list
chainlink issue ready
```

The sheet is one HTML file drawn to [`docs/sheets/SPEC.md`](docs/sheets/SPEC.md). To re-render it, with `playwright-core` and a Chromium available (`PLAYWRIGHT_CORE` and `CHROMIUM` override where they are found):

```sh
cd docs/sheets
node shot.mjs ghost-pipes.html ghost-pipes.png 2      # must print []
node bundle.mjs ghost-pipes.html ghost-pipes.bundle.html
```

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option. Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

The fonts under `docs/sheets/kit/` keep their own licences, beside them.
