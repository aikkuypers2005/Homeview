//! Movement that the stock widgets cannot do: drawing something shifted or scaled, and making
//! a control shrink a little while a finger is on it.
//!
//! Both only change how the content is drawn. Layout and touch targets stay where they are.

use std::time::Instant;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{overlay, Clipboard, Shell};
use iced::{event, mouse, touch, window};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Transformation, Vector};

/// Size of a pressed control relative to its resting size.
const PRESSED_SCALE: f32 = 0.955;
/// Time constant of the press animation in seconds: after this long, about two thirds of the
/// way there.
const PRESS_TAU: f32 = 0.055;
const SETTLED: f32 = 0.0015;

/// Draws `content` moved by `offset` and scaled about its centre.
pub fn transformed<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    offset: Vector,
    scale: f32,
) -> Element<'a, Message> {
    // Always wrapped, even when nothing moves, so the content keeps its state (scroll
    // position and the like) when an animation starts or ends.
    Element::new(Motion {
        content: content.into(),
        offset,
        scale,
        press: false,
    })
}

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
        offset: Vector::ZERO,
        scale: 1.0,
        press: true,
    })
}

struct Motion<'a, Message> {
    content: Element<'a, Message>,
    offset: Vector,
    scale: f32,
    /// Whether to add the press animation on top.
    press: bool,
}

/// Where the press animation is. The scale eases from `from` towards its target, starting
/// at `since`.
struct PressState {
    pressed: bool,
    from: f32,
    since: Instant,
}

impl PressState {
    fn target(&self) -> f32 {
        if self.pressed {
            PRESSED_SCALE
        } else {
            1.0
        }
    }

    fn scale_at(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.since).as_secs_f32();
        let target = self.target();
        target + (self.from - target) * (-elapsed / PRESS_TAU).exp()
    }

    fn is_moving(&self, now: Instant) -> bool {
        (self.scale_at(now) - self.target()).abs() > SETTLED
    }

    fn set_pressed(&mut self, pressed: bool) -> bool {
        if self.pressed == pressed {
            return false;
        }
        let now = Instant::now();
        self.from = self.scale_at(now);
        self.since = now;
        self.pressed = pressed;
        true
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Motion<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<PressState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(PressState {
            pressed: false,
            from: 1.0,
            since: Instant::now(),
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
        if self.press {
            let state = tree.state.downcast_mut::<PressState>();
            let bounds = layout.bounds();
            let changed = match &event {
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                    cursor.is_over(bounds) && state.set_pressed(true)
                }
                // The cursor follows the finger and, unlike the event's own position, allows
                // for the content having been scrolled.
                Event::Touch(touch::Event::FingerPressed { .. }) => {
                    cursor.is_over(bounds) && state.set_pressed(true)
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                | Event::Mouse(mouse::Event::CursorLeft)
                | Event::Touch(touch::Event::FingerLifted { .. })
                | Event::Touch(touch::Event::FingerLost { .. }) => state.set_pressed(false),
                _ => false,
            };
            let redrawing = matches!(event, Event::Window(window::Event::RedrawRequested(_)));
            if changed || (redrawing && state.is_moving(Instant::now())) {
                shell.request_redraw(window::RedrawRequest::NextFrame);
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
        let press_scale = if self.press {
            tree.state
                .downcast_ref::<PressState>()
                .scale_at(Instant::now())
        } else {
            1.0
        };
        let scale = self.scale * press_scale;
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

        if self.offset == Vector::ZERO && (scale - 1.0).abs() < SETTLED {
            draw(renderer);
            return;
        }
        // Scale about the centre: move the centre to the origin, scale, and move it back.
        let center = layout.bounds().center();
        let transformation =
            Transformation::translate(center.x + self.offset.x, center.y + self.offset.y)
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
    fn press_scale_eases_towards_its_target_and_settles() {
        let start = Instant::now();
        let mut state = PressState {
            pressed: false,
            from: 1.0,
            since: start,
        };
        assert!(!state.is_moving(start), "at rest nothing moves");

        assert!(state.set_pressed(true));
        assert!(!state.set_pressed(true), "pressing twice changes nothing");
        let since = state.since;
        let early = state.scale_at(since + Duration::from_millis(20));
        let late = state.scale_at(since + Duration::from_millis(400));
        assert!(early < 1.0 && early > PRESSED_SCALE, "{early}");
        assert!((late - PRESSED_SCALE).abs() < SETTLED, "{late}");
        assert!(state.is_moving(since + Duration::from_millis(20)));
        assert!(!state.is_moving(since + Duration::from_millis(400)));
    }
}
