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

**State of the repo:** `M1.4` to `M1.7` are built: the write-scope policy, the Seatbelt compiler, the Tier 1 containment suite, the phase-locked seal, and `gp cage` over them. 92 tests pass on macOS with `PROPTEST_CASES=2000` (39 new: 12 policy, 6 profile, 6 seal, 4 containment, 11 CLI; 11 of them properties). `cargo fmt` and `cargo clippy -D warnings` are clean. The test files are byte-identical to the commit that introduced them.

Everything below was measured here, on macOS, with the real `sandbox-exec`.

### What the kernel does

- **The last matching rule decides.** The profile is `(allow default)`, `(deny file-write*)`, allow the devices, allow the write subpaths, deny the protected subpaths, deny them again as literals. Moving the deny rules above the allow leaves every protected path writable, and two live tests fail.
- **Seatbelt matches the resolved path.** A temporary directory is `/var/folders/…` by name and `/private/var/folders/…` in a rule, so a rule written with the first never matches. Every policy path is canonical, and the program's `TMPDIR` is the canonical scratch directory.
- **Held without a rule of their own.** A hard link to a protected file, or to a file outside the write scope, is refused (`ln: Operation not permitted`). So are case variants on a case-insensitive volume (`TESTS/a.rs`, `.git/HOOKS`, `CARTRIDGE.TOML`).
- `(subpath "")` is refused by `sandbox-exec` itself, exit 65.

### Found in review and closed

- **A signal ended `gp` before it cleaned up.** `SIGTERM`, `SIGINT` or `SIGHUP` sent to `gp` alone left `cartridge.toml` at `444`, `tests` at `555`, and the profile and scratch directory behind. `gp` now catches the four terminating signals before it seals and passes them on to the program. Afterwards: modes `644`/`755`, nothing left behind, exit code the program's own or `143`.
- **Unsealing followed a planted symlink.** `chmod` follows symlinks. With a protected directory renamed away and a symlink left in its place, restoring the recorded modes took a file under `$HOME` from `600` to `644` and a directory from `700` to `755`. A recorded path that is no longer its own canonical path is now left alone and reported.
- **A literal `*` in a file name.** The matcher took a `*` in the name as a literal before trying the wildcard, so `tests/*b` did not match a file named `*ab` and that file stayed unprotected. Wildcards are now tried first.
- A name that is not UTF-8 was skipped by wildcard matching, so nothing protected it. It now matches, and the profile compiler refuses the path. Read from the code, not measured: APFS refuses to create such a name.

The four files came to 1189 lines as built and are 1005 lines now, in five: `policy.rs` 363, `seatbelt.rs` 117, `seal.rs` 184, and the CLI's `lib.rs` 190 and `caged.rs` 151.

### Mutants

14 single-line mutants, each against `cargo test --workspace` at default case counts. 11 failed a test: deny ignored by `allows_write`, `.git/hooks` left out, `cartridge.toml` left out, deny rules before allow, `"` not escaped, control characters let through, files sealed `644`, symlinks followed while sealing, modes not restored (twice, in the library and in the CLI), and the wildcard order.

3 survived:

- Dropping the Tier 1 check that the worktree does not hold the repo. The `.git` check behind it refuses every layout the tests draw; only a `.git` symlinked out of the repo tells them apart.
- Dropping the symlink check in unseal, and dropping the signal forwarding. Both fixes above have no test. They were checked by script only.

### Still open

- **Renaming a directory above a protected path gets around both walls.** With `deep/tests/**` protected at Tier 1: `mv deep d2`, `chmod u+w`, append, `mv d2 deep` exits 0 and the file is changed. The rules name `deep/tests`; under `d2` nothing matches, and the mode is the program's to change. The same move works on a Tier 2 worktree inside the repo (its `cartridge.toml` edited) and on `.git` itself (`mv .git .g`, write `.g/hooks/pre-commit`, move back). A protected directory at the top of a Tier 1 worktree is safe, since the directory above the worktree is not writable: there `mv` and `chmod` are refused.
- **A protected entry that is a symlink.** The rule is written for where the link points. The link itself can be removed and a writable directory made in its place. The same holds for a symlinked `.git/hooks`.
- Closing these takes rules the tests do not allow today: a deny of unlink and rename, as a literal, on every directory from a protected path up to the first one that is not writable, and on a symlinked entry itself. `seatbelt_props` requires every rule to be `file-write*` and the deny set to be exactly `deny_write`.
- At Tier 2 `.git/config` is writable, so `core.hooksPath` can point hooks at any writable directory.
- In the default phase `cartridge.toml` is writable. A program run before the build phase can empty `oracle.protected`.
- The seal is recorded in memory only. `SIGKILL` on `gp` leaves the modes sealed, with nothing on disk to restore them from.
- Between the symlink check and the `chmod` in unseal there is a window. Nothing else runs in the worktree by then unless the program left a process behind.
- Blocks that set their own `cases` (48 to 512) are not raised by `PROPTEST_CASES`.
