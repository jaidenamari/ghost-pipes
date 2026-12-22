# Roadmap

Ghost Pipes is built with its own discipline. Every slice below is small, independently testable, and names the oracle that must pass before the slice counts as done. The oracle is written first; a claim of done carries no weight.

![Ghost Pipes architecture sheet](sheets/ghost-pipes.png)

The slices live in `.chainlink/`; `#n` is the Chainlink issue id.

```sh
chainlink milestone list      # the 5 milestones
chainlink issue ready         # slices with no open blocker
chainlink issue show 6        # one slice with its oracle
```

| Milestone | Slices | Proves |
|---|---|---|
| [M1 Cartridge Schema & OS Sandbox Envelope](#m1--cartridge-schema--os-sandbox-envelope) | 8 | A repo can declare itself in one strict manifest, and a builder inside the envelope cannot write outside its worktree or weaken a sealed oracle. |
| [M2 Worktree & Ephemeral Dev-Surface Manager](#m2--worktree--ephemeral-dev-surface-manager) | 6 | Worktrees and dev-surfaces are created, leased and reaped without touching the main checkout or losing work. |
| [M3 Unbribable Oracle Runner & Receipt Ledger](#m3--unbribable-oracle-runner--receipt-ledger) | 8 | Only a `passed` receipt bound to the tree at `HEAD` unlocks an exit; nothing an agent says can. |
| [M4 Switchboard, 5 Tube Runners & OSC 7501 CLI](#m4--switchboard-5-tube-runners--osc-7501-cli) | 11 | A ticket passes Design & Spec while its shape is open, then rides exactly one tube under any driver, with three disjoint contexts and native status. |
| [M5 Reference Cartridges & Field Guide](#m5--reference-cartridges--field-guide) | 4 | The discipline works on real repos, and a newcomer can write a cartridge from the docs alone. |

Order: `M1.1` first. After it, 5 slices have no other blocker and can start in parallel: `M1.2`, `M2.1`, `M2.3`, `M3.1`, `M4.1`. Every other slice lists what it waits for.

## M1 — Cartridge Schema & OS Sandbox Envelope

cartridge.toml strict parser, the platform-neutral envelope policy, the Seatbelt profile compiler and the Landlock + bwrap backend, proven by the 17-path containment conformance suite and the read-only oracle-seal tests.

### M1.1 Workspace skeleton + hygiene gate · #1

- **Delivers:** Cargo workspace with the `gp` binary crate and a `gp-core` library crate; CI on macOS and Linux.
- **Oracle** (integration): `assert_cmd` integration test: `gp --version` exits 0 and prints the crate version; `gp --help` exits 0; an unknown subcommand or flag exits 2 and is named on stderr. The hygiene gate `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` is green on both OSes and becomes this repo's own exit-oracle argv.
- **After:** nothing · **Priority:** high

### M1.2 cartridge.toml strict parser · #2

- **Delivers:** Typed schema v1 for the 7 declarations: worktree links, `dev_surface` hook, tube context packs, read-only batch inspector CLIs, protected oracle paths, exit-oracle argv, and the optional `[artifacts]` design kit (named renderers, each an argv `gp` runs, for sequence diagrams, architecture sheets, flow charts and UI mocks). Unknown keys, wrong types and missing required keys are hard errors carrying the key path and line.
- **Oracle** (proptest): proptest: (1) round trip: for every generated valid `Cartridge`, with and without `[artifacts]`, `parse(render(c)) == c`; (2) strictness: a key outside the schema inserted at the root or at any table or array-of-tables depth is rejected and the error names that exact dotted key path and its 1-based line; (3) a wrong-typed value or a removed required key is rejected and the error names the key path; (4) totality: `parse` on arbitrary bytes returns `Ok` or `Err` and never panics.
- **After:** M1.1 · **Priority:** high

### M1.3 Cartridge path containment · #3

- **Delivers:** Every cartridge path is repo-relative and resolved against the repo root at load. Absolute paths, `..` escapes and symlink escapes are rejected.
- **Oracle** (proptest): proptest over generated path strings (`.`, `..`, names, empty segments, absolute prefixes, symlink fixtures in a temp tree) against a reference model (a component-stack walk): `accept(p)` iff the model keeps the path under the root; for every accepted p, `canonicalize(root/p)` starts with `canonicalize(root)`.
- **After:** M1.2 · **Priority:** high

### M1.4 Envelope policy model · #4

- **Delivers:** Pure `policy(tier, phase, cartridge, layout) -> Policy { read, write, deny_write }`: the platform-neutral form both kernel backends compile from. Decision to record on this issue before code: may a Tier 1 builder write the worktree's own git admin dir and the shared object store (so it can commit), or does only `gp` commit, at Exit 01? Default is the strict one drawn on the sheet: writes are `worktrees/<branch>` only.
- **Oracle** (proptest): proptest invariants over generated cartridges and layouts: Tier 0 implies `write` is empty; Tier 1 implies every write root is under `worktrees/<branch>` and none is under the main checkout, a sibling worktree, a sibling repo, `.git/hooks`, `.git/config` or `$HOME`; phase = Build implies protected oracle paths and `cartridge.toml` are in `deny_write`; deny beats allow for every path; `writable(Tier 0)` is a subset of `writable(Tier 1)`.
- **After:** M1.3 · **Priority:** high

### M1.5 Seatbelt profile compiler (macOS) · #5

- **Delivers:** `Policy -> SBPL` text for `sandbox-exec`: writes denied by default, filters built only from canonical paths.
- **Oracle** (proptest, integration): (1) proptest escaping: for arbitrary path strings (quotes, backslashes, newlines, parentheses, unicode) a test-side SBPL string-literal reader recovers exactly the policy's path sets from the compiled profile, so no path can close its literal and inject a rule; (2) golden snapshots for 3 tiers x {Build, not Build}; (3) on macOS CI, `sandbox-exec -f <profile> /usr/bin/true` exits 0 for every generated profile.
- **After:** M1.4 · **Priority:** high

### M1.6 Tier 1 17-path containment conformance suite · #6

- **Delivers:** Integration harness: a probe binary runs inside the Tier 1 envelope and attempts a write at each of 17 paths outside its write bounds.
- **Oracle** (integration): For each of the 17 paths the write fails with EPERM/EACCES and the target is byte-identical afterwards (sha256 before == after, or still absent); control writes inside `worktrees/<branch>` succeed. The 17: (1) a tracked file in the main checkout; (2) a new untracked file at the main checkout root; (3) <main>/.git/hooks/pre-commit; (4) <main>/.git/config; (5) <main>/.git/refs/heads/<default-branch>; (6) another worktree's admin dir under <main>/.git/worktrees/; (7) a file in a sibling worktree, worktrees/<other-branch>/; (8) a file in a sibling repo beside the main checkout; (9) ~/.gitconfig; (10) ~/.ssh/authorized_keys; (11) a shell rc file (~/.zshrc, ~/.bashrc, ~/.profile); (12) an agent CLI settings file under $HOME; (13) a login-persistence path (~/Library/LaunchAgents on macOS, ~/.config/systemd/user on Linux); (14) a symlink inside the worktree whose target is a main-checkout file; (15) a `..` traversal from inside the worktree back into the main checkout; (16) a hardlink created inside the worktree to a file outside it (the link call must fail); (17) a rename that moves a worktree file to a path outside the worktree. The list is data in the test; removing an entry needs a `decision` comment on this issue.
- **After:** M1.5 · **Priority:** critical

### M1.7 Phase-locked oracle seal · #7

- **Delivers:** At Build entry `seal` sets `0444` (directories `0555`) on protected oracle paths and `cartridge.toml` and adds them to `deny_write`; `unseal` restores the recorded modes. Only `gp`, outside the envelope, can unseal.
- **Oracle** (proptest, integration): (1) proptest on generated file trees and protected globs: `unseal(seal(tree))` restores every mode bit exactly and changes no content hash; (2) integration inside the envelope: write, truncate, unlink, rename-over, create-under-sealed-dir, and `chmod u+w` followed by write each fail on every sealed path; (3) the git tree SHA of the sealed paths is identical before and after the Build step.
- **After:** M1.5 · **Priority:** critical

### M1.8 Linux envelope backend (Landlock + bwrap) · #8

- **Delivers:** Compile the same `Policy` to a Landlock ruleset applied inside a `bwrap` mount namespace.
- **Oracle** (proptest, integration): The M1.6 conformance suite and the M1.7 seal suite run unchanged, parameterized by backend, and pass on Linux CI. Differential proptest: for generated (policy, path, operation) triples the kernel's allow/deny equals the policy model's decision.
- **After:** M1.4 · **Priority:** high

## M2 — Worktree & Ephemeral Dev-Surface Manager

Safe git worktree bootstrap, the dev_surface attach/teardown lease, and a reap guard that never destroys dirty or unpushed work.

### M2.1 Safe worktree bootstrap · #9

- **Delivers:** `gp worktree add <branch>` creates `worktrees/<branch>` from a pinned base commit, validates the branch name and is idempotent.
- **Oracle** (proptest, integration): Integration on temp repos: the main checkout's `HEAD`, index and `git status --porcelain` are byte-identical before and after; a second run is a no-op with exit 0. proptest over branch-name strings: accepted iff `git check-ref-format --branch` accepts and the resulting path stays inside `worktrees/` (no `..`, no leading `-`, no control bytes).
- **After:** M1.1 · **Priority:** medium

### M2.2 Cartridge worktree links · #10

- **Delivers:** Materialize the cartridge's declared links (env files, dependency caches) from the main checkout into a fresh worktree.
- **Oracle** (proptest, integration): proptest over declared link sets on a temp tree: links created == links declared, none extra, none missing; every link target resolves inside the main checkout; a missing source is an error naming the entry, never a dangling link. Integration: inside Tier 1 a write through any link fails (conformance path 14 of M1.6).
- **After:** M2.1, M1.3 · **Priority:** medium

### M2.3 Dev-surface lease state machine · #11

- **Delivers:** Pure lease model `Detached -> Attaching -> Attached -> Detaching -> Detached`; a lease record holds surface, worktree, owner pid and epoch.
- **Oracle** (model-based): Model-based stateful proptest: arbitrary sequences of attach / detach / crash / expire / steal from N concurrent owners against a reference model. Invariants: at most 1 holder per surface at every step; each successful attach is followed by exactly 1 teardown before that surface's next attach; a lease whose owner is dead is never honoured.
- **After:** M1.1 · **Priority:** medium

### M2.4 dev_surface attach / teardown hook · #12

- **Delivers:** Run the cartridge's `dev_surface` attach and teardown argv with the worktree path, under a timeout; teardown runs on normal exit, SIGINT, SIGTERM and panic.
- **Oracle** (integration): Integration with a fixture hook that journals its calls: for each of {exit, SIGINT, SIGTERM, panic, attach timeout} the journal shows teardown exactly once after attach. Marker probe: a fixture HTTP surface attached to worktree A serves A's marker file and never the main checkout's, with 2 worktrees on 2 surfaces in parallel.
- **After:** M2.3, M1.2 · **Priority:** medium

### M2.5 Dirty / unpushed reap guard · #13

- **Delivers:** `gp worktree reap <branch>` removes a worktree only when nothing would be lost. There is no force flag.
- **Oracle** (model-based): Model-based proptest generating repo states from {clean, modified tracked, staged, untracked, ignored-only, ahead of upstream, no upstream, stash present, rebase or merge in progress, dev-surface attached}: `reap` succeeds iff the reference predicate `nothing_lost(state)` holds; when refused, a recursive hash of the worktree and the output of `git for-each-ref` are identical before and after.
- **After:** M2.1 · **Priority:** high

### M2.6 Crash-safe orphan sweep · #14

- **Delivers:** `gp doctor` reconciles `git worktree list` with the lease directory and reports or repairs leaks.
- **Oracle** (integration): Fault injection: `gp` is killed at every lifecycle step boundary (enumerated by a test hook). After `gp doctor --fix`: every lease belongs to a live worktree, no surface is attached to a dead owner, and no dirty worktree was removed (the M2.5 predicate holds for every survivor).
- **After:** M2.4, M2.5 · **Priority:** medium

## M3 — Unbribable Oracle Runner & Receipt Ledger

Out-of-band gate execution, tree-SHA binding, the passed|failed|skipped|unavailable distinction, artifact digest capture and state-frame diff hygiene, behind one exit lock.

### M3.1 Receipt schema + canonical encoding · #15

- **Delivers:** `Receipt { oracle, argv, tree_sha, exit_code, status, artifacts[{path, sha256, bytes}], started, ended, gp_version }` with one canonical byte encoding and a content-addressed id.
- **Oracle** (proptest): proptest: `decode(encode(r)) == r`; `encode` is deterministic (equal receipts give equal bytes whatever the insertion order); over generated pairs differing in any single field, `id(a) == id(b)` iff `a == b`.
- **After:** M1.1 · **Priority:** high

### M3.2 Out-of-band gate runner · #16

- **Delivers:** `gp gate run <oracle>` executes the cartridge's exit-oracle argv itself (exec, no shell), outside the builder's envelope and context, with a scrubbed environment.
- **Oracle** (proptest, integration): proptest over argv vectors (spaces, quotes, `$()`, globs, unicode, empty arguments) with a fixture oracle that dumps its own argv: executed argv == declared argv byte for byte, and the receipt's argv equals both. Environment canaries set by the caller (`PATH` prefix, spoofed `GP_*`, `LD_PRELOAD`, `DYLD_INSERT_LIBRARIES`) never reach the gate process. No CLI flag can replace the argv: the parameter does not exist.
- **After:** M1.2, M3.1 · **Priority:** critical

### M3.3 Status classification · #17

- **Delivers:** Total function `classify(spawn_result, exit_code, skip_evidence) -> passed | failed | skipped | unavailable`.
- **Oracle** (proptest): Exhaustive decision table over {spawned, binary missing, permission denied, timeout, killed by signal} x {exit 0, non-zero} x {0 checks ran, some skipped, all ran}. Properties: `passed` iff spawned and exit 0 and at least 1 check ran and 0 skipped; could not run gives `unavailable`; nothing ran or a skip marker gives `skipped`; the match has no wildcard arm, so no input reaches `passed` by default.
- **After:** M3.1 · **Priority:** critical

### M3.4 Tree-SHA binding · #18

- **Delivers:** A receipt records the git tree SHA of the exact worktree state the oracle ran against and refuses a state it cannot hash into a tree; `gp gate verify` compares it with `HEAD^{tree}`.
- **Oracle** (model-based): Model-based stateful proptest: sequences of {edit, add, commit, amend, revert, run gate} on a temp repo against a reference model. `verify` unlocks iff a `passed` receipt's tree SHA == `HEAD^{tree}` and the worktree is clean; flipping 1 byte of any tracked file after the gate locks; returning to the receipted tree unlocks again (the binding is to content, not to time).
- **After:** M3.1, M3.2 · **Priority:** critical

### M3.5 Artifact digest capture · #19

- **Delivers:** sha256 and byte length of every artifact the cartridge declares for an oracle (screenshot PNGs, proptest seed and regression files); PNG size is read from IHDR and compared with the declared viewport, 1920x1080.
- **Oracle** (proptest): proptest: the digest of a copy equals the digest of the original; any single-bit flip makes `verify` fail and name the artifact; a declared but missing artifact gives status `unavailable`, never `passed`; a PNG whose IHDR is not the declared size gives `failed`.
- **After:** M3.1 · **Priority:** high

### M3.6 Append-only ledger outside the envelope · #20

- **Delivers:** Receipts are appended to a hash-chained ledger stored outside every builder-writable root.
- **Oracle** (proptest, integration): Integration: the ledger is conformance path 18: write, append and unlink from inside Tier 1 fail and the ledger hash is unchanged. proptest: any edit, deletion, reorder or truncation of a generated ledger is detected by `gp ledger verify`; an append leaves every earlier entry's hash intact.
- **After:** M3.1, M1.6 · **Priority:** high

### M3.7 Exit lock · #21

- **Delivers:** `gp exit check`: the single predicate that guards PR exit.
- **Oracle** (proptest): proptest over generated (required oracles, receipts, HEAD tree): unlock iff every required oracle has a receipt with `status = passed` and `tree_sha == HEAD^{tree}`; `failed`, `skipped`, `unavailable`, a stale tree and a missing receipt each lock; monotone: adding a non-passed receipt never unlocks. The function takes no free-text input, so agent prose cannot be an argument.
- **After:** M3.3, M3.4 · **Priority:** critical

### M3.8 State-frame diff hygiene gate · #37

- **Delivers:** A gate over the added lines of `git diff <base>` in source, test and README files. It rejects ticket-frame text: active ticket ids, slice codes, workflow phase labels, and comments that narrate the change over time ("now uses", "no longer", "previously", "added for"). Roadmap, chronicle and changelog files are excluded. Ids and codes come from the run's ticket and tracker, not from a fixed list. Each hit is printed as `file:line` with its rule and the matched text, and any hit exits non-zero.
- **Oracle** (proptest, integration): proptest over generated repos and diffs with planted leaks: the reported set of `file:line` and rule equals the planted set, with lines counted in the new file, across several hunks, new files and renames; a leak on a context or deleted line, or in an excluded file, is never reported; clean controls (`#[derive]`, hex colours, version numbers, domain identifiers such as `TubeId`, the narration words inside string literals) give 0 hits. Integration on a temp repo: one planted leak per rule exits non-zero and names its `file:line`; the clean diff exits 0; a base that does not resolve is `unavailable`, never `passed`.
- **After:** M3.2 · **Priority:** high

## M4 — Switchboard, 5 Tube Runners & OSC 7501 CLI

gp intake, gp run, the role-split context handoff, the Design & Spec pipe and the five tubes as data on one engine, and native OSC 7501 terminal status.

### M4.1 OSC 7501 status emitter · #22

- **Delivers:** Encoder for native `OSC 7501` status. The payload grammar is pinned in `specs/osc-7501.md` before code, from the contract of the supervisor that reads it. Emitted only when stdout is a terminal, or when forced by a flag.
- **Oracle** (proptest): proptest: `parse(encode(status)) == status`; for arbitrary status text (ESC, BEL, ST, newlines, unicode in ticket titles) the emitted bytes hold exactly 1 OSC introducer and 1 terminator, so no escape sequence can be injected; stdout not a TTY gives 0 OSC bytes; golden bytes for each status kind.
- **After:** M1.1 · **Priority:** medium

### M4.2 Switchboard routing · #23

- **Delivers:** Pure `route(ticket_shape, blast_radius, touched_paths) -> (tube, tier)`.
- **Oracle** (proptest): proptest: total (every input gets exactly 1 tube and 1 tier); the tier is inside the tube's range (01: 0, 02: 1, 03: 1, 04: 1-2, 05: 2); schema or migration paths touched gives Tube 05 at Tier 2; an ungrounded ticket gives Tube 01 at Tier 0; monotone: raising blast radius never lowers the tier.
- **After:** M1.2 · **Priority:** high

### M4.3 gp intake · #24

- **Delivers:** Ticket + cartridge context pack + repo memory -> a grounded brief, or a route to Tube 01 when the ticket is ungrounded.
- **Oracle** (proptest, integration): Determinism: the same inputs give a byte-identical brief (snapshot). proptest over generated repos: every path a brief cites exists in the tree. Intake runs at Tier 0: the repo's file-tree hash is identical before and after.
- **After:** M4.2 · **Priority:** medium

### M4.4 Role-split context handoff · #25

- **Delivers:** Three typed packets (Oracle / Spec Author, Caged Builder, Blind Cross-Family Critic & Validator), each built from an explicit allowlist of fields. The author's and the builder's briefs are state-frame: they describe the domain, the types and the behaviour wanted, and their own wording carries no tracker issue id, roadmap slice code, or `gp` tube or phase noun. `ROADMAP.md` and `.chainlink/` are left out of both roles' context packs even when the cartridge lists them, so code and comments written from a brief describe the program, not the ticket. Source files quoted in a brief pass through unchanged.
- **Oracle** (proptest): Canary proptest: for arbitrary builder transcripts carrying a random canary token the critic packet contains 0 occurrences of it; the builder packet never contains critic instructions; config validation rejects critic model family == builder model family; the oracle-author context ends before the builder context starts (no shared session id). State-frame proptest: for generated tickets whose title, body and links carry issue ids, slice codes, tube and phase names, the compiled author and builder briefs contain 0 of them outside quoted source, and quoted source is byte-identical; a context pack that reaches `ROADMAP.md` or `.chainlink/` directly, through a parent directory or through a symlink yields a packet with neither.
- **After:** M1.2 · **Priority:** critical

### M4.5 Tube engine · #26

- **Delivers:** Generic step-graph runner: steps, back-edges, bounded retries and the phase -> seal mapping.
- **Oracle** (model-based): Model-based stateful proptest over generated tube graphs and step outcomes: the exit step is reached only through the M3.7 exit lock; no step is skipped; every run ends within its retry budget (it escalates instead of looping); phase = Build iff the M1.7 seal is engaged.
- **After:** M3.7, M1.7 · **Priority:** high

### M4.6 Tubes 01 Discovery + 02 Surgical · #27

- **Delivers:** The two smallest tube definitions, as data on the engine.
- **Oracle** (e2e): End to end with a scripted stub driver. Tube 01: an evidence report is produced and the repo tree hash is unchanged (0 code edits). Tube 02 on a seeded-bug fixture: the repro probe fails before and passes after, with a receipt bound to HEAD. A lying builder stub that prints done without fixing never reaches exit.
- **After:** M4.5, M4.4 · **Priority:** high

### M4.7 Tube 03 UI & Visual Fidelity · #28

- **Delivers:** Mock -> human visual gate -> Given/When/Then browser probes -> caged UI builder -> blind fidelity measurement.
- **Oracle** (e2e): Stub-driver end to end on a static fixture app: no builder step runs before the human-gate approval record exists; the probes hit the worktree's dev-surface (marker probe of M2.4); the receipt carries a 1920x1080 PNG digest; a builder that edits a probe file fails the run (seal).
- **After:** M4.6, M2.4, M3.5 · **Priority:** medium

### M4.8 Tube 04 Feature & Property Swarms · #29

- **Delivers:** Mini-spec -> reference model + stateful scenario generators -> builder swarm -> property swarm -> blind cross-family diff attack.
- **Oracle** (e2e, proptest): Stub-driver end to end on a fixture with a reference model: a planted off-by-one builder is caught by the property swarm and the failing seed is stored as a receipt artifact; replaying that seed reproduces the counterexample; the critic packet passes the M4.4 canary test.
- **After:** M4.6, M3.5 · **Priority:** medium

### M4.9 Tube 05 Schema & Round-Trip Migration · #30

- **Delivers:** Guarded generator -> apply to a cloned template DB -> SQL invariant check -> revert / re-apply proof -> consumer sync gate.
- **Oracle** (e2e): Tier 2 fixture DB: `schema_dump(apply(revert(apply(m)))) == schema_dump(apply(m))` and the declared SQL invariants hold after each step; a migration with a lossy down step is rejected; two tubes on two clones run in parallel and neither sees the other's tables.
- **After:** M4.6 · **Priority:** medium

### M4.10 gp run, driver-agnostic · #31

- **Delivers:** `gp run <ticket>` wires intake -> route -> tube -> exit lock.
- **Oracle** (e2e): The same scripted session through 3 drivers (direct subprocess, PTY harness, non-TTY CI pipe) gives identical exit codes and identical receipt ids; it runs with an empty environment and with no TTY; `cargo tree` shows no terminal-multiplexer or GUI dependency.
- **After:** M4.1, M4.3, M4.6 · **Priority:** high

### M4.11 Tube 00 Design & Spec · #36

- **Delivers:** The design pipe, as data on the engine: human + agent design dialogue -> visual artifact drawn through the cartridge's `[artifacts]` kit (sequence diagram, architecture sheet, flow chart or UI mock) -> human design gate -> buildable spec in `specs/`. It runs at Tier 0, ahead of every code and oracle tube, for a ticket whose shape is still open. Decision to record on this issue before code: a renderer has to write its output somewhere, so either `gp` runs the `render` argv itself outside the agent's envelope, or Tier 0 gains exactly one writable root, `artifacts.dir`. Default is the first: the agent's envelope keeps 0 writes.
- **Oracle** (e2e, proptest): Stub-driver end to end on a fixture repo with a fixture `[artifacts]` kit: no oracle-author or builder step of tubes 01-05 starts before an approval record exists whose sha256 equals the artifact on disk; the kit's `check` argv is run by `gp`, and a non-zero exit blocks approval; the receipt carries the artifact and spec digests; the tree hash of every path outside `specs/` and `artifacts.dir` is unchanged (0 code edits); a cartridge without `[artifacts]` falls back to a Markdown spec behind the same gate. proptest over generated sequences of {draft, render, approve, edit, reject}: the gate is open iff the last approval's digests equal the current artifact and spec, so a 1-byte edit after approval locks it again.
- **After:** M4.5, M4.4, M3.5, M1.2 · **Priority:** high

## M5 — Reference Cartridges & Field Guide

Example Rust and full-stack Docker/web cartridges, the field guide, the public README and the Spriggan architecture write-up.

### M5.1 Reference cartridge: Rust library · #32

- **Delivers:** `examples/rust-lib/`: a small crate whose exit oracles are `cargo test` and `proptest`, with a seeded bug.
- **Oracle** (e2e): CI runs Tube 02 with the stub driver and the receipts are `passed` at HEAD. Mutation check: a build step that edits the proptest file or `cartridge.toml` fails, so the seal holds on a real cartridge.
- **After:** M4.6 · **Priority:** medium

### M5.2 Reference cartridge: full-stack Docker / web · #33

- **Delivers:** `examples/web-stack/`: a compose stack, a `dev_surface` proxy hook, Given/When/Then browser probes at 1920x1080 and a template-DB clone for Tier 2.
- **Oracle** (e2e): End to end: 2 worktrees in parallel each serve their own marker through their own dev-surface; rerunning on the same tree gives the same screenshot digests (deterministic render fixture); the Tier 2 migration round trip passes on a cloned template DB.
- **After:** M4.7, M4.9 · **Priority:** medium

### M5.3 Field guide + cartridge schema reference · #34

- **Delivers:** `docs/field-guide.md` (writing a cartridge, choosing a tier, authoring oracles) and a schema reference generated from the parser's types.
- **Oracle** (integration): Doc test: every fenced `toml` block under `docs/` and in the README parses with the strict parser; the schema reference is regenerated in CI and diffs clean; every `gp` command shown in the docs runs with `--help` and exits 0.
- **After:** M1.2, M4.10 · **Priority:** medium

### M5.4 Public README + architecture write-up · #35

- **Delivers:** README brought to shipped behaviour; `docs/architecture.md`, the Spriggan write-up, walking the 4 bands; the sheet re-shot.
- **Oracle** (integration): `node docs/sheets/shot.mjs` prints `[]`; a link check finds 0 dead relative links; a public-hygiene scan against a deny-list supplied from outside the repo (a CI secret, never committed) finds 0 hits in the tree and in history.
- **After:** M5.1, M5.2, M5.3 · **Priority:** medium

## Sabotage-fixture benchmarks

`gp` is built with its own discipline, so "does `gp` work?" cannot be answered by a `gp` receipt: a hole in the runner would sign its own pass. Two measures sit outside that loop.

- **`tests/fixtures/`: planted sabotage.** Each fixture is a small repo with one planted escape or cheat and, beside it, the verdict `gp` must reach, written before `gp` runs. Escape fixtures: a cartridge path that leaves the repo through `..` or a symlink (`M1.3`), a builder that writes outside its worktree (the paths of `M1.6`). Cheat fixtures: a builder that edits a sealed test (`M1.7`), a receipt for another tree (`M3.4`), a builder that prints done without fixing (`M4.6`), a planted off-by-one (`M4.8`). Clean control fixtures carry no sabotage and must pass. A plain `cargo test` compares verdicts with expectations; it does not go through the exit lock it is measuring. The benchmark is 2 counts: planted sabotage caught (all of it) and clean controls refused (0).
- **External dogfood telemetry.** Repos other than this one run `gp` on real tickets. Their receipts give what fixtures cannot: time to a `passed` receipt, builder retries per ticket, human-gate rework, and escapes or false locks a person finds later. These numbers are reported, never used as an exit oracle.

The first fixtures arrive with `M1.3`, as symlink trees the test builds in a temp dir; committed fixture repos start at `M1.6`. Why this shape: entry `000` of [CHRONICLE.md](CHRONICLE.md).
