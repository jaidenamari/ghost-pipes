//! Ghost Pipes core: the parts of `gp` that are pure enough to be specified by property tests.
//!
//! - [`cartridge`]: the typed schema v1 of `cartridge.toml` and its strict parser.
//! - [`paths`]: containment of repo-relative paths under the repo root.

pub mod cartridge;
pub mod paths;
