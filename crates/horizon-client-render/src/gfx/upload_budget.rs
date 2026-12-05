//! Frame-local terrain transfer scheduling. This does not change view distance,
//! simulation rate or mesh quality. One oversized section may always advance.
use std::time::Duration;

/// Keep the nearest sections at the end for `pop`. Removing entries and
/// popping uploads preserve this ordering, so a stationary backlog only needs
/// re-sorting when fresh meshes arrive or the player enters a new column.
/// Returns whether a sort was needed (also useful for regression tests).
pub fn order_pending<T>(
    pending: &mut [((i32, i32, i32), T)],
    centre: (i32, i32),
    sorted_centre: &mut Option<(i32, i32)>,
    added: bool,
) -> bool {
    if pending.is_empty() {
        *sorted_centre = None;
        return false;
    }
    if !added && *sorted_centre == Some(centre) {
        return false;
    }
    pending.sort_unstable_by_key(|(key, _)| {
        let dx = i64::from(key.0) - i64::from(centre.0);
        let dz = i64::from(key.2) - i64::from(centre.1);
        std::cmp::Reverse(i128::from(dx) * i128::from(dx) + i128::from(dz) * i128::from(dz))
    });
    *sorted_centre = Some(centre);
    true
}

pub struct UploadBudget {
    count_limit: usize,
    byte_limit: u64,
    time_limit: Option<Duration>,
    count: usize,
    bytes: u64,
}
impl UploadBudget {
    /// Use a little of the previous frame's GPU/display wait when there is
    /// headroom, without turning a slow frame into an unlimited upload batch.
    pub fn with_wait(count_limit: usize, byte_limit: u64, mobile: bool, wait: Duration) -> Self {
        let mut budget = Self::new(count_limit, byte_limit, mobile);
        if mobile {
            budget.time_limit =
                Some((wait / 4).clamp(Duration::from_millis(2), Duration::from_millis(8)));
        }
        budget
    }
    pub fn new(count_limit: usize, byte_limit: u64, mobile: bool) -> Self {
        Self {
            count_limit,
            byte_limit: match (byte_limit, mobile) {
                (0, true) => 8 << 20,
                (bytes, true) => bytes.min(8 << 20),
                (bytes, false) => bytes,
            },
            time_limit: mobile.then_some(Duration::from_millis(2)),
            count: 0,
            bytes: 0,
        }
    }
    pub fn allows(&self, bytes: u64, elapsed: Duration) -> bool {
        self.count == 0
            || ((self.count_limit == 0 || self.count < self.count_limit)
                && (self.byte_limit == 0 || self.bytes.saturating_add(bytes) <= self.byte_limit)
                && self.time_limit.is_none_or(|limit| elapsed < limit))
    }
    pub fn record(&mut self, bytes: u64) {
        self.count += 1;
        self.bytes = self.bytes.saturating_add(bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_order_updates_only_when_needed() {
        let mut centre = None;
        let mut pending = vec![((2, 0, 0), ()), ((0, 0, 0), ()), ((5, 0, 0), ())];
        assert!(order_pending(&mut pending, (0, 0), &mut centre, true));
        assert_eq!(pending.pop().unwrap().0, (0, 0, 0));
        assert!(!order_pending(&mut pending, (0, 0), &mut centre, false));
        // A filtered stale item doesn't disturb the order.
        pending.retain(|(key, _)| key.0 != 5);
        assert!(!order_pending(&mut pending, (0, 0), &mut centre, false));
        pending.push(((1, 0, 0), ()));
        assert!(order_pending(&mut pending, (0, 0), &mut centre, true));
        assert_eq!(pending.last().unwrap().0, (1, 0, 0));
        assert!(order_pending(&mut pending, (2, 0), &mut centre, false));
        assert_eq!(pending.last().unwrap().0, (2, 0, 0));
        pending.clear();
        assert!(!order_pending(&mut pending, (2, 0), &mut centre, false));
        assert_eq!(centre, None);
        // Extreme coordinates must not overflow while ranking.
        pending.extend([((i32::MIN, 0, i32::MIN), ()), ((i32::MAX, 0, i32::MAX), ())]);
        assert!(order_pending(
            &mut pending,
            (i32::MAX, i32::MAX),
            &mut centre,
            true
        ));
        assert_eq!(pending.last().unwrap().0, (i32::MAX, 0, i32::MAX));
    }
    #[test]
    fn incremental_order_matches_full_resort_across_queue_changes() {
        let mut seed = 7u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed
        };
        let mut sorted_centre = None;
        let mut pending = Vec::new();
        let mut centre = (0, 0);
        for step in 0..2000 {
            if step % 11 == 0 {
                centre = ((next() % 40) as i32 - 20, (next() % 40) as i32 - 20);
            }
            // Unloads or replacement filtering remove a subsequence.
            if step % 7 == 0 {
                pending.retain(|(key, _): &((i32, i32, i32), ())| key.0 % 5 != 0);
            }
            let added = step % 3 == 0;
            if added {
                let key = ((next() % 100) as i32 - 50, 0, (next() % 100) as i32 - 50);
                pending.push((key, ()));
            }
            order_pending(&mut pending, centre, &mut sorted_centre, added);
            let distance = |key: (i32, i32, i32)| {
                (i64::from(key.0) - i64::from(centre.0)).pow(2)
                    + (i64::from(key.2) - i64::from(centre.1)).pow(2)
            };
            if let Some((nearest, _)) = pending.last() {
                let expected = pending.iter().map(|(key, _)| distance(*key)).min().unwrap();
                assert_eq!(distance(*nearest), expected, "step {step}");
            }
            if step % 4 == 0 {
                pending.pop();
            }
        }
    }

    #[test]
    fn mobile_stops_a_backlog_without_starving_large_sections() {
        let mut budget = UploadBudget::new(0, 0, true);
        assert!(budget.allows(20 << 20, Duration::from_secs(1)));
        budget.record(20 << 20);
        assert!(!budget.allows(1, Duration::ZERO));
        let next_frame = UploadBudget::new(0, 0, true);
        assert!(next_frame.allows(20 << 20, Duration::ZERO));
    }
    #[test]
    fn elapsed_work_yields_even_with_small_meshes() {
        let mut budget = UploadBudget::new(0, 0, true);
        budget.record(32);
        assert!(budget.allows(32, Duration::from_millis(1)));
        assert!(!budget.allows(32, Duration::from_millis(2)));
    }
    #[test]
    fn gpu_wait_adds_bounded_headroom() {
        let mut budget = UploadBudget::with_wait(0, 0, true, Duration::from_millis(40));
        budget.record(32);
        assert!(budget.allows(32, Duration::from_millis(6)));
        assert!(!budget.allows(32, Duration::from_millis(8)));
    }
    #[test]
    fn user_limits_remain_stricter_and_desktop_unlimited_is_unchanged() {
        let mut count = UploadBudget::new(1, 0, true);
        count.record(8);
        assert!(!count.allows(8, Duration::ZERO));
        let mut bytes = UploadBudget::new(0, 64, true);
        bytes.record(32);
        assert!(!bytes.allows(33, Duration::ZERO));
        let mut desktop = UploadBudget::new(0, 0, false);
        desktop.record(1 << 30);
        assert!(desktop.allows(1 << 30, Duration::from_secs(30)));
    }
}
