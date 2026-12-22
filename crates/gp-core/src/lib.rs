//! Ghost Pipes core: the parts of `gp` that are pure enough to be specified by property tests.
//!
//! - [`cartridge`]: the typed schema v1 of `cartridge.toml` and its strict parser (slice `M1.2`).
//! - [`paths`]: repo-relative path containment for every path a cartridge names (slice `M1.3`).

pub mod cartridge;
pub mod paths;
