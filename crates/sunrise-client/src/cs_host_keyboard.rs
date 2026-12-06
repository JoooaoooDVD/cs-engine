//! Bounded CS overlay key and committed-text queue. It is not a complete host bridge.
use std::collections::VecDeque;

const CAPACITY: usize = 512;
const MAX_TOKEN_BYTES: usize = 96;
const MAX_TEXT_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Key(String, bool),
    Text(String),
    /// The consumer releases every key it previously applied, including keys
    /// whose release was lost because the queue saturated.
    ReleaseAll,
}

#[derive(Default)]
pub struct KeyboardQueue { events: VecDeque<Event> }

impl KeyboardQueue {
    pub fn key(&mut self, token: String, down: bool) {
        if token.len() > MAX_TOKEN_BYTES || !token.starts_with("key.keyboard.")
            || !token.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.') { return; }
        self.push(Event::Key(token, down));
    }
    pub fn text(&mut self, text: String) {
        if text.is_empty() || text.len() > MAX_TEXT_BYTES || text.contains('\0') { return; }
        self.push(Event::Text(text));
    }
    fn push(&mut self, event: Event) {
        if self.events.len() >= CAPACITY { self.release_all(); }
        self.events.push_back(event);
    }
    pub fn release_all(&mut self) {
        self.events.clear();
        self.events.push_back(Event::ReleaseAll);
    }
    pub fn drain(&mut self) -> Vec<Event> { self.events.drain(..).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_and_unicode_text_keep_their_order() {
        let mut q = KeyboardQueue::default();
        q.key("key.keyboard.w".into(), true);
        q.text("हैलो 😀".into());
        q.key("key.keyboard.w".into(), false);
        assert_eq!(q.drain(), [Event::Key("key.keyboard.w".into(), true), Event::Text("हैलो 😀".into()), Event::Key("key.keyboard.w".into(), false)]);
        assert!(q.drain().is_empty());
    }
    #[test]
    fn rejects_invalid_or_large_input_without_partial_utf8() {
        let mut q = KeyboardQueue::default();
        q.key("cs:exit".into(), true);
        q.key(format!("key.keyboard.{}", "a".repeat(100)), true);
        q.key("key.keyboard.W".into(), true);
        q.text("\0".into());
        q.text("😀".repeat(MAX_TEXT_BYTES / 4 + 1));
        assert!(q.drain().is_empty());
    }
    #[test]
    fn overflow_forces_consumer_to_release_old_keys() {
        let mut q = KeyboardQueue::default();
        for _ in 0..CAPACITY { q.key("key.keyboard.w".into(), true); }
        q.key("key.keyboard.w".into(), false);
        assert_eq!(q.drain(), [Event::ReleaseAll, Event::Key("key.keyboard.w".into(), false)]);
    }
    #[test]
    fn explicit_release_discards_queued_input() {
        let mut q = KeyboardQueue::default();
        q.key("key.keyboard.w".into(), true);
        q.text("draft".into());
        q.release_all();
        assert_eq!(q.drain(), [Event::ReleaseAll]);
    }
}
