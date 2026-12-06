//! Thread-safe snapshot of the two implemented CS host poll flags.
//! The other bits (skin, microphone) stay unset until actually implemented.
use std::sync::atomic::{AtomicI32, Ordering};

const CAPTURED: i32 = 1;
const TEXT_FOCUSED: i32 = 2;
static FLAGS: AtomicI32 = AtomicI32::new(0);

/// Publish after a game input frame. Called only from the game thread.
pub fn publish(captured: bool, text_focused: bool) {
    let flags = if captured { CAPTURED } else { 0 } | if text_focused { TEXT_FOCUSED } else { 0 };
    FLAGS.store(flags, Ordering::Release);
}
/// Called on the Android UI thread. This is a snapshot, not an event queue.
pub fn poll() -> i32 { FLAGS.load(Ordering::Acquire) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn state_bits_are_snapshots_and_no_unsupported_bits_are_set() {
        publish(false, false); assert_eq!(poll(), 0);
        publish(true, false); assert_eq!(poll(), 1);
        publish(true, true); assert_eq!(poll(), 3);
        publish(false, true); assert_eq!(poll(), 2);
        publish(false, false); assert_eq!(poll(), 0);
    }
}
