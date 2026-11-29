//! Custom-drawn pieces of the music, camera and doorbell views: the equaliser bars beside the
//! track that is playing, the rings that spread from the doorbell badge, and a tap target that
//! leaves a list free to be scrolled with a finger.

use std::time::Instant;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{overlay, Clipboard, Shell};
use iced::widget::canvas::{self, Canvas, Path, Stroke};
use iced::{event, mouse, touch, window};
use iced::{
    Border, Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Transformation,
    Vector,
};

use crate::motion::clock;
use crate::widgets::cached::Cached;
use crate::widgets::motion::ticking;

// ---- Equaliser bars ------------------------------------------------------------------------

pub const BAR_COUNT: usize = 4;
/// Shortest a bar gets, as a share of the full height.
const MIN_BAR: f32 = 0.18;
/// Bar heights while nothing moves (paused, or Reduce Motion).
const RESTING_BARS: [f32; BAR_COUNT] = [0.45, 0.9, 0.6, 0.3];
/// Two speeds per bar in radians a second. Mixing a fast and a slow wave keeps the bars from
/// visibly repeating.
const BAR_RATES: [(f32, f32); BAR_COUNT] = [(7.1, 3.3), (5.3, 9.1), (8.7, 4.6), (6.2, 2.9)];

/// Height of each equaliser bar as a share of the full height, `MIN_BAR..=1.0`. `phase` is the
/// animation clock in seconds; `None` gives the resting shape.
pub fn bar_heights(phase: Option<f32>) -> [f32; BAR_COUNT] {
    let Some(seconds) = phase.filter(|seconds| seconds.is_finite()) else {
        return RESTING_BARS;
    };
    std::array::from_fn(|bar| {
        let (fast, slow) = BAR_RATES[bar];
        let offset = bar as f32;
        let wave = 0.65 * (seconds * fast + offset * 1.7).sin()
            + 0.35 * (seconds * slow + offset * 0.9).sin();
        MIN_BAR + (1.0 - MIN_BAR) * (0.5 + 0.5 * wave)
    })
}

/// Equaliser bars in a box `width` by `height`. They dance while `moving` and rest otherwise.
pub fn equalizer_bars<'a, Message: 'a>(
    width: f32,
    height: f32,
    color: Color,
    moving: bool,
) -> Element<'a, Message> {
    ticking(
        Canvas::new(EqualizerBars { color, moving })
            .width(Length::Fixed(width))
            .height(Length::Fixed(height)),
        moving,
    )
}

struct EqualizerBars {
    color: Color,
    moving: bool,
}

impl<Message> canvas::Program<Message> for EqualizerBars {
    type State = Cached<(Color, [f32; BAR_COUNT])>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let heights = bar_heights(self.moving.then(clock::phase));
        vec![
            state.draw(renderer, bounds.size(), (self.color, heights), |frame| {
                // Bars and the gaps between them share the width; a gap is half a bar.
                let bar_width = bounds.width / (BAR_COUNT as f32 * 1.5 - 0.5);
                for (bar, share) in heights.into_iter().enumerate() {
                    let bar_height = (bounds.height * share).max(bar_width);
                    let bar_path = Path::rounded_rectangle(
                        Point::new(bar as f32 * bar_width * 1.5, bounds.height - bar_height),
                        Size::new(bar_width, bar_height),
                        (bar_width / 2.0).into(),
                    );
                    frame.fill(&bar_path, self.color);
                }
            }),
        ]
    }
}

// ---- Doorbell rings ------------------------------------------------------------------------

pub const RING_COUNT: usize = 2;
/// Seconds a ring takes to travel from the badge to the edge.
const RING_PERIOD: f32 = 2.4;
/// Where the rings stand while nothing moves: (how far out, 0.0..=1.0; opacity).
const RESTING_RINGS: [(f32, f32); RING_COUNT] = [(0.45, 0.5), (0.95, 0.22)];
/// Share of the widget's radius taken by the solid badge in the middle.
const BADGE_SHARE: f32 = 0.52;

