//! The on/off switch used in Settings: a knob that slides across a track whose colour blends
//! from grey to green.
//!
//! The widget is told only whether it is on. It remembers what it was showing before, so when
//! the value changes it can slide from where the knob is to where it should be.

use std::time::Instant;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{tree, Tree, Widget};
use iced::advanced::{Clipboard, Shell};
use iced::{event, mouse, touch, window};
use iced::{
    Background, Border, Color, Element, Event, Length, Rectangle, Renderer, Shadow, Size, Theme,
    Vector,
};

use crate::motion::clock;
use crate::theme::{self, UiAccessSettings};

/// The drawn track.
const TRACK_WIDTH: f32 = 52.0;
const TRACK_HEIGHT: f32 = 32.0;
/// The area that responds to touch, larger than the track so a finger finds it easily.
const TOUCH_WIDTH: f32 = 64.0;
const TOUCH_HEIGHT: f32 = 44.0;
/// Gap between the knob and the edge of the track.
const KNOB_INSET: f32 = 2.5;
/// How much wider the knob is drawn while a finger is on the switch.
const KNOB_PRESSED_STRETCH: f32 = 6.0;
/// How long the knob takes to cross the track, in seconds.
const SLIDE_SECS: f32 = 0.22;

const TRACK_OFF: Color = Color::from_rgb(0.224, 0.224, 0.239);
const TRACK_ON: Color = theme::SYSTEM_GREEN;

/// A switch showing `enabled`. A tap sends `on_toggle`; the switch does not change until the
/// app passes a new `enabled`. With Reduce Motion the knob jumps instead of sliding.
pub fn switch<'a, Message: Clone + 'a>(
    enabled: bool,
    on_toggle: Message,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    Element::new(Switch {
        enabled,
        on_toggle,
        animate: !access.reduce_motion,
        high_contrast: access.high_contrast,
    })
}

struct Switch<Message> {
    enabled: bool,
    on_toggle: Message,
    animate: bool,
    high_contrast: bool,
}

/// Where the knob is: 0.0 is off, 1.0 is on. It eases from `from` to its target, starting at
/// `since`.
struct Slide {
    on: bool,
    from: f32,
    since: Instant,
    pressed: bool,
}

/// Fast at first, slowing into place.
fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Where the knob rests for a value: 1.0 when on, 0.0 when off.
fn resting_position(on: bool) -> f32 {
    if on {
        1.0
    } else {
        0.0
    }
}

impl Slide {
    /// A knob that is already where `on` puts it.
    fn at_rest(on: bool, now: Instant) -> Self {
        Self {
            on,
            from: resting_position(on),
            since: now,
            pressed: false,
        }
    }

    /// Where the knob is at `now`.
    fn position_at(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.since).as_secs_f32();
        let target = resting_position(self.on);
        self.from + (target - self.from) * ease_out_cubic(elapsed / SLIDE_SECS)
    }

    /// True while the knob has not yet arrived.
    fn is_moving(&self, now: Instant) -> bool {
        self.from != resting_position(self.on)
            && now.saturating_duration_since(self.since).as_secs_f32() < SLIDE_SECS
    }

    /// Takes a new value. When it differs, the knob sets off from wherever it is at `now`,
    /// or with `animate` false is put straight at its new place.
    fn show(&mut self, on: bool, animate: bool, now: Instant) {
        if self.on == on {
            return;
        }
        self.from = if animate {
            self.position_at(now)
        } else {
            resting_position(on)
        };
        self.since = now;
        self.on = on;
    }
}

