//! Horizon's mods (`docs/mods.md`): WebAssembly components written against
//! `crates/horizon-mod-sdk/wit/horizon.wit`, each in its own sandbox with
//! no file, network or clock access, a memory cap and a time budget per
//! call. A mod that traps or overruns is turned off; the game goes on.
//!
//! Nothing here runs unless a mod is installed and turned on: an empty
//! [`Mods`] makes no engine and every hook returns at once.
pub mod api_level;
#[cfg(feature = "runtime")]
pub mod commands;
pub mod content;
pub mod cs_registry;
#[cfg(feature = "index")]
pub mod index;
pub mod manifest;
pub mod modpack;
#[cfg(feature = "runtime")]
mod runtime;
#[cfg(feature = "sunrise-registry")]
pub mod smod_inspect;
#[cfg(feature = "sunrise-registry")]
pub mod sunrise_content;
#[cfg(feature = "sunrise-registry")]
pub mod sunrise_registry;
#[cfg(feature = "runtime")]
pub mod testing;
/// The new-ABI host (`api = "0.2"`): dylink groups over the Wire transport,
/// beside the 0.1 component runtime in `runtime`.
#[cfg(feature = "runtime")]
pub mod wasm2;

pub use content::Content;
pub use manifest::{Capability, Manifest, Package, Side, find};
#[cfg(feature = "runtime")]
pub use runtime::*;
