//! CS Relay: the Craft Studio tunnel (`relay.cscloud.cyou:19100`) as an
//! alternative to e4mc — the same service the CS Launcher's `libcsrelay.so`
//! (pure C) talks to, ported byte-for-byte: a `HOST <name>` line, one yamux v0
//! connection whose streams carry the guests, the login-name door (player
//! limit, allowed/blocked names, kick) and the custom MOTD enforced here so a
//! refused guest never reaches the world. e4mc keeps working next to it; the
//! launcher picks one and falls back to the other.
//!
//! Pure std: one thread per job (relay demux, keepalive ping, one bridge per
//! guest), no async runtime, nothing that touches the Android runtime.
pub mod wire;
mod tunnel;

pub use tunnel::{State, Tunnel};
pub use wire::Policy;

/// The production relay, as the launcher's `CsRelayNative.DEFAULT_*`.
pub const DEFAULT_HOST: &str = "relay.cscloud.cyou";
pub const DEFAULT_PORT: u16 = 19100;