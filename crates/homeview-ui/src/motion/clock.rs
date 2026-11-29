//! The animation clock.
//!
//! Everything that moves reads the time from here. Normally that is real time. When pictures
//! are being taken by script (`--filmstrip`, `--smoke-test-dir`), the clock is advanced by hand
//! instead, so a captured frame shows exactly what a 60-frames-per-second screen would show at
//! that moment, however long the computer took to draw it, and two runs show the same.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

static START: OnceLock<Instant> = OnceLock::new();
static MANUAL: AtomicBool = AtomicBool::new(false);
static MANUAL_MICROS: AtomicU64 = AtomicU64::new(0);

/// One frame of a 60-frames-per-second screen: what the hand clock moves on by per frame.
pub const FRAME: f64 = 1.0 / 60.0;

/// Where scripted picture runs start the hand clock.
pub const SCRIPT_START: f64 = 0.0;

/// Seconds since the app started (or, on the hand-advanced clock, the time it has been set to).
pub fn now() -> f64 {
    if MANUAL.load(Ordering::Relaxed) {
        MANUAL_MICROS.load(Ordering::Relaxed) as f64 / 1_000_000.0
    } else {
        START.get_or_init(Instant::now).elapsed().as_secs_f64()
    }
}

/// The time as a small number, for things that turn or pulse for ever. It starts again every
/// six hours so it never loses precision however long the display stays on.
pub fn phase() -> f32 {
    (now() % 21_600.0) as f32
}

/// The same clock as an `Instant`, for widgets that keep their times that way. On the real
/// clock this is exactly `Instant::now()`, so those widgets behave as they always have.
pub fn instant() -> Instant {
    instant_or(Instant::now())
}

/// `real` on the real clock (the moment a frame was asked for, say), or the hand clock's time.
pub fn instant_or(real: Instant) -> Instant {
    if MANUAL.load(Ordering::Relaxed) {
        manual_instant(
            *START.get_or_init(Instant::now),
            MANUAL_MICROS.load(Ordering::Relaxed),
        )
    } else {
        real
    }
}

/// The hand clock's time as an `Instant`: as far past `start` as the clock has been set.
fn manual_instant(start: Instant, micros: u64) -> Instant {
    start + Duration::from_micros(micros)
}

/// True while the clock is advanced by hand.
pub fn is_manual() -> bool {
    MANUAL.load(Ordering::Relaxed)
}

/// Switches to the hand-advanced clock, set to `seconds`. Scripted picture runs start at a
/// fixed time, so the first picture does not depend on how long the app took to start.
pub fn use_manual_from(seconds: f64) {
    set(seconds);
    MANUAL.store(true, Ordering::Relaxed);
}

/// Sets the hand-advanced clock to `seconds`.
pub fn set(seconds: f64) {
    MANUAL_MICROS.store(micros(seconds), Ordering::Relaxed);
}

/// Moves the hand-advanced clock forward.
pub fn advance(seconds: f64) {
    MANUAL_MICROS.fetch_add(micros(seconds), Ordering::Relaxed);
}

fn micros(seconds: f64) -> u64 {
    (seconds * 1_000_000.0) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    // These tests use only the parts that keep no state: the clock itself is shared by every
    // test in this program, and switching it to the hand clock here would disturb the others.

    #[test]
    fn the_hand_clock_moves_by_the_same_whole_steps_every_time() {
        let step = micros(FRAME);
        assert_eq!(step, 16_666);
        let after_a_second: u64 = (0..60).map(|_| micros(FRAME)).sum();
        assert_eq!(after_a_second, 999_960);
        assert_eq!(micros(120.0), 120_000_000);
    }

    #[test]
    fn the_hand_clock_as_an_instant_is_as_far_past_the_start_as_it_is_set() {
        let start = Instant::now();
        assert_eq!(manual_instant(start, 0), start);
        assert_eq!(
            manual_instant(start, 1_500_000).duration_since(start),
            Duration::from_millis(1500)
        );
    }

    #[test]
    fn on_the_real_clock_an_instant_is_the_real_one() {
        // No test switches the shared clock to the hand clock, so this is the real clock.
        let real = Instant::now();
        assert_eq!(instant_or(real), real);
        let before = Instant::now();
        let shown = instant();
        assert!(shown >= before && shown <= Instant::now());
    }
}