/// For each ring: how far it has travelled from the badge to the edge (0.0..=1.0) and how
/// opaque it is. A ring fades as it spreads. `None` gives two still rings.
pub fn ring_stages(phase: Option<f32>) -> [(f32, f32); RING_COUNT] {
    let Some(seconds) = phase.filter(|seconds| seconds.is_finite()) else {
        return RESTING_RINGS;
    };
    std::array::from_fn(|ring| {
        let travelled = (seconds / RING_PERIOD + ring as f32 / RING_COUNT as f32).rem_euclid(1.0);
        // Fast at first, slowing towards the edge.
        let spread = 1.0 - (1.0 - travelled) * (1.0 - travelled);
        // Appears quickly as it leaves the badge, then fades all the way out.
        let opacity = (travelled * 8.0).min(1.0) * (1.0 - travelled) * 0.7;
        (spread, opacity)
    })
}

/// A solid round badge `size` across with rings spreading from it while `moving`.
/// The caller stacks a glyph on top.
pub fn pulse_rings<'a, Message: 'a>(size: f32, color: Color, moving: bool) -> Element<'a, Message> {
    ticking(
        Canvas::new(PulseRings { color, moving })
            .width(Length::Fixed(size))
            .height(Length::Fixed(size)),
        moving,
    )
}

struct PulseRings {
    color: Color,
    moving: bool,
}

impl<Message> canvas::Program<Message> for PulseRings {
    type State = Cached<(Color, [(f32, f32); RING_COUNT])>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let stages = ring_stages(self.moving.then(clock::phase));
        vec![
            state.draw(renderer, bounds.size(), (self.color, stages), |frame| {
                let center = frame.center();
                let stroke_width = 3.0;
                let outer = bounds.width.min(bounds.height) / 2.0 - stroke_width;
                let badge = outer * BADGE_SHARE;

                for (spread, opacity) in stages {
                    frame.stroke(
                        &Path::circle(center, badge + (outer - badge) * spread),
                        Stroke::default()
                            .with_width(stroke_width)
                            .with_color(Color {
                                a: self.color.a * opacity,
                                ..self.color
                            }),
                    );
                }
                frame.fill(&Path::circle(center, badge), self.color);
            }),
        ]
    }
}

// ---- Tap target ----------------------------------------------------------------------------

/// Size of a pressed tap target relative to its resting size.
const PRESSED_SCALE: f32 = 0.97;
/// Opacity of the white wash drawn behind a pressed tap target.
const PRESSED_WASH: f32 = 0.08;
/// Time constant of the press feedback in seconds.
const PRESS_TAU: f32 = 0.055;
const SETTLED: f32 = 0.0015;
/// How far a finger may wander between touching down and lifting and still count as a tap.
const TAP_SLOP: f32 = 12.0;

/// Makes `content` send `on_tap` when it is tapped: pressed and released without moving away.
///
/// Unlike a button it does not claim the press, so a finger that lands on it and then drags
/// scrolls the list it sits in, and no tap is sent. While pressed it is drawn over a faint
/// wash with corners of `corner_radius`, and slightly smaller when `shrink` is set.
pub fn tappable<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    on_tap: Message,
    corner_radius: f32,
    shrink: bool,
) -> Element<'a, Message> {
    Element::new(Tappable {
        content: content.into(),
        on_tap,
        corner_radius,
        shrink,
    })
}

struct Tappable<'a, Message> {
    content: Element<'a, Message>,
    on_tap: Message,
    corner_radius: f32,
    shrink: bool,
}

/// A press that can still become a tap.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Press {
    origin: Point,
    /// The finger that pressed; `None` for the mouse.
    finger: Option<touch::Finger>,
}

/// What a tap target remembers between frames. The press feedback eases from `from` towards
/// 1.0 (pressed) or 0.0 (released), starting at `since`.
struct TapState {
    press: Option<Press>,
    from: f32,
    since: Instant,
}

impl TapState {
    fn target(&self) -> f32 {
        if self.press.is_some() {
            1.0
        } else {
            0.0
        }
    }

