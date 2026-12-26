# <Project Name>

One-sentence description of what this repository builds and owns.

> Keep `CLAUDE.md` as a 1-line `@AGENTS.md` pointer so every harness reads one contract.

## Commands

| Purpose | Command |
| --- | --- |
| Build | `<build command>` |
| Test | `<test command>` |
| Lint / Format | `<lint & format command>` |

## Layout

| Path | Owns |
| --- | --- |
| `<src/>` | Core domain logic and public boundaries |
| `<tests/>` | Promise-based contract and boundary tests |

## Laws

- **Poke the real artifact**: Run the real CLI/UI/service boundary before claiming done.
- **Promise-based tests**: Every test guards a named contract; delete temporary proofs before commit.
- **One clean tree (`ΔConcepts <= 0`)**: Extend existing modules; zero bare `TODO`s, changelog comments, sleep-polls, or scratch files.
