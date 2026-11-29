//! Small movements the stock widgets cannot do: a control that shrinks a little while a finger
//! is on it, and a wrapper that keeps frames coming for something that turns or pulses.
//!
//! Both only change how the content is drawn. Layout and touch targets stay where they are.

use std::time::Duration;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{overlay, Clipboard, Shell};
use iced::{event, mouse, touch, window};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Transformation, Vector};

use crate::motion::spring::Animated;
use crate::motion::{clock, tuning};

/// How often something that turns or pulses is redrawn. Thirty times a second is smooth for
/// a spinner or equaliser bars and leaves half the frames free.
const TICK: Duration = Duration::from_millis(33);

/// One 60 Hz frame: when the next stepped press size is this close, ask for `NextFrame`
/// directly so it aligns cleanly with VSync.
const ONE_FRAME: Duration = Duration::from_millis(16);

/// Resolution used to look ahead along a press/release spring for the next stepped size change.
const PROBE_STEP_SECS: f64 = 1.0 / 240.0;

/// Maximum lookahead window when searching for the next stepped size change.
const MAX_PROBE_STEPS: usize = 480;

/// Half of one stepped scale increment (`0.00375` at 6 steps to `0.955`): any spring value
/// strictly within this band around its destination rounds to the destination's step.
const HALF_PRESS_STEP: f32 = (1.0 - tuning::PRESSED_SCALE) / tuning::PRESS_STEPS * 0.5;

/// Energy-bound settle thresholds for `PRESS` (`w = 28.6 rad/s`) and `RELEASE` (`w = 18.0 rad/s`):
/// once `|x| < SETTLE_DISTANCE` and `|v| < SETTLE_SPEED`, the oscillator energy bound
/// `sqrt(x^2 + (v / w)^2) < 0.00342 < HALF_PRESS_STEP` guarantees the spring can never leave
/// its destination's stepped size again.
const SETTLE_DISTANCE: f32 = HALF_PRESS_STEP * 0.7;
const SETTLE_SPEED: f32 = HALF_PRESS_STEP * 0.7 * 15.0;

/// Makes `content` shrink slightly while it is pressed and spring back on release.
/// With `enabled` false (Reduce Motion) the content is returned unchanged.
pub fn pressable<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    enabled: bool,
) -> Element<'a, Message> {
    let content = content.into();
    if !enabled {
        return content;
    }
    Element::new(Motion {
        content,
        press: true,
        tick: false,
    })
}

/// Keeps `content` redrawn about thirty times a second while `active`, for things that read
/// the animation clock when they draw (spinners, equaliser bars, the doorbell rings).
pub fn ticking<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    active: bool,
) -> Element<'a, Message> {
    let content = content.into();
    if !active {
        return content;
    }
    Element::new(Motion {
        content,
        press: false,
        tick: true,
    })
}

struct Motion<'a, Message> {
    content: Element<'a, Message>,
    /// Shrink while pressed.
    press: bool,
    /// Ask for another frame after every frame.
    tick: bool,
}

struct PressState {
    pressed: bool,
    scale: Animated,
}

impl PressState {
    fn set_pressed(&mut self, pressed: bool) -> bool {
        self.set_pressed_at(pressed, clock::now())
    }

    fn set_pressed_at(&mut self, pressed: bool, now: f64) -> bool {
        if self.pressed == pressed {
            return false;
        }
        self.pressed = pressed;
        let (target, spring) = if pressed {
            (tuning::PRESSED_SCALE, tuning::PRESS)
        } else {
            (1.0, tuning::RELEASE)
        };
        self.scale.go(target, spring, now);
        true
    }

    /// How long until `drawn_scale` will actually change to a different stepped size, or `None`
    /// once the spring can no longer leave its destination's drawn step (snapping `scale` to rest
    /// so later frames stop requesting redraws).
    fn next_redraw_after(&mut self, now: f64) -> Option<Duration> {
        if self.scale.at_rest() {
            return None;
        }
        let current = drawn_scale(self.scale.value(now));
        let dest_scale = drawn_scale(self.scale.destination());
        for step in 1..=MAX_PROBE_STEPS {
            let dt = step as f64 * PROBE_STEP_SECS;
            let future = now + dt;
            if drawn_scale(self.scale.value(future)) != current {
                return Some(Duration::from_secs_f64(dt));
            }
            if current == dest_scale
                && self
                    .scale
                    .has_settled(future, SETTLE_DISTANCE, SETTLE_SPEED)
            {
                self.scale.jump(self.scale.destination());
                return None;
            }
        }
        Some(ONE_FRAME)
    }
}