/// Blends two colours: `amount` 0.0 gives `from`, 1.0 gives `to`.
fn mix(from: Color, to: Color, amount: f32) -> Color {
    let blend = |a: f32, b: f32| a + (b - a) * amount;
    Color {
        r: blend(from.r, to.r),
        g: blend(from.g, to.g),
        b: blend(from.b, to.b),
        a: blend(from.a, to.a),
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Switch<Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Slide>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Slide::at_rest(self.enabled, clock::instant()))
    }

    fn diff(&self, tree: &mut Tree) {
        // Called whenever the view is rebuilt: this is where a changed value is noticed.
        tree.state
            .downcast_mut::<Slide>()
            .show(self.enabled, self.animate, clock::instant());
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(
        &self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.resolve(
            Length::Shrink,
            Length::Shrink,
            Size::new(TOUCH_WIDTH, TOUCH_HEIGHT),
        ))
    }

    fn on_event(
        &mut self,
        tree: &mut Tree,
        event: Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) -> event::Status {
        let state = tree.state.downcast_mut::<Slide>();
        let over = cursor.is_over(layout.bounds());
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerPressed { .. })
                if over =>
            {
                state.pressed = true;
                event::Status::Captured
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerLifted { .. })
                if state.pressed =>
            {
                state.pressed = false;
                if over {
                    shell.publish(self.on_toggle.clone());
                }
                event::Status::Captured
            }
            Event::Touch(touch::Event::FingerLost { .. }) => {
                state.pressed = false;
                event::Status::Ignored
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                // Keep the frames coming until the knob has arrived.
                if self.animate && state.is_moving(clock::instant_or(now)) {
                    shell.request_redraw(window::RedrawRequest::NextFrame);
                }
                event::Status::Ignored
            }
            _ => event::Status::Ignored,
        }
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
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<Slide>();
        let position = if self.animate {
            state.position_at(clock::instant())
        } else {
            resting_position(self.enabled)
        };

        let bounds = layout.bounds();
        let track = Rectangle {
            x: bounds.center_x() - TRACK_WIDTH / 2.0,
            y: bounds.center_y() - TRACK_HEIGHT / 2.0,
            width: TRACK_WIDTH,
            height: TRACK_HEIGHT,
        };
        renderer.fill_quad(
            renderer::Quad {
                bounds: track,
                border: Border {
                    color: Color::from_rgba(1.0, 1.0, 1.0, 0.45),
                    width: if self.high_contrast { 1.0 } else { 0.0 },
                    radius: (TRACK_HEIGHT / 2.0).into(),
                },
                shadow: Shadow::default(),
            },
            Background::Color(mix(TRACK_OFF, TRACK_ON, position)),
        );

        let knob_height = TRACK_HEIGHT - 2.0 * KNOB_INSET;
        let knob_width = knob_height
            + if state.pressed {
                KNOB_PRESSED_STRETCH
            } else {
                0.0
            };
        let travel = TRACK_WIDTH - 2.0 * KNOB_INSET - knob_width;
        renderer.fill_quad(
            renderer::Quad {
                bounds: Rectangle {
                    x: track.x + KNOB_INSET + travel * position,
                    y: track.y + KNOB_INSET,
                    width: knob_width,
                    height: knob_height,
                },
                border: Border {
                    radius: (knob_height / 2.0).into(),
                    ..Border::default()
                },
                shadow: Shadow {
                    color: Color::from_rgba(0.0, 0.0, 0.0, 0.30),
                    offset: Vector::new(0.0, 1.5),
                    blur_radius: 3.0,
                },
            },
            Background::Color(Color::WHITE),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn after(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    #[test]
    fn the_knob_slides_to_the_new_value_and_stops() {
        let start = Instant::now();
        let mut slide = Slide::at_rest(false, start);
        assert!(
            !slide.is_moving(start),
            "nothing moves until the value changes"
        );

        slide.show(true, true, start);
        let mut previous = slide.position_at(start);
        assert_eq!(previous, 0.0, "it sets off from where it was");
        for millis in (10..=220).step_by(10) {
            let position = slide.position_at(after(start, millis));
            assert!(position >= previous, "never moves backwards: {position}");
            previous = position;
        }
        assert!(slide.is_moving(after(start, 100)));
        assert_eq!(slide.position_at(after(start, 220)), 1.0);
        assert_eq!(slide.position_at(after(start, 5000)), 1.0);
        assert!(!slide.is_moving(after(start, 221)));
    }

    #[test]
    fn a_change_of_mind_turns_round_from_where_the_knob_is() {
        let start = Instant::now();
        let mut slide = Slide::at_rest(false, start);
        slide.show(true, true, start);
        let turn = after(start, 60);
        let reached = slide.position_at(turn);
        assert!(reached > 0.0 && reached < 1.0, "{reached}");

        slide.show(false, true, turn);
        assert_eq!(slide.position_at(turn), reached, "no jump at the turn");
        assert!(slide.position_at(after(turn, 60)) < reached);
        assert_eq!(slide.position_at(after(turn, 400)), 0.0);
    }

    #[test]
    fn without_animation_the_knob_jumps() {
        let start = Instant::now();
        let mut slide = Slide::at_rest(false, start);
        slide.show(true, false, start);
        assert_eq!(slide.position_at(start), 1.0);
        assert!(!slide.is_moving(start));
    }

    #[test]
    fn showing_the_same_value_again_changes_nothing() {
        let start = Instant::now();
        let mut slide = Slide::at_rest(true, start);
        slide.show(true, true, after(start, 50));
        assert_eq!(slide.since, start);
        assert!(!slide.is_moving(after(start, 60)));
    }

    #[test]
    fn the_track_colour_blends_between_off_and_on() {
        let close = |a: Color, b: Color| {
            [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)]
                .iter()
                .all(|(x, y)| (x - y).abs() < 1e-5)
        };
        assert!(close(mix(TRACK_OFF, TRACK_ON, 0.0), TRACK_OFF));
        assert!(close(mix(TRACK_OFF, TRACK_ON, 1.0), TRACK_ON));
        let halfway = mix(TRACK_OFF, TRACK_ON, 0.5);
        assert!(halfway.g > TRACK_OFF.g && halfway.g < TRACK_ON.g);
    }
}
