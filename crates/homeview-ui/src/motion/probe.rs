//! Frame timing for `--bench`: when each frame was drawn, and whether something was moving.
//!
//! Switched off unless a benchmark is running, in which case every drawn frame adds one
//! entry to a list the benchmark reads between transitions.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

static ON: AtomicBool = AtomicBool::new(false);
static MOVING: AtomicBool = AtomicBool::new(false);
static FRAMES: Mutex<Vec<(Instant, bool)>> = Mutex::new(Vec::new());

pub fn enable() {
    ON.store(true, Ordering::Relaxed);
}

/// Something that moves on its own (a sliding panel) was drawn in this frame.
pub fn mark_moving() {
    if ON.load(Ordering::Relaxed) {
        MOVING.store(true, Ordering::Relaxed);
    }
}

/// A frame has been drawn. `moving` says whether a transition was under way.
pub fn frame(moving: bool) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    let moving = MOVING.swap(false, Ordering::Relaxed) || moving;
    if let Ok(mut frames) = FRAMES.lock() {
        frames.push((Instant::now(), moving));
    }
}

/// The frames drawn since the last call.
pub fn take() -> Vec<(Instant, bool)> {
    FRAMES
        .lock()
        .map(|mut frames| std::mem::take(&mut *frames))
        .unwrap_or_default()
}

/// What one transition's frames say about how smooth it was.
#[derive(Debug, Clone, PartialEq)]
pub struct Pacing {
    /// Milliseconds from the tap to the first frame that shows movement.
    pub first_frame_ms: f32,
    /// Frames drawn while the transition was moving.
    pub frames: usize,
    pub median_ms: f32,
    pub worst_ms: f32,
    /// Share of frames that took more than one and a half times the median, 0 to 1.
    pub late_share: f32,
}

/// Works out the pacing of a transition that was started at `tapped`.
pub fn pacing(tapped: Instant, frames: &[(Instant, bool)]) -> Option<Pacing> {
    let moving: Vec<Instant> = frames
        .iter()
        .filter(|(at, moving)| *moving && *at >= tapped)
        .map(|(at, _)| *at)
        .collect();
    let first = *moving.first()?;
    let mut gaps: Vec<f32> = moving
        .windows(2)
        .map(|pair| pair[1].duration_since(pair[0]).as_secs_f32() * 1000.0)
        .collect();
    if gaps.is_empty() {
        return None;
    }
    let worst = gaps.iter().copied().fold(0.0, f32::max);
    gaps.sort_by(f32::total_cmp);
    let median = gaps[gaps.len() / 2];
    let late = gaps.iter().filter(|gap| **gap > median * 1.5).count();
    Some(Pacing {
        first_frame_ms: first.duration_since(tapped).as_secs_f32() * 1000.0,
        frames: moving.len(),
        median_ms: median,
        worst_ms: worst,
        late_share: late as f32 / gaps.len() as f32,
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn pacing_counts_only_moving_frames_after_the_tap() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let frames = [
            (at(0), false),
            (at(10), true),
            (at(27), true),
            (at(44), true),
            (at(94), true),
            (at(111), true),
            (at(300), false),
        ];
        let pacing = pacing(at(5), &frames).unwrap();
        assert_eq!(pacing.frames, 5);
        assert!((pacing.first_frame_ms - 5.0).abs() < 0.01);
        assert!((pacing.median_ms - 17.0).abs() < 0.01);
        assert!((pacing.worst_ms - 50.0).abs() < 0.01);
        assert!((pacing.late_share - 0.25).abs() < 0.001);

        assert_eq!(
            super::pacing(at(5), &[(at(1), true), (at(400), false)]),
            None
        );
    }
}
