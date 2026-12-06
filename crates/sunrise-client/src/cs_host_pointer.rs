//! Bounded pointer input from the CS Launcher overlay to the Android game loop.
//!
//! This handles pointer events only. It is not the complete CS host bridge.
use std::collections::VecDeque;

const CAPACITY: usize = 512;
const BUTTONS: u8 = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Cursor(f64, f64),
    Look(f64, f64),
    Button(u8, bool),
    Scroll(f32, f32),
}

#[derive(Default)]
pub struct PointerQueue {
    events: VecDeque<Event>,
}

impl PointerQueue {
    pub fn push(&mut self, event: Event) {
        let valid = match event {
            Event::Cursor(x, y) | Event::Look(x, y) => x.is_finite() && y.is_finite(),
            Event::Scroll(x, y) => x.is_finite() && y.is_finite(),
            Event::Button(button, _) => button < BUTTONS,
        };
        if !valid { return; }
        // Never lose a release on saturation: drop the backlog, release every
        // host button, then accept the latest event. A release for a button
        // that was not pressed is harmless; a missing release can stick it.
        if self.events.len() >= CAPACITY {
            self.release_all();
        }
        self.events.push_back(event);
    }

    pub fn release_all(&mut self) {
        self.events.clear();
        for button in 0..BUTTONS {
            self.events.push_back(Event::Button(button, false));
        }
    }

    pub fn drain(&mut self) -> Vec<Event> {
        self.events.drain(..).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_overlay_event_order() {
        let mut q = PointerQueue::default();
        let events = [Event::Cursor(10.0, 20.0), Event::Button(0, true), Event::Look(1.5, -2.0), Event::Button(0, false), Event::Scroll(0.0, 1.0)];
        for event in events { q.push(event); }
        assert_eq!(q.drain(), events);
        assert!(q.drain().is_empty());
    }

    #[test]
    fn invalid_or_non_finite_input_is_ignored() {
        let mut q = PointerQueue::default();
        q.push(Event::Cursor(f64::NAN, 0.0));
        q.push(Event::Look(0.0, f64::INFINITY));
        q.push(Event::Scroll(f32::INFINITY, 0.0));
        q.push(Event::Button(5, true));
        assert!(q.drain().is_empty());
    }

    #[test]
    fn overflow_releases_all_before_accepting_fresh_input() {
        let mut q = PointerQueue::default();
        q.push(Event::Button(0, true));
        for _ in 1..CAPACITY { q.push(Event::Look(1.0, 0.0)); }
        q.push(Event::Button(0, false));
        let events = q.drain();
        assert_eq!(events.len(), BUTTONS as usize + 1);
        for b in 0..BUTTONS { assert_eq!(events[b as usize], Event::Button(b, false)); }
        assert_eq!(events.last(), Some(&Event::Button(0, false)));
    }

    #[test]
    fn lifecycle_release_clears_queued_presses() {
        let mut q = PointerQueue::default();
        q.push(Event::Button(1, true));
        q.release_all();
        assert_eq!(q.drain(), (0..BUTTONS).map(|b| Event::Button(b, false)).collect::<Vec<_>>());
    }
}
