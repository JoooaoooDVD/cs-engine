//! Isolated CPU microbenchmark, not a game or phone FPS benchmark.
//! Run: rustc -O --edition 2024 tools/bench_upload_order.rs -o /tmp/bench-upload && /tmp/bench-upload
#[allow(dead_code)]
#[path = "../crates/horizon-client-render/src/gfx/upload_budget.rs"]
mod upload_budget;

use std::{hint::black_box, time::Instant};

fn main() {
    const N: i32 = 4096;
    const FRAMES: usize = 3000;
    let mut pending: Vec<_> = (0..N)
        .map(|i| (((i * 7919 % 257) - 128, 0, (i * 3571 % 257) - 128), ()))
        .collect();
    let centre = (0, 0);
    let mut sorted_centre = None;
    upload_budget::order_pending(&mut pending, centre, &mut sorted_centre, true);
    let mut before = pending.clone();
    let started = Instant::now();
    for _ in 0..FRAMES {
        black_box(&mut before).sort_unstable_by_key(|(k, _)| {
            std::cmp::Reverse((k.0 - centre.0).pow(2) + (k.2 - centre.1).pow(2))
        });
    }
    let original = started.elapsed();
    let started = Instant::now();
    for _ in 0..FRAMES {
        black_box(upload_budget::order_pending(
            black_box(&mut pending),
            black_box(centre),
            black_box(&mut sorted_centre),
            false,
        ));
    }
    let optimized = started.elapsed();
    println!("Stationary backlog: {N} entries, {FRAMES} iterations");
    println!("Original repeated sort: {original:?}; conditional ordering: {optimized:?}");
    println!("Only ordering is measured; queue filtering, mesh uploads and GPU work are excluded.");
}
