# Ghost Pipes Field Notes

Practical notes on running coding agents without letting them grade their own homework, bury reviewers in defensive boilerplate, or pull you into building Orchestrator #9.

None of what follows is meant as a statute book. Rigid commandments age badly, and half the fun of building with fast models is chasing weird spikes at full speed. These are working heuristics distilled from Inanna Malick's [`agent-skills`](https://github.com/inanna-malick/agent-skills) (and her retirement of `ExoMonad`), Astra's [`herdr`](https://herdr.dev) and `deslop-please`, and our own scars across TypeScript monorepos, real-time Rust audio DSP, infrastructure, and web graphics.

---

## Why Switchboards Keep Getting Deleted

Almost everyone who orchestrates coding agents falls into the same trap once: trying to cure model slop by building a thick compiled middleman between `git` and the agent CLI, stuffing 50–60 KB of markdown instructions into token zero, and tracking shadow workflow state in custom dot-directories.

Two things go wrong every time:

1. **Encasing fluid craft in a middleman binary turns a ten-line adjustment into a systems project.** That is why stateful orchestrators keep getting retired in favor of plain git worktrees, terminal multiplexers, and live-read markdown skills on disk.
2. **Token-zero lectures decay.** Frontier models carry strong training gravity toward additive wrapper classes, single-type micro-files, and never deleting dead scaffolding. Telling a single marathon agent *"write clean code and thorough tests"* at token zero does not stop it from writing a 250-line helper DSL at token forty thousand—and then asserting whatever bugs it just wrote into `src/`.

What actually holds up is keeping **policy soft and editable on disk** (`skills/`, `swarm/`) while keeping **the exit check small, boring, and mechanical** (`gp gate`).

---

## Three Mechanical Fences (What `gp gate` Checks)

Instead of wrapping agent CLIs, let agents run natively in isolated `git worktree`s with full access to the repository's own compiler and test harness, then check three things git alone does not check:

1. **Did anyone write outside their lane? (`--role builder | oracle | full`)**
   When the same agent writes `src/` and `tests/`, both sides share the exact same blind spots. Splitting `src/` (Builder) from `tests/` (Oracle) at the file-path boundary forces the implementation and the test suite to meet at a public contract.
2. **Did structural coupling regress against `--base`? (`deslop-please --allow`)**
   Real repositories carry legacy debt, so running an architectural linter cold produces noise. Capturing `<base>` into a cached allow-list lets legacy files live in peace while failing immediately on *newly introduced* `field-leak`s (cross-module property mutation), `module-cycle`s, `tangle`s, `long-file`s, or wall-clock `time-in-test` calls.
3. **Did the diff shatter into micro-files or an unreviewable novel?**
   Models love creating a 6-line file for one enum, an 11-line file for one tag interface, and a 14-line pass-through job wrapper—or bundling three PR stories into 35 files. Flagging newly added `<15`-line code micro-files and runaway diff sizes nudges types back onto their owning modules before a human reviewer ever opens the branch.

---

## Working Heuristics (Use Judgment, Not Dogma)

### 1. Patch-Blindness Beats Second-Opinion Echoes
Restricting a second agent to `tests/` only goes halfway if that agent reads the Builder's patch first—or worse, imports production's own ranking or validation helper to compute "expected" test outputs. Swap two precedence tiers in `src/` and both sides salute.

Whenever a contract is clear enough to state up front:
- Start the Oracle from `<base>` plus the brief (or a thin type/signature stub for brand-new symbols) *before* it sees the Builder's implementation body.
- Pair different model families across the fence (for example, Claude Opus on `src/` paired with Gemini Neon on `tests/`, or vice versa) so distinct reasoning habits collide when the branches merge.

### 2. Executable Reference Models Over Wrapper Theater (`proptest-praxis` + `mutation-challenger`)
Agent-written unit and E2E suites tend to fail in two opposite ways: verbose wrapper DSLs that rename HTTP calls without testing concurrency, or magic-number assertions tuned after watching what the code emitted.

- **Compare against a dumb, obviously-right model:** check a complex SQL/cache/index path against a plain in-memory `Map` state machine or exact `BigInt` fraction math.
- **Test representation invariance (McKeeman differentials):** assert that processing audio in random `1..64`-sample host buffers matches one contiguous buffer bit-for-bit, or that decay times hold across `44.1 / 48 / 96 kHz`.
- **Exhaust small finite grids before rolling dice:** if a flag/state matrix has under ~2,000 fast combinations, enumerate all of them deterministically.
- **Challenge the suite in `/tmp`:** copy the tree into `/tmp` (`tar --exclude=./.git`) and inject a handful of realistic 1–3 line coupling slips (`<` vs. `<=`, unforwarded flags, partial rollback state). If the suite stays green on a bug that changes real public behavior, tighten the test rather than chasing line coverage.

### 3. Two Barrels on Bigger Reviews, One Engine for Every Review (`swarm/break-and-cut.js` + `code-review`)
If you tell a review swarm *"find bugs; ignore style,"* 4,000 lines of dead prototype scaffolding will sail through review untouched. On our own branches (`self`), run two explicit passes across vendors:
- **Break-It (3x skeptic refutation):** hunt reachable state, concurrency, numerical, allocation, or security bugs—then make three independent skeptics try to disprove every candidate against real callers so hallucinated edge cases get dropped.
- **Subtractive Scalpel (2x defense check):** hunt orphaned prototypes, premature next-PR plumbing, pass-through wrappers, and redundant test ceremony that can be deleted or co-located without losing shipped behavior.

The same refutation engine covers the other two directions review traffic flows. On a teammate's PR (`peer`), holster the Scalpel and run only the bug barrel, then draft surviving bugs in plain teammate voice checked by deterministic prose rules. On inbound comments against our PR (`claims`), three verifiers check each comment's premises against code and history before anyone writes a fix or a rebuttal: confident reviewers, human or Copilot, are wrong often enough to be worth refuting and right often enough to never dismiss unread.

### 4. `Spike -> Forge` Cadence (And Never Outsourcing Your Senses)
Exploratory spikes and production commits want opposite physics:
- **During a spike** (voicing a synth, lighting a WebGL scene, sketching UI flow), move fast and stay loose. Don't bog exploration down in ceremony—and don't outsource sensory taste to an agent's self-report. Listen to actual audio renders with your own ears, and inspect UI in isolated, muted browser profiles (`ui-validate`) so host permissions and speakers aren't ambushed.
- **When a spike earns permanent life (`Forge`),** pause new features for one strip-and-seal pass: cut the scaffolding that got you there, fix any AST leaks, and pin the real invariants before stacking the next layer on top.

### 5. Keep the Orchestrating Context Light
If a long-lived agent session is coordinating work across repositories:
- Keep coding runbooks on demand (`~/.omp/agent/skills`, `~/.claude/skills`, `~/.codex/skills`, or per-worker `--add-dir` on `agy`) rather than injecting them globally into every persistent chat turn.
- Keep raw multi-file edits and 60 KB tool dumps inside worktree workers or short filter scripts so the coordinating mind keeps clean headroom for architecture, taste, and conversation.

### 6. Solo or Spawn
A pile of twenty red failures looks like twenty tasks. The 20-file coupling test showed how often it is one: when failures share a mechanism, parallel Builders each patch their own file locally, and the branch collects divergent workarounds instead of one root-cause fix.

Before fanning out, ask: *"Could one edit fix all of these?"*
- **Shared mechanism → Solo.** Use 1 Builder on the root cause plus 1 independent, patch-blind Oracle. The fix is one diff; the proof is the whole red pile going green at once.
- **Disjoint work → Spawn.** Fan out parallel workers for independent Finding and Refutation (they read, they don't write), or for genuinely disjoint subsystems that share no files and no mechanism.
- **Unsure → Find first.** One cheap pass grouping failures by stack frame or first divergent assertion usually answers the question before any Builder starts.

---

## Skill Shelf by Moment

| Moment | Load |
|---|---|
| Before Turn 1 of any test-writing slice | `test-economy`, `proptest-praxis` |
| Hardening an all-green suite | `mutation-challenger`, `proptest-campaign` |
| Fixing a bug class, not one instance | `root-and-branch` |
| Seams mocks cannot see (PTY, OS, services, migrations, browsers) | `real-boundary`, `ui-validate` |
| Evidence-first audits | `security-audit`, `perf-audit` |
| Reviewing our branch, a teammate's PR, or inbound comments | `code-review` + `swarm/break-and-cut.js` |
| Writing for agents and maintainers | `write-plans`, `write-agent-prompts`, `write-reports` |
