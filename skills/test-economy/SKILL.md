---
name: test-economy
description: "Preventive anti-bloat discipline for test Oracles and test authors, applied before the first test is written: zero test-local mini-frameworks, a rule of three for transport and fixture plumbing, one distinct fault class per test proven by a Red control, and a pre-commit self-compaction pass."
---

# Test economy: every test pays rent in killed bugs

Load this before Turn 1 of any test-writing slice, not after the suite is green. Headless agents left alone tend to grow the same four tumors:

- a 250-line file-local lexer or parser so a test can "read" a config the production code already parses;
- a `class TestAdvertiser` wrapper DSL that mirrors a production type field by field and renames its methods;
- a reflection shim that walks `Object.keys(module)` or `dir(module)` to find exports dynamically instead of importing them;
- twelve copy-pasted 6-line supertest chains (`request(app).post(...).set(...).send(...).expect(...)`) that differ in one field.

Asking the author to justify each one afterwards does not work. The same model that wrote the helper finds a plausible reason for it ("readability", "future reuse", "isolation"), and self-justification has no ground truth to fail against. Deletion and mutation equivalence do: if removing a block leaves the exact same set of mutants dead, it was rent-free ceremony, and no argument changes that number.

| Smell at review time | Replace before writing it |
|---|---|
| File-local lexer, tokenizer, or parser | The project's own parser, plus one direct assertion on the field under test |
| Wrapper or builder class mirroring a production type | The real type's public constructor with explicit literals |
| Export-reflection shim | A named import that breaks at import time when the contract moves |
| Copy-pasted request or seed chains | Inline under three call sites; one flat status-agnostic helper at three or more |
| Smoke test with no named bug class | Delete it, or name the class and show its Red control |

## 1. Zero test-local mini-frameworks

- **Import contracted symbols directly.** If the contract names `parseRoute`, `Advertiser`, or `apply_migration`, import it by name. Never discover exports by reflection, string lookup, or `require` loops; a renamed export should break the test at import time, loudly.
- **No mirrored types.** Never write builders, wrapper classes, or fluent helpers that shadow a production type's fields. Construct the real type through its public constructor or factory with explicit literals. A shadow type drifts from production silently and then asserts the drift.
- **Parse plain configs with the smallest direct predicate.** Need to check that a YAML job sets `queue: max`? Load it with the project's existing parser (or the standard library) and assert one field. A regex over one line beats a tokenizer; a tokenizer in a test file is always wrong.
- **No new test infrastructure inside a feature slice.** If the suite genuinely lacks a primitive (a clock seam, a temp database), say so in the handoff instead of inventing one in the test file.

## 2. Rule of three for transport and fixture plumbing

Duplication of plumbing is cheaper than the wrong abstraction, up to a point:

- **One or two call sites:** inline the request chain or seed. Two readable copies beat one clever helper.
- **Three or more call sites** repeating an HTTP chain, a DB seed, or a row lookup: extract exactly one flat helper.
  - It is **status-agnostic**: it returns the raw response or row and never calls `.expect(201)`, `assert`, or branches on outcome.
  - It is **flat**: plain function, positional or one options object, no class, no chaining, no default payload that hides the field under test.
  - Assertions stay at each call site: the `201`, `400`, `404`, the payload field, the row count. A reader of any single test sees what it proves without opening the helper.

```ts
const post = (path: string, body: object) => request(app).post(path).set(auth).send(body)

const res = await post('/ads', { budget: -1 })
expect(res.status).toBe(400)
expect(res.body.error).toBe('budget_negative')
```

## 3. Fault-class uniqueness (the deletion test)

Every test block must name, in its title or a one-line comment, the distinct production bug class it kills: "rejects negative budget", "rollback leaves no orphan row", "second writer sees 409". Then prove it:

- **Red negative control:** run the new test against `<base>` (before the fix) and watch it fail for the named reason, or flip the guarded line in a `/tmp` copy (`<` to `<=`, drop the rollback, unforward the flag) and watch it fail there. A test that stays green under its own named mutation kills nothing.
- **Deletion test:** for each block, ask what would survive if it were deleted. If the remaining suite still kills the exact same bug classes and mutants, delete the block. Overlap across the unit, integration, and E2E layers counts as duplication too.
- **No padding.** Never add tautological smoke tests (`expect(app).toBeDefined()`, "module loads", `is_ok() || is_err()`), tests that echo a struct back, or magic-number assertions tuned after watching what the code emitted. Use `mutation-challenger` when the fault classes are not obvious.

## 4. Pre-commit self-compaction pass

Before committing, look at what the slice actually costs a reviewer:

```sh
git diff --stat <base> -- '*test*' '*spec*' tests/
```

- Collapse duplicate setup chains that crossed the rule-of-three line while you were writing.
- Inline helpers that ended up with one caller.
- Merge blocks that the deletion test showed kill the same class, keeping every distinct assertion.
- Never drop an assertion to shrink the diff; compaction removes plumbing, not proof.

Report in the handoff: test blocks added, the bug class each one kills, and the Red control used for each (`<base>` run or `/tmp` flip).
