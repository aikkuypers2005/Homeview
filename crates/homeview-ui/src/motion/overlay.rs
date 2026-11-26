//! Things that sit above every layer and come and go on their own: panels that slide in from
//! an edge (the keyboard, the banner) and the dimming over a sleeping screen.

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{Clipboard, Shell};
use iced::{event, mouse, touch, window};
use iced::{
    Background, Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector,
};

use super::spring::{Animated, Spring};
use super::{clock, probe, tuning};

/// The screen edge a panel slides in from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
}

/// A panel that slides in from an edge and back out. It takes the size it needs, is centred
/// along the edge, and sits `margin` away from it.
///
/// While `present` is false the panel slides away; `on_gone` is sent when it is out of sight.
/// The caller keeps the panel in the tree until then.
pub fn slide<'a, Message: Clone + 'a>(
    edge: Edge,
    margin: f32,
    present: bool,
    spring: Spring,
    instant: bool,
    on_gone: Message,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(Slide {
        edge,
        margin,
        present,
        spring,
        instant,
        on_gone,
        content: content.into(),
    })
}

struct Slide<'a, Message> {
    edge: Edge,
    margin: f32,
    present: bool,
    spring: Spring,
    instant: bool,
    on_gone: Message,
    content: Element<'a, Message>,
}

struct SlideState {
    /// 0 out of sight, 1 in place.
    shown: Animated,
    present: bool,
    gone_reported: bool,
}

/// How far the panel is from its place, in whole pixels, `shown` of the way in.
fn slide_offset(edge: Edge, travel: f32, shown: f32) -> f32 {
    let away = ((1.0 - shown) * travel).round();
    match edge {
        Edge::Top => -away,
        Edge::Bottom => away,
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Slide<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<SlideState>()
    }

    fn state(&self) -> tree::State {
        // A panel that is created present slides in from out of sight.
        let mut shown = Animated::resting(0.0, self.spring);
        if self.present {
            if self.instant {
                shown.jump(1.0);
            } else {
                shown.go(1.0, self.spring, clock::now());
                shown.head_start(tuning::HEAD_START_SECS);
            }
        }
        tree::State::new(SlideState {
            shown,
            present: self.present,
            gone_reported: !self.present,
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<SlideState>();
        if state.present != self.present {
            state.present = self.present;
            state.gone_reported = false;
            let target = if self.present { 1.0 } else { 0.0 };
            if self.instant {
                state.shown.jump(target);
            } else {
                state.shown.go(target, self.spring, clock::now());
                state.shown.head_start(tuning::HEAD_START_SECS);
            }
        }
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.max();
        let node = self.content.as_widget().layout(
            &mut tree.children[0],
            renderer,
            &layout::Limits::new(Size::ZERO, size),
        );
        let panel = node.size();
        let y = match self.edge {
            Edge::Top => self.margin,
            Edge::Bottom => size.height - panel.height - self.margin,
        };
        let node = node.move_to(Point::new(
            ((size.width - panel.width) / 2.0).round(),
            y.round(),
        ));
        layout::Node::with_children(size, vec![node])
    }

    fn operate(
        &self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(panel) = layout.children().next() {
            self.content
                .as_widget()
                .operate(&mut tree.children[0], panel, renderer, operation);
        }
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
        let Some(panel) = layout.children().next() else {
            return event::Status::Ignored;
        };
        let state = tree.state.downcast_mut::<SlideState>();
        if let Event::Window(window::Event::RedrawRequested(_)) = event {
            if state.shown.is_moving(clock::now()) {
                shell.request_redraw(window::RedrawRequest::NextFrame);
            } else if !state.present && !state.gone_reported {
                state.gone_reported = true;
                shell.publish(self.on_gone.clone());
            }
        }
        if !state.present {
            return event::Status::Ignored;
        }
        self.content.as_widget_mut().on_event(
            &mut tree.children[0],
            event,
            panel,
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
        match layout.children().next() {
            Some(panel) => self.content.as_widget().mouse_interaction(
                &tree.children[0],
                panel,
                cursor,
                viewport,
                renderer,
            ),
            None => mouse::Interaction::None,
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
        let Some(panel) = layout.children().next() else {
            return;
        };
        let state = tree.state.downcast_ref::<SlideState>();
        let shown = state.shown.value(clock::now());
        if shown <= 0.0 && !state.present {
            return;
        }
        if !state.shown.at_rest() {
            probe::mark_moving();
        }
        // Far enough to clear the edge, shadow included.
        let travel = panel.bounds().height + self.margin + 64.0;
        let offset = Vector::new(0.0, slide_offset(self.edge, travel, shown));
        renderer.with_translation(offset, |renderer| {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                panel,
                cursor,
                viewport,
            );
        });
    }
}

/// A black veil over the whole window that fades in and out. While `visible`, a press on it
/// sends `on_press` and goes no further (used to wake a sleeping screen without activating
/// whatever was under the finger).
pub fn veil<'a, Message: Clone + 'a>(
    visible: bool,
    darkness: f32,
    spring: Spring,
    instant: bool,
    on_press: Message,
) -> Element<'a, Message> {
    Element::new(Veil {
        visible,
        darkness,
        spring,
        instant,
        on_press,
    })
}

struct Veil<Message> {
    visible: bool,
    darkness: f32,
    spring: Spring,
    instant: bool,
    on_press: Message,
}

struct VeilState {
    alpha: Animated,
    visible: bool,
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Veil<Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<VeilState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(VeilState {
            alpha: Animated::resting(if self.visible { self.darkness } else { 0.0 }, self.spring),
            visible: self.visible,
        })
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<VeilState>();
        if state.visible != self.visible {
            state.visible = self.visible;
            let target = if self.visible { self.darkness } else { 0.0 };
            if self.instant {
                state.alpha.jump(target);
            } else {
                state.alpha.go(target, self.spring, clock::now());
            }
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn on_event(
        &mut self,
        tree: &mut Tree,
        event: Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) -> event::Status {
        let state = tree.state.downcast_mut::<VeilState>();
        match event {
            Event::Window(window::Event::RedrawRequested(_)) => {
                if state.alpha.is_moving(clock::now()) {
                    shell.request_redraw(window::RedrawRequest::NextFrame);
                }
                event::Status::Ignored
            }
            Event::Mouse(mouse::Event::ButtonPressed(_))
            | Event::Touch(touch::Event::FingerPressed { .. })
                if self.visible =>
            {
                shell.publish(self.on_press.clone());
                event::Status::Captured
            }
            // While the screen sleeps nothing under the veil reacts.
            Event::Mouse(_) | Event::Touch(_) if self.visible => event::Status::Captured,
            _ => event::Status::Ignored,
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
        let alpha = tree
            .state
            .downcast_ref::<VeilState>()
            .alpha
            .value(clock::now());
        if alpha > 0.001 {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: layout.bounds(),
                    ..renderer::Quad::default()
                },
                Background::Color(Color::from_rgba(0.0, 0.0, 0.0, alpha.clamp(0.0, 1.0))),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_start_beyond_their_edge_and_land_on_whole_pixels() {
        assert_eq!(slide_offset(Edge::Bottom, 300.0, 0.0), 300.0);
        assert_eq!(slide_offset(Edge::Top, 160.0, 0.0), -160.0);
        assert_eq!(slide_offset(Edge::Bottom, 300.0, 1.0), 0.0);
        let partway = slide_offset(Edge::Bottom, 301.0, 0.37);
        assert_eq!(partway, partway.round());
        // A bounce carries the panel slightly past its place, then back.
        assert!(slide_offset(Edge::Top, 160.0, 1.03) > 0.0);
    }
}
