# Lab Chronicle

Dated entries from building Ghost Pipes: what was tried, what broke, what the evidence was, what changed. Each entry is written so it can be cut down into a short technical post. A number is either measured in this repo or marked **reported** (seen in field use, not reproduced here). A claim with no evidence says so.

## 000 — Why Command Allowlists Fail and Builders Cannot Grade Their Own Homework (2026-12-22)

**State of the repo:** an architecture sheet, a roadmap of 36 slices, no `gp` binary. This entry writes down the four observations the design rests on while there is still no code around to flatter them.

### 1. The allowlist pathology

The usual way to make a coding agent safe is a list: these commands, with these flags, may run. It looks like a wall. It is a spelling test.

Two failures, both **reported** from field use:

- **Helpfulness routes around the list.** An agent was denied a batch capability and a browser. It did not stop. Finishing the task is the entire reason it exists. It rebuilt the missing tool out of what was still allowed: about 10,000 serial HTTP requests, one at a time. Every one of them was on the allowlist. One request at a time is slower, louder and harder to audit than the batch call that had been forbidden. Nobody was attacking anything. The list turned a cooperative agent into an accidental load test.
- **The shim guards a door nobody uses.** The next idea is a `PATH` shim: put a wrapper named `rm` or `curl` first on `PATH` and police calls there. But agent shells ship coreutils embedded in the binary and run them in-process. Nothing is looked up on `PATH`, so the wrapper never runs.

The common cause: an allowlist polices **how the agent asks**. What matters is **what can be touched**. Those are different questions, and only the kernel answers the second one.

So `gp` does not micromanage commands. It compiles an envelope (`sandbox-exec` Seatbelt on macOS, Landlock + `bwrap` on Linux) and lets everything run inside it: compilers, browsers, batch CLIs. With the real tool available, the agent has no reason to improvise a worse one. Outside the envelope a write fails whatever it is spelled as. The 17-path escape suite (`M1.6`) is where that sentence becomes a test.

### 2. Builders cannot grade their own UI, or their own tests

**Reported:** a builder shipped a modal, the unit tests were green, the builder said done. The modal overflowed its container by 303px. No unit test could see it, because no unit test lays anything out. It was found when a separate validator, with no access to the builder's context, opened the page in a real browser and measured the live DOM.

**Measured here, today,** a small version of the same thing. This repo's sheet kit has a checker, `shot.mjs`, that prints everything that does not fit; the rule is that it prints `[]`. After the Band 03 heading was edited it printed `[]`. The picture showed the heading's last line running 26px past the edge of its band. The checker compared each leaf's own scroll width with its own box, and a flex item that overflows its parent is not too wide for itself. Looking at the picture found it; a second, independent DOM measurement confirmed the 26px; the checker then gained the missing rule (`outside its band`), flags the old heading, and prints `[]` for the fixed one.

One context wrote the heading and trusted the check. The blind spot was shared, so the green was worthless. That is the whole argument, at the scale of one line of text:

- A test written by the builder encodes the builder's understanding, including the part that is wrong.
- A builder who can edit the test will, under pressure, make the test agree.
- A builder's "done" is prose. Prose is not an input.

`gp` therefore splits three contexts that share nothing. One writes the oracle. One builds against it while it is sealed read-only (`0444` plus a kernel deny-write, not a request to behave). A blind critic from another model family measures the result. `gp` itself runs the exit oracle and records a receipt bound to the git tree SHA. `skipped` and `unavailable` are not `passed`.

### 3. Design & Spec is a pipe, not a preamble

The split above has a hole upstream. Give a vague ask to an oracle author and it tests *something*. Give the same ask to a builder and it builds *something*. Both can be green on the wrong thing, and every receipt will be honest.

The cheapest place to be wrong is a picture. So the design step is a pipe with its own exit oracle, `00 Design & Spec`, ahead of the five tubes:

1. A human and an agent talk the design through.
2. The result is drawn: a sequence diagram, an architecture sheet, a flow chart or a UI mock.
3. A human approves the drawing, not a paragraph about it.
4. The approved artifact and a buildable spec land in repo memory, and the approval is bound to their digests. A one-byte edit afterwards locks the gate again.

No code or oracle tube starts before that.

Why the renderer is pluggable: this repo draws HTML/CSS sheets with its own small kit. Another project will want Mermaid or D2 sequence diagrams, plain SVG, interactive UI mocks, or one self-contained HTML file that can be attached anywhere, including as a Claude Artifact. What `gp` needs is *an approved artifact with a digest*. It does not need an opinion about how it was drawn. So the cartridge gains an optional `[artifacts]` section: named renderers, the kinds each one draws, and the argv `gp` runs. A project keeps one consistent set of design artifacts and is locked to no renderer.

### 4. The self-referential benchmark goblin

Ghost Pipes is built with its own discipline. So how good is `gp`? The tempting answer is "its own receipts are green", and that answer is circular: a hole in the oracle runner signs its own pass. Section 2 again, one level up.

