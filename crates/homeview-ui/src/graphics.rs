//! The graphics level: how much the display asks of its graphics chip.
//!
//! A desktop graphics card does everything without noticing. A Raspberry Pi 4 may not, so
//! the expensive parts can be turned down: the blur behind cards and the Dock, the smoothing
//! of drawn edges, and how often the moving backgrounds redraw. Motion itself stays at every
//! level, because it runs on pictures, which are cheap.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use homeview_core::accounts::GraphicsLevel;

use crate::compositor::material;
use crate::motion::ambient;

/// What a level turns on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Effects {
    /// Blur behind cards, the Dock and other surfaces. Off, they are solid.
    pub blur: bool,
    /// Smoothing of the edges of drawn shapes (icons, dials). Decided when the app starts.
    pub smooth_edges: bool,
    /// How often the moving backgrounds redraw.
    pub background_interval: Duration,
    /// How much smaller than the screen the Home Screen's glow and the Weather sky are
    /// drawn before being stretched over it (1 is full size).
    pub glow_divisor: u32,
    pub sky_divisor: u32,
}

/// The level Automatic starts from on this device: everything on a desktop, the middle
/// level on a Raspberry Pi.
pub fn automatic_level() -> GraphicsLevel {
    if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        GraphicsLevel::Balanced
    } else {
        GraphicsLevel::Full
    }
}

/// `chosen` with Automatic replaced by what it means on this device.
pub fn resolve(chosen: GraphicsLevel) -> GraphicsLevel {
    match chosen {
        GraphicsLevel::Automatic => automatic_level(),
        other => other,
    }
}

pub fn effects(level: GraphicsLevel) -> Effects {
    match resolve(level) {
        GraphicsLevel::Automatic | GraphicsLevel::Full => Effects {
            blur: true,
            smooth_edges: true,
            background_interval: Duration::from_millis(33),
            // The glow is all soft shapes: half size is indistinguishable.
            glow_divisor: 2,
            sky_divisor: 1,
        },
        GraphicsLevel::Balanced => Effects {
            blur: false,
            smooth_edges: false,
            background_interval: Duration::from_millis(66),
            glow_divisor: 4,
            sky_divisor: 2,
        },
        GraphicsLevel::Reduced => Effects {
            blur: false,
            smooth_edges: false,
            background_interval: Duration::from_millis(125),
            glow_divisor: 4,
            sky_divisor: 3,
        },
    }
}

/// Puts a level into force. Edge smoothing is the exception: it is set up once, when the
/// app starts, so a change to it takes effect at the next start.
pub fn apply(level: GraphicsLevel) {
    let effects = effects(level);
    material::set_blur_wanted(effects.blur);
    ambient::set_tick(effects.background_interval);
    ambient::set_detail(effects.glow_divisor, effects.sky_divisor);
}

/// The next level down, if there is one.
pub fn lower(level: GraphicsLevel) -> Option<GraphicsLevel> {
    match resolve(level) {
        GraphicsLevel::Automatic | GraphicsLevel::Full => Some(GraphicsLevel::Balanced),
        GraphicsLevel::Balanced => Some(GraphicsLevel::Reduced),
        GraphicsLevel::Reduced => None,
    }
}

/// A transition whose frames average longer than this is not smooth (under 40 a second).
const SLOW_FRAME_SECS: f32 = 0.025;
/// This many slow transitions in a row and Automatic steps down.
const SLOW_IN_A_ROW: u32 = 3;
/// Transitions shorter than this many frames say too little to judge.
const FEWEST_FRAMES: u32 = 5;

/// The frames of the transition under way: when the last one was drawn, the time they have
/// taken in all, and how many.
static RUNNING: Mutex<Option<(Instant, f32, u32)>> = Mutex::new(None);
static SLOW_RUN: AtomicU32 = AtomicU32::new(0);

/// Folds one finished transition into the count of slow ones in a row.
fn judge(total_secs: f32, frames: u32, slow_run: u32) -> u32 {
    if frames < FEWEST_FRAMES {
        slow_run
    } else if total_secs / frames as f32 > SLOW_FRAME_SECS {
        slow_run + 1
    } else {
        0
    }
}

/// The stage reports every frame it draws, and whether a transition was under way.
pub fn frame_drawn(moving: bool) {
    let Ok(mut running) = RUNNING.lock() else {
        return;
    };
    let now = Instant::now();
    match (*running, moving) {
        (Some((last, total, frames)), true) => {
            *running = Some((
                now,
                total + now.duration_since(last).as_secs_f32(),
                frames + 1,
            ));
        }
        (None, true) => *running = Some((now, 0.0, 0)),
        (Some((_, total, frames)), false) => {
            *running = None;
            let slow_run = judge(total, frames, SLOW_RUN.load(Ordering::Relaxed));
            SLOW_RUN.store(slow_run, Ordering::Relaxed);
        }
        (None, false) => {}
    }
}

/// True once, when enough transitions in a row have been slow that Automatic should step
/// down a level.
pub fn step_down_wanted() -> bool {
    let wanted = SLOW_RUN.load(Ordering::Relaxed) >= SLOW_IN_A_ROW;
    if wanted {
        SLOW_RUN.store(0, Ordering::Relaxed);
    }
    wanted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_level_asks_for_less_than_the_one_above() {
        let full = effects(GraphicsLevel::Full);
        let balanced = effects(GraphicsLevel::Balanced);
        let reduced = effects(GraphicsLevel::Reduced);
        assert!(full.blur && full.smooth_edges);
        assert!(!balanced.blur && !reduced.blur);
        assert!(full.background_interval < balanced.background_interval);
        assert!(balanced.background_interval < reduced.background_interval);
        assert!(
            full.sky_divisor < balanced.sky_divisor && balanced.sky_divisor < reduced.sky_divisor
        );
        assert!(full.glow_divisor <= balanced.glow_divisor);

        assert_eq!(lower(GraphicsLevel::Full), Some(GraphicsLevel::Balanced));
        assert_eq!(lower(GraphicsLevel::Balanced), Some(GraphicsLevel::Reduced));
        assert_eq!(lower(GraphicsLevel::Reduced), None);
        assert_eq!(
            effects(GraphicsLevel::Automatic),
            effects(automatic_level())
        );
    }

    #[test]
    fn only_a_run_of_slow_transitions_counts() {
        // Thirty frames in half a second: smooth. It clears the count.
        assert_eq!(judge(0.5, 30, 2), 0);
        // Twelve frames in half a second: slow.
        assert_eq!(judge(0.5, 12, 0), 1);
        assert_eq!(judge(0.5, 12, 2), 3);
        // Too short to judge: the count is left alone.
        assert_eq!(judge(0.4, 3, 2), 2);
    }
}