    /// How pressed the target looks at `now`, 0.0..=1.0.
    fn amount_at(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.since).as_secs_f32();
        let target = self.target();
        target + (self.from - target) * (-elapsed / PRESS_TAU).exp()
    }

    fn is_moving(&self, now: Instant) -> bool {
        (self.amount_at(now) - self.target()).abs() > SETTLED
    }

    /// Starts or ends a press, easing the feedback from wherever it is now.
    fn set_press(&mut self, press: Option<Press>) {
        let now = clock::instant();
        self.from = self.amount_at(now);
        self.since = now;
        self.press = press;
    }

    /// The press made by `finger` (`None` for the mouse), if it is still under way.
    fn press_by(&self, finger: Option<touch::Finger>) -> Option<Press> {
        self.press.filter(|press| press.finger == finger)
    }
}

/// Whether a press that began at `origin` and is now at `position` still counts as a tap.
fn within_tap_slop(origin: Point, position: Point) -> bool {
    origin.distance(position) <= TAP_SLOP
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Tappable<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<TapState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(TapState {
            press: None,
            from: 0.0,
            since: clock::instant(),
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn on_event(
        &mut self,
        tree: &mut Tree,
        event: Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) -> event::Status {
        let state = tree.state.downcast_mut::<TapState>();
        let bounds = layout.bounds();
        let was_pressed = state.press.is_some();
        let mut tapped = false;

        match &event {
            // Presses are noted, not claimed: a list around this can still start scrolling.
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(origin) = cursor.position_over(bounds) {
                    state.set_press(Some(Press {
                        origin,
                        finger: None,
                    }));
                }
            }
            Event::Touch(touch::Event::FingerPressed { id, position }) => {
                // The cursor follows the finger and, unlike `position`, allows for scrolling.
                if cursor.is_over(bounds) {
                    state.set_press(Some(Press {
                        origin: *position,
                        finger: Some(*id),
                    }));
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Some(press) = state.press_by(None) {
                    let still = cursor
                        .position()
                        .is_some_and(|position| within_tap_slop(press.origin, position));
                    if !still {
                        state.set_press(None);
                    }
                }
            }
            Event::Touch(touch::Event::FingerMoved { id, position }) => {
                if let Some(press) = state.press_by(Some(*id)) {
                    if !within_tap_slop(press.origin, *position) {
                        state.set_press(None);
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.press_by(None).is_some() {
                    tapped = cursor.is_over(bounds);
                    state.set_press(None);
                }
            }
            Event::Touch(touch::Event::FingerLifted { id, .. }) => {
                if state.press_by(Some(*id)).is_some() {
                    tapped = true;
                    state.set_press(None);
                }
            }
            Event::Touch(touch::Event::FingerLost { id, .. }) => {
                if state.press_by(Some(*id)).is_some() {
                    state.set_press(None);
                }
            }
            Event::Mouse(mouse::Event::CursorLeft) => {
                if state.press_by(None).is_some() {
                    state.set_press(None);
                }
            }
            _ => {}
        }

        let redrawing = matches!(event, Event::Window(window::Event::RedrawRequested(_)));
        if was_pressed != state.press.is_some() || (redrawing && state.is_moving(clock::instant()))
        {
            shell.request_redraw(window::RedrawRequest::NextFrame);
        }

        let status = self.content.as_widget_mut().on_event(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if tapped {
            shell.publish(self.on_tap.clone());
            return event::Status::Captured;
        }
        status
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let amount = tree
            .state
            .downcast_ref::<TapState>()
            .amount_at(clock::instant());
        let bounds = layout.bounds();
        let draw = |renderer: &mut Renderer| {
            if amount > SETTLED {
                renderer.fill_quad(
                    Quad {
                        bounds,
                        border: Border {
                            radius: self.corner_radius.into(),
                            ..Border::default()
                        },
                        ..Quad::default()
                    },
                    Color {
                        a: PRESSED_WASH * amount,
                        ..Color::WHITE
                    },
                );
            }
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout,
                cursor,
                viewport,
            );
        };

        if !self.shrink || amount <= SETTLED {
            draw(renderer);
            return;
        }
        // Scale about the centre: move the centre to the origin, scale, and move it back.
        let center = bounds.center();
        let scale = 1.0 - (1.0 - PRESSED_SCALE) * amount;
        let transformation = Transformation::translate(center.x, center.y)
            * Transformation::scale(scale)
            * Transformation::translate(-center.x, -center.y);
        renderer.with_transformation(transformation, draw);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(&mut tree.children[0], layout, renderer, translation)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn resting_bars_are_used_without_a_clock() {
        assert_eq!(bar_heights(None), RESTING_BARS);
        assert_eq!(bar_heights(Some(f32::NAN)), RESTING_BARS);
        assert_eq!(bar_heights(Some(f32::INFINITY)), RESTING_BARS);
    }

    #[test]
    fn bars_stay_in_range_and_move() {
        let mut lowest = f32::MAX;
        let mut highest = f32::MIN;
        for step in 0..2000 {
            for height in bar_heights(Some(step as f32 * 0.033)) {
                assert!((MIN_BAR..=1.0).contains(&height), "{height}");
                lowest = lowest.min(height);
                highest = highest.max(height);
            }
        }
        assert!(
            highest - lowest > 0.6,
            "bars barely move: {lowest}..{highest}"
        );
        assert_ne!(bar_heights(Some(1.0)), bar_heights(Some(1.2)));
    }

    #[test]
    fn rings_spread_outwards_and_fade_away() {
        assert_eq!(ring_stages(None), RESTING_RINGS);
        assert_eq!(ring_stages(Some(f32::NAN)), RESTING_RINGS);

        // The first ring starts at the badge, invisible, and ends at the edge, invisible.
        let (spread, opacity) = ring_stages(Some(0.0))[0];
        assert!(spread.abs() < 1e-4 && opacity.abs() < 1e-4);
        let (spread, opacity) = ring_stages(Some(RING_PERIOD * 0.999))[0];
        assert!(spread > 0.99 && opacity < 0.01);

        // The second ring runs half a period behind the first.
        let (first, _) = ring_stages(Some(RING_PERIOD * 0.75))[0];
        let (second, _) = ring_stages(Some(RING_PERIOD * 0.25))[1];
        assert!((first - second).abs() < 1e-4);

        for step in 0..2000 {
            for (spread, opacity) in ring_stages(Some(step as f32 * 0.033 - 5.0)) {
                assert!((0.0..=1.0).contains(&spread), "{spread}");
                assert!((0.0..=0.7).contains(&opacity), "{opacity}");
            }
        }
    }

    #[test]
    fn a_press_that_wanders_is_not_a_tap() {
        let origin = Point::new(100.0, 100.0);
        assert!(within_tap_slop(origin, origin));
        assert!(within_tap_slop(origin, Point::new(106.0, 108.0)));
        assert!(!within_tap_slop(
            origin,
            Point::new(100.0, 100.0 + TAP_SLOP + 1.0)
        ));
    }

    #[test]
    fn press_feedback_eases_in_and_settles() {
        let mut state = TapState {
            press: None,
            from: 0.0,
            since: clock::instant(),
        };
        assert!(!state.is_moving(state.since), "at rest nothing moves");

        let press = Press {
            origin: Point::ORIGIN,
            finger: None,
        };
        state.set_press(Some(press));
        let since = state.since;
        let early = state.amount_at(since + Duration::from_millis(20));
        let late = state.amount_at(since + Duration::from_millis(400));
        assert!(early > 0.0 && early < 1.0, "{early}");
        assert!((late - 1.0).abs() < SETTLED, "{late}");
        assert!(state.is_moving(since + Duration::from_millis(20)));
        assert!(!state.is_moving(since + Duration::from_millis(400)));

        // The mouse's press is not a finger's press.
        assert_eq!(state.press_by(None), Some(press));
        assert_eq!(state.press_by(Some(touch::Finger(1))), None);
    }
}
