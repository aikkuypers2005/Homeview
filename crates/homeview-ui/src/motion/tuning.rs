//! Every number that decides how things move, in one place.
//!
//! Springs are given as (seconds, bounce), the way Apple describes them. The values start from
//! Apple's published defaults (half a second, no bounce, for large moves; quicker with a slight
//! bounce for small ones) and are meant to be adjusted by eye.

use super::spring::Spring;

/// A full-screen app growing out of the thing that was tapped, and shrinking back into it.
pub const APP_OPEN: Spring = Spring::new(0.42, 0.0);
pub const APP_CLOSE: Spring = Spring::new(0.40, 0.0);
/// A card growing out of its button. The slight bounce is what Control Center tiles have.
pub const CARD_OPEN: Spring = Spring::new(0.40, 0.10);
pub const CARD_CLOSE: Spring = Spring::new(0.36, 0.0);
/// A card that was dragged a little and let go, returning to its place.
pub const CARD_SETTLE: Spring = Spring::new(0.40, 0.15);
/// A list returning to its end after being pulled or flicked past it.
pub const SCROLL_SETTLE: Spring = Spring::new(0.50, 0.0);
/// The doorbell card settling in.
pub const ALERT: Spring = Spring::new(0.40, 0.0);
/// Cross-fades, used for everything when Reduce Motion is on.
pub const FADE: Spring = Spring::new(0.30, 0.0);
/// Things that slide in from an edge: the keyboard and the banner.
pub const KEYBOARD: Spring = Spring::new(0.40, 0.0);
pub const BANNER: Spring = Spring::new(0.40, 0.15);
/// The dimming over a sleeping screen.
pub const WAKE: Spring = Spring::new(0.35, 0.0);
/// A control under a finger, and its release.
pub const PRESS: Spring = Spring::new(0.22, 0.0);
pub const RELEASE: Spring = Spring::new(0.35, 0.15);
/// One setup step pushing the last one out sideways.
pub const SETUP_PUSH: Spring = Spring::new(0.50, 0.0);

/// How dark the screen behind a card or the doorbell gets (0 to 1).
pub const BACKDROP_DIM: f32 = 0.6;
/// How dark the screen behind the doorbell card gets. Darker than behind an ordinary card:
/// the doorbell takes over the screen.
pub const ALERT_BACKDROP_DIM: f32 = 0.9;
/// A layer grows out of the thing that was tapped if the tap was at most this long ago.
pub const SOURCE_FRESH_SECS: f64 = 2.0;
/// Colour boost of the blurred screen behind a card.
pub const BACKDROP_SATURATION: f32 = 1.1;
/// How dark, and how much larger, the Home Screen gets while an app grows over it.
pub const APP_BACKDROP_DIM: f32 = 0.7;
pub const APP_BACKDROP_ZOOM: f32 = 0.06;
/// The doorbell card starts this much larger than its resting size.
pub const ALERT_START_SCALE: f32 = 1.12;
/// A card with nothing to grow from starts this much smaller instead.
pub const UNSOURCED_START_SCALE: f32 = 0.9;
/// Corner radius of cards, matching the sheet style.
pub const CARD_RADIUS: f32 = 26.0;
/// The growing picture is fully opaque once this share of the move is done; before that it
/// fades in over the button it came from.
pub const FRONT_OPAQUE_AT: f32 = 0.1;
/// Every move starts as if it had begun one frame earlier, so the first frame drawn after a
/// tap already shows movement instead of the starting position.
pub const HEAD_START_SECS: f64 = 1.0 / 60.0;
/// Shadow under a moving card.
pub const SHADOW_SPREAD: f32 = 48.0;
pub const SHADOW_OPACITY: f32 = 0.5;
/// Lists: the share of its speed flicked content keeps each millisecond, and how much of a
/// pull past the end the content follows at first. Both are the values iOS uses.
pub const SCROLL_DECELERATION: f32 = 0.998;
pub const RUBBER_BAND: f32 = 0.55;
/// The scroll bar stays this long after a list stops moving.
pub const SCROLL_BAR_LINGER_SECS: f64 = 0.8;
/// Dragging a card away: the strip along its top edge that can be grabbed, how far a finger
/// must move before the card follows, and when letting go closes the card (the distance it
/// would reach if it kept its speed for a short while).
pub const DRAG_ZONE: f32 = 96.0;
pub const DRAG_SLOP: f32 = 8.0;
pub const DRAG_PROJECTION_SECS: f32 = 0.15;
pub const DRAG_CLOSE_DISTANCE: f32 = 160.0;
/// A pressed tile shrinks to this size, in a few fixed steps so its letters are only ever
/// drawn at a handful of sizes.
pub const PRESSED_SCALE: f32 = 0.955;
pub const PRESS_STEPS: f32 = 6.0;
/// How far the setup step being left drifts sideways, as a share of the screen's width, while
/// it fades away under the step coming in.
pub const SETUP_PUSH_PARALLAX: f32 = 0.33;
/// The setup greeting: how long the word takes to write itself, how long it stays, and how
/// long it takes to fade.
pub const HELLO_WRITE_SECS: f64 = 1.3;
pub const HELLO_HOLD_SECS: f64 = 1.2;
pub const HELLO_FADE_SECS: f64 = 0.5;
/// The empty moment between one greeting fading and the next one starting.
pub const HELLO_GAP_SECS: f64 = 0.25;
/// How soft the pen's leading edge is while a greeting writes itself, as a share of the
/// lettering's size: the last stretch written fades from full ink to nothing over this width.
pub const HELLO_PEN_SOFTNESS: f32 = 0.30;
/// How many steps of fading make up that soft edge. More is smoother and costs more drawing.
pub const HELLO_PEN_STEPS: u32 = 8;
/// "Tap to begin": it fades in once the first greeting is written, then breathes slowly
/// between full and this much of its brightness, one breath every so many seconds.
pub const HELLO_HINT_DIMMEST: f32 = 0.35;
pub const HELLO_HINT_BREATH_SECS: f64 = 2.6;
pub const HELLO_HINT_FADE_IN_SECS: f64 = 0.8;
/// How long Hello waits before the first stroke, so the greeting is written once the screen
/// has finished arriving (after Erase it opens like an app) and not while it is still moving.
pub const HELLO_START_DELAY_SECS: f64 = 0.6;
/// How a full-screen layer with nothing to shrink into fades away (Get Started): its opacity
/// is bent by this power so its dark surface thins at the pace the eye sees.
pub const APP_FADE_CURVE: f32 = 2.2;
/// How lively the glow behind the greetings is (0 still, 1 the doorbell's urgency).
pub const HELLO_GLOW_ENERGY: f32 = 0.30;
