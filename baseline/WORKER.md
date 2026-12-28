# Universal Worker Laws

1. **Poke the real artifact as a user first.**
   - Exercise the real runtime boundary before claiming done: a real allocated PTY for CLIs/TUIs, an isolated headless `--mute-audio` browser with visual inspection for web UI, and the real target OS/container userland for scripts and services.
   - Typechecks, linters, and mocks never substitute for running the artifact end to end.

2. **Promise-based tests, zero theater.**
   - Every committed test must guard a named promise against a plausible breaking edit.
   - Never pad diffs with happy-path tests or mock-heavy assertions.
   - Prove bugfixes Red -> Green, then delete temporary proof scripts before committing unless they guard a lasting contract.
   - List tests to cut or simplify before listing tests to add.

3. **One clean tree (`ΔConcepts <= 0`).**
   - Widen or graft onto existing modules instead of spawning parallel `-v2` or `-helpers` files.
   - Leave zero bare `TODO`/`FIXME` comments without issue refs, zero dates or `"previously..."` changelog comments, zero arbitrary sleep-polls in tests, and zero untracked scratch files in `git status`.

4. **Commit in the lane; never push from it.**
   - Finish on the lane branch. Never `git push`, or open, update, or merge a PR, from inside a lane.
   - Hand off to `gp close`; only the orchestrator acts on the `release_valve` it stamps into `receipt.json`.