/// The scale a control is drawn at: one of a few fixed sizes, so its letters are only ever
/// drawn at those sizes and stay sharp and cheap.
fn stepped(scale: f32) -> f32 {
    let step = (1.0 - tuning::PRESSED_SCALE) / tuning::PRESS_STEPS;
    1.0 - ((1.0 - scale) / step).round() * step
}

/// The effective scale passed to the renderer (`>= 1.0` draws unscaled at `1.0`).
fn drawn_scale(scale: f32) -> f32 {
    let s = stepped(scale);
    if s >= 1.0 {
        1.0
    } else {
        s
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Motion<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<PressState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(PressState {
            pressed: false,
            scale: Animated::resting(1.0, tuning::PRESS),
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
        let redrawn_at = match &event {
            Event::Window(window::Event::RedrawRequested(at)) => Some(*at),
            _ => None,
        };
        if self.press {
            let state = tree.state.downcast_mut::<PressState>();
            let bounds = layout.bounds();
            let changed = match &event {
                // The cursor follows the finger and, unlike a touch event's own position,
                // allows for the content having been scrolled.
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                | Event::Touch(touch::Event::FingerPressed { .. }) => {
                    cursor.is_over(bounds) && state.set_pressed(true)
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                | Event::Mouse(mouse::Event::CursorLeft)
                | Event::Touch(touch::Event::FingerLifted { .. })
                | Event::Touch(touch::Event::FingerLost { .. }) => state.set_pressed(false),
                _ => false,
            };
            if changed {
                shell.request_redraw(window::RedrawRequest::NextFrame);
            } else if let Some(at) = redrawn_at {
                if let Some(delay) = state.next_redraw_after(clock::now()) {
                    let request = if delay <= ONE_FRAME {
                        window::RedrawRequest::NextFrame
                    } else {
                        window::RedrawRequest::At(at + delay)
                    };
                    shell.request_redraw(request);
                }
            }
        }
        if self.tick {
            if let Some(at) = redrawn_at {
                shell.request_redraw(window::RedrawRequest::At(at + TICK));
            }
        }

        self.content.as_widget_mut().on_event(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        )
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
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
        let scale = if self.press {
            drawn_scale(
                tree.state
                    .downcast_ref::<PressState>()
                    .scale
                    .value(clock::now()),
            )
        } else {
            1.0
        };
        let draw = |renderer: &mut Renderer| {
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

        if scale >= 1.0 {
            draw(renderer);
            return;
        }
        // Scale about the centre: move the centre to the origin, scale, and move it back.
        let center = layout.bounds().center();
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
    use super::*;

    #[test]
    fn a_press_is_drawn_at_a_few_fixed_sizes() {
        assert_eq!(stepped(1.0), 1.0);
        assert!((stepped(tuning::PRESSED_SCALE) - tuning::PRESSED_SCALE).abs() < 1e-6);
        // A bounce that carries a hair past full size is still drawn at full size.
        assert_eq!(stepped(1.002), 1.0);

        let mut sizes = std::collections::BTreeSet::new();
        for i in 0..=1000 {
            let scale = 1.0 - (1.0 - tuning::PRESSED_SCALE) * i as f32 / 1000.0;
            sizes.insert((stepped(scale) * 100_000.0).round() as i32);
        }
        assert_eq!(sizes.len(), tuning::PRESS_STEPS as usize + 1);
    }

    #[test]
    fn pressing_twice_changes_nothing_and_release_springs_back() {
        let mut state = PressState {
            pressed: false,
            scale: Animated::resting(1.0, tuning::PRESS),
        };
        assert!(state.set_pressed(true));
        assert!(!state.set_pressed(true));
        assert_eq!(state.scale.destination(), tuning::PRESSED_SCALE);
        assert!(state.set_pressed(false));
        assert_eq!(state.scale.destination(), 1.0);
    }

    #[test]
    fn press_and_release_match_untrimmed_stepped_trajectory_and_stop_once_settled() {
        // Full press (1.0 -> PRESSED_SCALE), then full release (PRESSED_SCALE -> 1.0).
        for (start, target, spring) in [
            (1.0, tuning::PRESSED_SCALE, tuning::PRESS),
            (tuning::PRESSED_SCALE, 1.0, tuning::RELEASE),
        ] {
            let mut baseline = Animated::resting(start, spring);
            baseline.go(target, spring, 0.0);

            let mut trimmed = PressState {
                pressed: target < 1.0,
                scale: Animated::resting(start, spring),
            };
            trimmed.scale.go(target, spring, 0.0);

            let mut baseline_stopped_at = None;
            let mut trimmed_stopped_at = None;
            let mut baseline_redraws = 0usize;
            let mut trimmed_redraws = 0usize;
            let mut next_trimmed_wake = 0.0_f64;

            for ms in 0..=500 {
                let t = ms as f64 / 1000.0;
                // Sample every millisecond: the drawn stepped scale must match identically.
                assert_eq!(
                    drawn_scale(trimmed.scale.value(t)),
                    drawn_scale(baseline.value(t)),
                    "stepped scale diverged at t={t:.3}s (start={start}, target={target})"
                );

                // Simulate 60 Hz redraw checks (every ~16 ms).
                if ms % 16 == 0 {
                    if baseline.is_moving(t) {
                        baseline_redraws += 1;
                    } else if baseline_stopped_at.is_none() {
                        baseline_stopped_at = Some(t);
                    }
                    if trimmed_stopped_at.is_none() && t + 1e-9 >= next_trimmed_wake {
                        match trimmed.next_redraw_after(t) {
                            Some(delay) => {
                                trimmed_redraws += 1;
                                next_trimmed_wake = t + delay.as_secs_f64();
                            }
                            None => trimmed_stopped_at = Some(t),
                        }
                    }
                }
            }

            let trimmed_end = trimmed_stopped_at.expect("trimmed spring must settle");
            let baseline_end = baseline_stopped_at.expect("baseline spring must settle");
            assert!(
                trimmed_end < baseline_end,
                "trimmed ({trimmed_end:.3}s) should stop before baseline ({baseline_end:.3}s)"
            );
            assert!(
                trimmed_redraws < baseline_redraws,
                "trimmed redraws ({trimmed_redraws}) should be fewer than baseline ({baseline_redraws})"
            );
            assert!(trimmed.scale.at_rest());
            assert_eq!(drawn_scale(trimmed.scale.value(1.0)), drawn_scale(target));
        }
    }

    #[test]
    fn mid_flight_tap_release_preserves_exact_stepped_trajectory() {
        let mut baseline = Animated::resting(1.0, tuning::PRESS);
        baseline.go(tuning::PRESSED_SCALE, tuning::PRESS, 0.0);

        let mut trimmed = PressState {
            pressed: false,
            scale: Animated::resting(1.0, tuning::PRESS),
        };
        assert!(trimmed.set_pressed_at(true, 0.0));

        // Finger lifts after 60 ms while still shrinking downward.
        let lift_at = 0.060;
        let mut next_wake = 0.0_f64;
        for ms in 0..60 {
            let t = ms as f64 / 1000.0;
            assert_eq!(
                drawn_scale(trimmed.scale.value(t)),
                drawn_scale(baseline.value(t))
            );
            if ms % 16 == 0 && t + 1e-9 >= next_wake {
                if let Some(delay) = trimmed.next_redraw_after(t) {
                    next_wake = t + delay.as_secs_f64();
                }
            }
        }

        baseline.go(1.0, tuning::RELEASE, lift_at);
        assert!(trimmed.set_pressed_at(false, lift_at));
        next_wake = lift_at;

        let mut settled = false;
        for ms in 60..=500 {
            let t = ms as f64 / 1000.0;
            assert_eq!(
                drawn_scale(trimmed.scale.value(t)),
                drawn_scale(baseline.value(t)),
                "mid-flight release diverged at t={t:.3}s"
            );
            if !settled && ms % 16 == 0 && t + 1e-9 >= next_wake {
                match trimmed.next_redraw_after(t) {
                    Some(delay) => next_wake = t + delay.as_secs_f64(),
                    None => settled = true,
                }
            }
        }
        assert!(settled);
        assert!(trimmed.scale.at_rest());
    }
}
