//! The animation clock.
//!
//! Everything that moves reads the time from here. Normally that is real time. When frames are
//! being captured one by one (`--filmstrip`), the clock is advanced by hand instead, so a
//! captured sequence shows exactly what a 60-frames-per-second screen would show.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();
static MANUAL: AtomicBool = AtomicBool::new(false);
static MANUAL_MICROS: AtomicU64 = AtomicU64::new(0);

/// Seconds since the app started (or, on the hand-advanced clock, since it was switched on).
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

/// Switches to the hand-advanced clock, starting from the current time.
pub fn use_manual() {
    let micros = (now() * 1_000_000.0) as u64;
    MANUAL_MICROS.store(micros, Ordering::Relaxed);
    MANUAL.store(true, Ordering::Relaxed);
}

/// Moves the hand-advanced clock forward.
pub fn advance(seconds: f64) {
    MANUAL_MICROS.fetch_add((seconds * 1_000_000.0) as u64, Ordering::Relaxed);
}