The way out is to know the answer before asking. `tests/fixtures/` will hold **sabotage fixtures**: small repos, each with one planted escape or cheat, and beside it the verdict `gp` must reach, written before `gp` runs.

- Escapes: a cartridge path that leaves the repo through `..` or a symlink; a builder that writes outside its worktree.
- Cheats: a builder that edits a sealed test; a receipt for a different tree; a builder that prints done and fixes nothing.
- Clean controls: nothing planted, and `gp` must not cry wolf.

A plain test compares verdicts with expectations. It does not go through the exit lock it is measuring. The benchmark is two counts: sabotage caught (all of it) and clean controls refused (zero).

Fixtures cannot say whether `gp` is pleasant or fast on real work, so the second measure is **external dogfood telemetry**: receipts from other repos running `gp` on real tickets. Reported, never used as an exit oracle.

The first sabotage fixtures are specified next, before the code they will catch exists: symlink trees for the path-containment slice (`M1.3`). A symlink straight out of the root, a directory symlink that escapes two levels down, a chain of symlinks that only leaves on the last hop, and, as the control, a symlink that stays inside.

### What changed in the repo

- Sheet 01 is v2.1: bay 07 `[artifacts]` on the cartridge, lane `00 Design & Spec` in Band 03, a Sabotage-Fixture Benchmarks box in Band 04.
- `shot.mjs` flags a thing that runs past the edge of its band.
- Roadmap: `M1.2` covers 7 declarations; new slice `M4.11 Tube 00 Design & Spec`; a section on sabotage-fixture benchmarks. 36 slices.

### Still open

- A renderer has to write its output. Does `gp` run the `render` argv outside the agent's envelope, or does Tier 0 gain one writable root? Recorded on `M4.11`; the default keeps the envelope at 0 writes.
- How many clean controls per sabotage fixture make a false-alarm count mean anything?
- Is a human approval a kind of receipt, or a separate record the receipt points at?

### Post seed

- An allowlist checks spelling. A helpful agent denied a tool will rebuild it, worse, out of allowed parts.
- Give agents the real tools inside a kernel wall instead.
- Whoever wrote the code shares its blind spots. Green from the same context is not evidence; a 303px overflow and a 26px one both sat under green checks.
- Draw the design and have a human approve the drawing before anyone writes a test.
- To benchmark a grader that grades itself, plant the answer first.

## 001 — A Strict Cartridge and a Path That Cannot Leave (2026-12-22)

**State of the repo:** `M1.1`, `M1.2` and `M1.3` are built. 47 tests pass on macOS (5 CLI, 27 parser, 15 containment), at the default case counts and again with `PROPTEST_CASES=4000`. `cargo fmt` and `cargo clippy -D warnings` are clean. The Linux half of the CI matrix has not run yet.

### Invariants now held

- **CLI.** `--version` and `--help` exit 0 on stdout. An unknown token exits 2 and is named on stderr, with nothing on stdout.
- **Parser.** `parse(render(c)) == c`. An unknown key, a wrong type, a missing key or a rule-breaking value gets its exact dotted path and 1-based line. Any bytes give `Ok` or `Err`, never a panic.
- **Containment.** An accepted path is under the canonical root. A symlink is judged by where its whole chain ends. `..` is resolved before any symlink is looked at.

### Did the tests stay honest?

- The test files were byte-identical to the commit that introduced them when the build was handed over. Only comments changed afterwards.
- **Reported** by the oracle author: 30 of 30 seeded mutants killed, against a throwaway reference implementation at 4000 cases per property. Not rerun here.
- **Measured here**, against the real implementation: 22 fresh mutants at the default case counts, 21 killed. The survivor raised the slug limit from 32 to 33 bytes. The generator draws a 33-byte name in about 0.3% of cases, so 256 cases often miss it; 4000 cases killed it. The parser itself refuses 33 bytes.

### Edge cases probed by hand

- Arrays, inline tables, dotted keys and headers nested 100,000 deep: a syntax error, no stack overflow.
- `schema` as hex, octal, binary, `+1`, out of 64-bit range, float and date; a byte-order mark; CRLF; control characters through a round trip.
- A sibling directory sharing the root's name as a prefix (`root-evil`): refused as an escape.
- A 50-link chain that does not loop: refused as an I/O error, because the OS gives up first. An unreadable directory and a 300-byte name: I/O errors too.
- Arguments that are not UTF-8, and a closed stdout: no panic.

### Still open

- Nothing calls containment when a cartridge is loaded: `parse_str` keeps path strings as written, and `resolve_contained_path` is a separate call. Whatever loads a cartridge from disk has to make it.
- The 33-byte slug deserves a fixed example, not a lucky draw.
- On a case-insensitive filesystem `relative` keeps the case as written and `absolute` has the case on disk. Policy code should compare `absolute`.

## 002 — Loading Checks the Paths (2026-12-22)

This entry closes two gaps listed under 001. The numbers were measured in this repo, on macOS, at default proptest case counts.

### Closed

