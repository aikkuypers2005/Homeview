//! Slow background movement: the glow behind the Home Screen and the Weather sky.
//!
//! These redraw themselves a few times a second instead of on every frame, and only while
//! they are on screen. How often is decided by the graphics level.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use super::clock;

static TICK_MILLIS: AtomicU32 = AtomicU32::new(33);

/// Sets how often backgrounds redraw.
pub fn set_tick(interval: Duration) {
    TICK_MILLIS.store(
        interval.as_millis().clamp(8, 1000) as u32,
        Ordering::Relaxed,
    );
}

/// How long a background waits before it redraws.
pub fn tick() -> Duration {
    Duration::from_millis(u64::from(TICK_MILLIS.load(Ordering::Relaxed)))
}

// How much smaller than the screen each background is drawn before being stretched over it.
static AURA_DIVISOR: AtomicU32 = AtomicU32::new(2);
static SKY_DIVISOR: AtomicU32 = AtomicU32::new(1);

/// Sets how small the backgrounds are drawn: 1 is full size, 2 is half as wide and high.
pub fn set_detail(aura_divisor: u32, sky_divisor: u32) {
    AURA_DIVISOR.store(aura_divisor.clamp(1, 8), Ordering::Relaxed);
    SKY_DIVISOR.store(sky_divisor.clamp(1, 8), Ordering::Relaxed);
}

pub fn aura_divisor() -> u32 {
    AURA_DIVISOR.load(Ordering::Relaxed)
}

pub fn sky_divisor() -> u32 {
    SKY_DIVISOR.load(Ordering::Relaxed)
}

/// The clock starts again after this many seconds so it never loses precision.
const WRAP_SECS: f32 = 21_600.0;
/// The longest step taken in one go. A background that was out of sight carries on from
/// where it stopped instead of jumping ahead.
const LONGEST_STEP_SECS: f64 = 0.1;

/// A clock that only runs while its owner is being drawn and is meant to move.
#[derive(Debug, Default, Clone, Copy)]
pub struct RunningClock {
    seconds: f32,
    last_frame: Option<f64>,
}

impl RunningClock {
    /// Call once per drawn frame. Returns the seconds since the previous frame; the clock
    /// itself only moves on when `moving`.
    pub fn step(&mut self, moving: bool) -> f32 {
        self.step_at(clock::now(), moving)
    }

    fn step_at(&mut self, now: f64, moving: bool) -> f32 {
        let elapsed = self.last_frame.map_or(0.0, |last| {
            (now - last).clamp(0.0, LONGEST_STEP_SECS) as f32
        });
        self.last_frame = Some(now);
        if moving {
            self.seconds = (self.seconds + elapsed) % WRAP_SECS;
        }
        elapsed
    }

    pub fn seconds(&self) -> f32 {
        self.seconds
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_runs_only_while_moving_and_never_jumps_ahead() {
        let mut clock = RunningClock::default();
        assert_eq!(
            clock.step_at(10.0, true),
            0.0,
            "the first frame has no past"
        );
        assert!((clock.step_at(10.05, true) - 0.05).abs() < 1e-6);
        assert!((clock.seconds() - 0.05).abs() < 1e-6);

        // Held still: time passes, the clock does not.
        clock.step_at(10.09, false);
        assert!((clock.seconds() - 0.05).abs() < 1e-6);

        // Out of sight for a minute: it carries on, it does not leap.
        clock.step_at(70.0, true);
        assert!(clock.seconds() < 0.2);
    }

    #[test]
    fn the_redraw_interval_is_kept_sensible() {
        let before = tick();
        set_tick(Duration::from_millis(80));
        assert_eq!(tick(), Duration::from_millis(80));
        set_tick(Duration::ZERO);
        assert_eq!(tick(), Duration::from_millis(8));
        set_tick(before);
    }
}
