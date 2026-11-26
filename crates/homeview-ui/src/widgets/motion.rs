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
        if self.pressed == pressed {
            return false;
        }
        self.pressed = pressed;
        let (target, spring) = if pressed {
            (tuning::PRESSED_SCALE, tuning::PRESS)
        } else {
            (1.0, tuning::RELEASE)
        };
        self.scale.go(target, spring, clock::now());
        true
    }
}

/// The scale a control is drawn at: one of a few fixed sizes, so its letters are only ever
/// drawn at those sizes and stay sharp and cheap.
fn stepped(scale: f32) -> f32 {
    let step = (1.0 - tuning::PRESSED_SCALE) / tuning::PRESS_STEPS;
    1.0 - ((1.0 - scale) / step).round() * step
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
            if changed || (redrawn_at.is_some() && state.scale.is_moving(clock::now())) {
                shell.request_redraw(window::RedrawRequest::NextFrame);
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
            stepped(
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
}
