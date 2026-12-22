# Ghost Pipes Repository Standards

1. **Zero Self-Referential Build Scaffolding in Product Files**:
   - `README.md`, `crates/*/src/**`, and `crates/*/tests/**` must read like a timeless, refined open-source Rust project (`ripgrep`, `jj`, `tokio`).
   - NEVER reference milestone or slice numbers (`M1.1`, `M1.2`, `slice`), workflow phases (`Phase A`, `Phase B`, `oracle for slice...`), or construction meta-commentary (`"There is no gp binary yet"`, `"stubbed for builder"`) inside `README.md`, `src/`, or `tests/`.
   - Document **domain behavior, types, and invariants** directly. Keep milestone/slice tracking strictly inside `.chainlink`, `docs/ROADMAP.md`, and `docs/CHRONICLE.md`.
2. **Public-Repo Hygiene**:
   - Include zero private company names, internal hostnames, employee names, or proprietary repo names anywhere in commits, code, tests, or docs.
   - Use repo-local git author (`lessthanthreepc@gmail.com`) and omit `Co-Authored-By` or AI trailers from commit messages.
3. **Neutral POSIX Conformance Vocabulary**:
   - Frame boundary and containment properties in standard systems/refinement terminology (`path_containment_invariants`, `tier_write_bounds`, `readonly_mode_preservation`).
4. **Rust Craft**:
   - Zero `unwrap()` / `expect()` in library error paths; all `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo fmt --all -- --check` gates must pass cleanly.