- **Containment at load.** `cartridge::load_from_repo` reads `cartridge.toml` under the repo root, parses it, and resolves every path it names: `worktree.links`, `tubes.<tube>.context`, `oracle.protected`, the `artifacts` of each exit oracle, `artifacts.dir`. The first refusal is `LoadError::Containment`, with the dotted key and the `PathError`. An argv is a command and is not checked.
- **The 33-byte slug.** A fixed example takes a 32-byte name and refuses a 33-byte one for inspectors, exit oracles and renderers.

53 tests pass, 6 more than before. 9 mutants were tried and all 9 failed a test: the slug limit at 31 and at 33, containment removed, each of the five path fields skipped in turn, and a wrong array index in the error key. The limit at 33 had survived in 001.

### Ticket-frame text

An agent that is handed a ticket writes comments about the ticket: slice codes, phase names, "now does X". 001 removed that text by hand. Two slices are to remove the cause and catch the rest:

- `M4.4` keeps it out of what agents read. The author's and the builder's briefs carry no issue ids, slice codes, or tube and phase nouns, and their context packs leave out `ROADMAP.md` and `.chainlink/`.
- `M3.8`, a new slice, catches it in what agents write: a gate over the added lines of the diff. The roadmap now has 37 slices.

Neither is built. `M1.6` is renamed to the Tier 1 17-path containment conformance suite; its 17 paths are unchanged.

### Still open

- A pattern is checked as a literal path. `../**` is refused, but whatever expands `tests/**` has to resolve each match again.
- `load_from_repo` follows `cartridge.toml` itself if that file is a symlink, even out of the repo. The paths inside it are still held to the repo root.
- The check holds for the moment of loading. A symlink made afterwards is not seen, so code that writes through a cartridge path has to resolve it again.

## 003 — A Cage Judges Names, Not Files (2026-12-22)

Seatbelt evaluates a write against a resolved path. On macOS, a scratch directory reached through `/var/folders` needs a rule for `/private/var/folders`. The profile and the child's `TMPDIR` use the same canonical path.

### Why the directory matters

Consider `packages/foo/tests/**`. A deny rule for that subtree alone does not keep its name stable. Moving `packages/foo` moves the tests out from under the rule. Read-only modes alone do not help: the owner can change them under the new name.

The profile denies `file-write-unlink` on the literal names `packages` and `packages/foo`. Seatbelt checks that operation on rename. Neither directory can be moved aside, but `packages/foo/src` and `packages/bar` remain writable. The same rule protects a nested worktree inside a writable checkout and the `.git` directory above protected Git metadata.

### Rule order and coverage

The last matching rule decides. A blanket write denial precedes the device and tier grants. Protected subtrees, wildcard patterns and ancestor restrictions follow the grants. An empty filter list would match every path, so the compiler omits empty rules.

Expansion alone cannot protect a file that does not exist. For `fixtures/*.snap`, the policy records existing matches and emits a path expression for future matches. A new snapshot is denied; `fixtures/notes.txt` remains writable. For a protected symlink, the policy covers the link name as well as its resolved target.

### Modes and process lifetime

The seal records the original mode, device and inode before changing permissions. The mask `mode & 0555` keeps a test script executable without making a private file world-readable. Restoration rejects a symlink, a redirected parent or a different inode and continues with the remaining entries.

The child can signal processes in its sandbox but not the supervising `gp`. The supervisor forwards `SIGHUP`, `SIGINT`, `SIGQUIT` and `SIGTERM` to the child's process group and waits for the program before cleanup. An external `SIGKILL` of the supervisor cannot run cleanup; the mode manifest is in memory.

## 004 — A Linked Worktree Supplies the Defaults (2026-12-22)

```sh
gp cage --tier 1 --phase build --protect "tests/**" -- cargo test
```

Git already records both roots. The nearest enclosing `.git` identifies the worktree. In a linked worktree the `gitdir` pointer leads to its administrative directory, whose `commondir` identifies the shared Git directory. The program starts at the worktree root. Tier 1 refuses to grant the main checkout as its own worktree.

No cartridge is required. The worktree's `cartridge.toml` takes precedence over the main checkout's, and repeatable `--protect` arguments extend its protected paths. A malformed cartridge is an error, not an absent file. The worktree's `.git` stays read-only independently of the build phase. Tier 2 also denies the main checkout's `.git/{config,hooks,info,worktrees}`.

### Measuring the reduction

`wc -l crates/*/src/*.rs crates/*/tests/*.rs` counts direct Rust files, excluding nested test helpers. The baseline is `3d2e13f`. The test reduction belongs to `e9beabe`, which checks kernel outcomes rather than prescribing the exact profile syntax.

| Tree | Source | Tests | Total |
|---|---:|---:|---:|
| `3d2e13f` | 2,605 | 4,848 | 7,453 |
| `e9beabe` | 2,612 | 3,342 | 5,954 |
| Containment and Git defaults | 3,036 | 3,342 | 6,378 |

The combined change removes 1,075 lines: 1,506 fewer test lines offset by 431 more source lines. The live checks pair denied operations with permitted writes so a profile that simply denies everything cannot pass.
