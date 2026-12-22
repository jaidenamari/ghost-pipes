//! Ghost Pipes core: the parts of `gp` that are pure enough to be specified by property tests.
//!
//! - [`cartridge`]: the typed schema v1 of `cartridge.toml` and its strict parser.
//! - [`paths`]: containment of repo-relative paths under the repo root.
//! - [`policy`]: which paths a caged program may write.
//! - [`seatbelt`]: a [`Policy`] as a macOS `sandbox-exec` profile.
//! - [`seal`]: protected paths made read-only by their mode bits, and restored.

pub mod cartridge;
pub mod paths;
pub mod policy;
pub mod seal;
pub mod seatbelt;

pub use policy::{Layout, Phase, Policy, PolicyError, Tier, build_policy};
pub use seal::{SealError, SealManifest, seal_paths, unseal_paths};
pub use seatbelt::{SeatbeltError, compile_sbpl};
