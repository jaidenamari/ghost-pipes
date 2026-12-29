---
name: code-review
description: "Run and wire the three tails of swarm/break-and-cut.js on SwarmBase: self (bug refutation + Subtractive Scalpel on our own branch), peer (bug-only review of a teammate's PR drafted in plain voice), and claims (cross-vendor verification of inbound human and Copilot comments on our PR)."
---

# Code review: three tails, one refutation engine

Single-model review fails in two directions: it hallucinates edge cases nobody can reach, and it believes every confident inbound comment. `swarm/break-and-cut.js` fixes both the same way. Candidates come from one agent, verdicts come from three independent agents across model families, and only a 2-of-3 majority survives. The three modes differ only in where candidates come from and what the output feeds.

| Mode | When | Candidates | Barrels | Output feeds |
|---|---|---|---|---|
| `self` (default) | Our branch, before opening the PR or at `Spike -> Forge` | Bug Finder + Subtractive Scalpel per target slice | 3x bug refuters, 2x cut defenders | Our own fix-up commits |
| `peer` | A teammate's PR | Bug Finder per changed slice, diff-scoped | 3x bug refuters, then one Writer | A pending GitHub review |
| `claims` | Inbound comments on our PR | The comments themselves | 3x premise verifiers per claim | Fixes, thread replies, thread resolves |

Run it with SwarmBase's `run` tool: pass the file contents as `script` and the mode's inputs as `args`. The script uses top-level `return`, which SwarmBase wraps in an async function, so a bare `node --check` on the file reports `Illegal return statement` by design. Set `monorepo: true` to keep every agent on `omp` when the other vendor cannot see the checkout.

## Tail 1: `self`

```js
args = { dir, targets: ['crates/gp/src/gate.rs', 'tests/gate_laws.rs'], scope, domainLaws }
```

The return shape is unchanged from the two-barrel deck: `{ summary, bugs, cuts, missingLaws, refutedBugs, refutedCuts, unverified, failedTargets }`. Fix every entry in `bugs`, apply every entry in `cuts` (a cut needs both defenders to fail to save it), and hand `missingLaws` to the Oracle lane. Pair with `test-economy` when the cuts land in test files.

## Tail 2: `peer`

```js
args = { mode: 'peer', dir, targets, base: 'origin/main', scope, domainLaws, voiceNote: 'short, direct, no hedging' }
```

- Only the bug barrel runs. The Scalpel stays holstered on teammates' PRs: style, naming, and structure opinions are theirs to own, and a bot lecturing about wrappers burns goodwill that real bugs need.
- Finders read `git diff <base>...HEAD` and report only defects the diff introduces or exposes. Check out the PR head in `dir` first.
- Zero upheld bugs returns `verdict: 'APPROVE'` with an empty body and `stagePayload: null`. Approve only when `failedTargets` and `unverified` are both empty too; otherwise a slice went unreviewed, so read those by hand.
- Upheld bugs go to a read-only Writer that drafts `{ reviewBody, comments: [{ path, line, severity, body }] }` and the result returns `verdict: 'COMMENT'`. Peer mode never emits `REQUEST_CHANGES`: a machine-drafted block overrides the conversation with your teammate, and whether to block is a human call.

The Writer obeys the same compiled prose rules a draft-review stager enforces, and a deterministic JS post-check re-runs them before returning:

- 1-3 plain sentences per comment, at most 450 characters of prose (the Writer aims for 420), counted outside `suggestion` blocks.
- No review labels up front (`nit:`, `Bug:`, `**High:**`, `[Blocking]`), no bold, headings, quotes, bullet lists, or numbered lists.
- No em dash and no spaced double hyphen.
- At most one inline backtick pair, wrapping one identifier of 32 characters or fewer with no spaces.
- No fenced code except an unindented `suggestion` block.
- No line citations ("on line 42", "store.ts:42"); the comment is already anchored.
- Top-level body is empty or specific; compliment openers, "Overall, this PR", "This PR introduces", and overview headers are rejected.

A comment that fails the check, and the same finding in teammate voice:

```text
**Bug (High):** On line 42 — `retryQueue.push(job)` runs before `lock.acquire()`:
- race between workers
- duplicate execution
```

```text
This pushes the job before the lock is held, so two workers that drain an empty queue at the same moment both enqueue it and the job runs twice. Taking the lock first, or checking membership inside it, closes the window.
```

The post-check repairs what it safely can (em dashes become commas in prose only, never inside `suggestion` code; an over-budget single-paragraph comment is trimmed to whole sentences) and lists every repair and remaining violation in `voiceWarnings`. Treat a non-empty `voiceWarnings` as a stop: edit those comments by hand before staging.

`stagePayload` is `{ body, comments: [{ path, line, body }] }`, the shape GitHub's create-review endpoint takes without an `event` (which leaves the review `PENDING`):

```sh
jq '.stagePayload' result.json | gh api repos/{owner}/{repo}/pulls/{n}/reviews --input -
```

Read the pending review in the GitHub UI, then submit it yourself.

## Tail 3: `claims`

```js
args = { mode: 'claims', dir, base: 'origin/main', claims: [{ id, author, file, line, body }] }
```

Build `claims` from `gh api repos/{owner}/{repo}/pulls/{n}/comments` (use the review thread node ID as `id` if you plan to resolve through GraphQL). Each claim gets three verifiers that list the claim's factual premises and check each one against real code, types, SQL migrations, and `base...HEAD` history. A verifier refutes only with concrete evidence: a false premise, an unreachable path, or behavior that predates the PR unchanged.

Each judged claim carries `votes`, `upheld`, the strongest upheld `severity`, `reasons`, `fixHints`, and `bot` (true for Copilot and `[bot]` authors).

- `upheldClaims` (2+ uphold): real defects. Fix them with the `fixHints` as a starting point, then reply on human threads with what changed. Severity `none` means the premises hold but nothing breaks; take it or decline it in one sentence.
- `refutedClaims` (2+ refute): on `bot` threads, resolve silently. On human threads, reply with a 2-sentence factual receipt built from the strongest `reason` (what the code actually does, and where), then let the human resolve.
- `unverifiedClaims` (tie or failed verifiers): read these yourself before replying. Never resolve a tie.

## Wiring rules

- Run each tail from a clean worktree at the commit under review; verifiers read files, not the PR description.
- Never paste raw verifier `reasons` into a thread. They are evidence for you, not prose for a teammate.
- Re-run `claims` after pushing fixes for a new round of comments; earlier verdicts are tied to the old HEAD.
