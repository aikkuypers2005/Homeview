//! A list that scrolls the way lists do on a phone: it follows the finger, carries on when
//! flicked, slows down gradually, and stretches a little past its ends before settling back.
//!
//! The numbers are the ones iOS uses: speed falls to 99.8% each millisecond, and pulling past
//! an end moves the content by a shrinking share of the pull (0.55 at first).

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, RelativeOffset, Scrollable};
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{overlay, Clipboard, Shell};
use iced::{event, mouse, touch, window};
use iced::{
    Background, Border, Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme,
    Vector,
};

use super::spring::Animated;
use super::{clock, tuning};

/// A finger must travel this far before a press becomes a scroll rather than a tap.
const SLOP: f32 = 10.0;
/// A flick slower than this (pixels a second) does not carry on.
const SLOWEST_FLICK: f32 = 60.0;
/// Momentum ends when the content is slower than this.
const STOPPED: f32 = 12.0;
/// The finger's speed is measured over this long before it lifts.
const SPEED_WINDOW_SECS: f64 = 0.09;
/// One notch of a mouse wheel.
const WHEEL_LINE: f32 = 60.0;
const BAR_WIDTH: f32 = 5.0;
const BAR_MARGIN: f32 = 4.0;
const SHORTEST_BAR: f32 = 36.0;

/// Wraps `content` in a vertically scrolling list. It is as tall as its content, up to the
/// height it is given.
pub fn momentum_scroll<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> MomentumScroll<'a, Message> {
    MomentumScroll {
        content: content.into(),
        height: Length::Shrink,
    }
}

pub struct MomentumScroll<'a, Message> {
    content: Element<'a, Message>,
    height: Length,
}

impl<Message> MomentumScroll<'_, Message> {
    /// Sets the height of the list (it shrinks to its content by default).
    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.height = height.into();
        self
    }
}

impl<'a, Message: 'a> From<MomentumScroll<'a, Message>> for Element<'a, Message> {
    fn from(scroll: MomentumScroll<'a, Message>) -> Self {
        Element::new(scroll)
    }
}

/// How far content pulled `pull` pixels past an end actually moves, in a list `length` tall.
/// Follows the finger closely at first and less and less after that; never more than
/// `length`.
pub fn rubber_band(pull: f32, length: f32) -> f32 {
    if pull <= 0.0 || length <= 0.0 {
        return 0.0;
    }
    (1.0 - 1.0 / (pull * tuning::RUBBER_BAND / length + 1.0)) * length
}

/// Where flicked content is, and how fast, `elapsed` seconds after it was let go at `speed`
/// (pixels a second).
pub fn coast(speed: f32, elapsed: f32) -> (f32, f32) {
    // Speed falls by a fixed share every millisecond.
    let per_second = 1000.0 * tuning::SCROLL_DECELERATION.ln();
    let remaining = (per_second * elapsed.max(0.0)).exp();
    (speed * (remaining - 1.0) / per_second, speed * remaining)
}

/// A finger (or the mouse button) that is down on the list.
#[derive(Debug, Clone, Copy)]
struct Hold {
    /// `None` for the mouse.
    finger: Option<touch::Finger>,
    pressed_at: Point,
    offset_then: f32,
    /// The press has turned into a scroll.
    scrolling: bool,
    /// The finger set off sideways (a slider, say): this press will not scroll.
    sideways: bool,
    trail: Trail,
}

/// The last few places of a finger along one axis, for its speed when it lifts.
#[derive(Debug, Clone, Copy)]
pub struct Trail([(f64, f32); 4]);

impl Trail {
    pub fn starting(now: f64, at: f32) -> Self {
        Self([(now, at); 4])
    }

    pub fn add(&mut self, now: f64, at: f32) {
        self.0.rotate_left(1);
        self.0[3] = (now, at);
    }

    /// The finger's speed at `now` in pixels a second; zero if it had already stopped.
    pub fn speed(&self, now: f64) -> f32 {
        let (newest_time, newest) = self.0[3];
        if now - newest_time > SPEED_WINDOW_SECS {
            return 0.0;
        }
        self.0
            .iter()
            .find(|(time, _)| newest_time - time <= SPEED_WINDOW_SECS && *time < newest_time)
            .map_or(0.0, |(time, at)| {
                (newest - at) / (newest_time - time) as f32
            })
    }
}

#[derive(Debug, Clone, Copy)]
enum Motion {
    Still,
    /// Let go while moving: (offset then, speed then, time then).
    Coasting(f32, f32, f64),
    /// Returning to an end after overshooting it.
    Settling(Animated),
}

struct State {
    /// How far the content is scrolled. Outside 0..=furthest while stretched past an end.
    offset: f32,
    hold: Option<Hold>,
    motion: Motion,
    /// Opacity of the scroll bar.
    bar: Animated,
    bar_touched: f64,
}

impl State {
    /// Moves on to `now`. True while the list still needs frames.
    fn step(&mut self, now: f64, furthest: f32) -> bool {
        match self.motion {
            Motion::Still => {}
            Motion::Coasting(from, speed, since) => {
                let (travelled, speed_now) = coast(speed, (now - since) as f32);
                self.offset = from + travelled;
                self.bar_touched = now;
                let end = self.offset.clamp(0.0, furthest);
                if self.offset != end {
                    // Ran past an end: a spring takes over, carrying the speed.
                    let mut settle = Animated::resting(self.offset, tuning::SCROLL_SETTLE);
                    settle.throw(end, speed_now, tuning::SCROLL_SETTLE, now);
                    self.motion = Motion::Settling(settle);
                } else if speed_now.abs() < STOPPED {
                    self.motion = Motion::Still;
                }
            }
            Motion::Settling(settle) => {
                self.offset = settle.value(now);
                self.bar_touched = now;
                if settle.has_settled(now, 0.5, 8.0) {
                    self.offset = settle.destination();
                    self.motion = Motion::Still;
                } else {
                    self.motion = Motion::Settling(settle);
                }
            }
        }
        // The bar shows while the list moves and fades a moment after.
        let wanted = if now - self.bar_touched < tuning::SCROLL_BAR_LINGER_SECS {
            1.0
        } else {
            0.0
        };
        if self.bar.destination() != wanted {
            self.bar.go(wanted, tuning::FADE, now);
        }
        let bar_moving = self.bar.is_moving(now);
        !matches!(self.motion, Motion::Still) || bar_moving || wanted > 0.0
    }

    /// The finger has moved to `y`.
    fn drag_to(&mut self, y: f32, now: f64, furthest: f32, length: f32) {
        let Some(hold) = &mut self.hold else {
            return;
        };
        hold.trail.add(now, y);
        if !hold.scrolling {
            return;
        }
        let wanted = hold.offset_then + (hold.pressed_at.y - y);
        // Past an end the content follows only part of the way.
        self.offset = if wanted < 0.0 {
            -rubber_band(-wanted, length)
        } else if wanted > furthest {
            furthest + rubber_band(wanted - furthest, length)
        } else {
            wanted
        };
        self.bar_touched = now;
    }

    /// The finger has lifted.
    fn let_go(&mut self, now: f64, furthest: f32) {
        let Some(hold) = self.hold.take() else {
            return;
        };
        if !hold.scrolling {
            return;
        }
        // Content moves against the finger.
        let speed = -hold.trail.speed(now);
        let end = self.offset.clamp(0.0, furthest);
        self.motion = if self.offset != end {
            let mut settle = Animated::resting(self.offset, tuning::SCROLL_SETTLE);
            settle.throw(end, speed, tuning::SCROLL_SETTLE, now);
            Motion::Settling(settle)
        } else if speed.abs() >= SLOWEST_FLICK {
            Motion::Coasting(self.offset, speed, now)
        } else {
            Motion::Still
        };
    }
}

/// A list's scroll position as an operation sees it.
struct Reach<'a> {
    offset: &'a mut f32,
    furthest: f32,
}

impl Scrollable for Reach<'_> {
    fn snap_to(&mut self, offset: RelativeOffset) {
        *self.offset = (offset.y * self.furthest).clamp(0.0, self.furthest);
    }

    fn scroll_to(&mut self, offset: AbsoluteOffset) {
        *self.offset = offset.y.clamp(0.0, self.furthest);
    }

    fn scroll_by(&mut self, offset: AbsoluteOffset, _bounds: Rectangle, _content: Rectangle) {
        *self.offset = (*self.offset + offset.y).clamp(0.0, self.furthest);
    }
}
impl<Message> MomentumScroll<'_, Message> {
    /// How far the content can scroll, and the height of the list.
    fn range(layout: Layout<'_>) -> (f32, f32) {
        let length = layout.bounds().height;
        let content = layout
            .children()
            .next()
            .map_or(0.0, |content| content.bounds().height);
        ((content - length).max(0.0), length)
    }
}

impl<Message> Widget<Message, Theme, Renderer> for MomentumScroll<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            offset: 0.0,
            hold: None,
            motion: Motion::Still,
            bar: Animated::resting(0.0, tuning::FADE),
            bar_touched: f64::NEG_INFINITY,
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, self.height)
    }

    fn layout(
        &self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let limits = limits.width(Length::Fill).height(self.height);
        let content = self.content.as_widget().layout(
            &mut tree.children[0],
            renderer,
            &layout::Limits::new(Size::ZERO, Size::new(limits.max().width, f32::INFINITY)),
        );
        let size = limits.resolve(Length::Fill, self.height, content.size());
        layout::Node::with_children(size, vec![content])
    }

    fn operate(
        &self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let (furthest, _) = Self::range(layout);
        let content_bounds = layout
            .children()
            .next()
            .map_or(layout.bounds(), |content| content.bounds());
        let state = tree.state.downcast_mut::<State>();
        let translation = Vector::new(0.0, state.offset);
        // Lets an operation move the list (the screenshot run shows the end of a long pane).
        operation.scrollable(
            &mut Reach {
                offset: &mut state.offset,
                furthest,
            },
            None,
            layout.bounds(),
            content_bounds,
            translation,
        );
        operation.container(None, layout.bounds(), &mut |operation| {
            if let Some(content) = layout.children().next() {
                self.content.as_widget().operate(
                    &mut tree.children[0],
                    content,
                    renderer,
                    operation,
                );
            }
        });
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
        _viewport: &Rectangle,
    ) -> event::Status {
        let Some(content_layout) = layout.children().next() else {
            return event::Status::Ignored;
        };
        let bounds = layout.bounds();
        let (furthest, length) = Self::range(layout);
        let now = clock::now();
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();

        // The content sees the pointer where it would be if the list were not scrolled.
        let shift = Vector::new(0.0, state.offset.round());
        let over = cursor.position_over(bounds);
        let mut content_cursor = match over {
            Some(position) => mouse::Cursor::Available(position + shift),
            None => mouse::Cursor::Unavailable,
        };
        let visible = Rectangle {
            y: bounds.y + shift.y,
            ..bounds
        };
        let mut for_content = Some(event.clone());
        let mut captured = false;

        match &event {
            Event::Window(window::Event::RedrawRequested(_)) => {
                if state.step(now, furthest) {
                    shell.request_redraw(window::RedrawRequest::NextFrame);
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerPressed { .. }) => {
                if let Some(position) = over {
                    let finger = match &event {
                        Event::Touch(touch::Event::FingerPressed { id, .. }) => Some(*id),
                        _ => None,
                    };
                    // Catching a moving list stops it, and that touch is not a tap.
                    let was_moving = !matches!(state.motion, Motion::Still);
                    state.motion = Motion::Still;
                    state.hold = Some(Hold {
                        finger,
                        pressed_at: position,
                        offset_then: state.offset,
                        scrolling: was_moving,
                        sideways: false,
                        trail: Trail::starting(now, position.y),
                    });
                    if was_moving {
                        for_content = None;
                        captured = true;
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. })
            | Event::Touch(touch::Event::FingerMoved { .. }) => {
                let finger = match &event {
                    Event::Touch(touch::Event::FingerMoved { id, .. }) => Some(*id),
                    _ => None,
                };
                let position = match &event {
                    Event::Touch(touch::Event::FingerMoved { position, .. }) => Some(*position),
                    _ => cursor.position(),
                };
                if let (Some(hold), Some(position)) =
                    (state.hold.filter(|hold| hold.finger == finger), position)
                {
                    // The first few pixels decide what the press is: up or down scrolls,
                    // sideways belongs to whatever is under the finger.
                    let moved = position - hold.pressed_at;
                    let undecided = !hold.scrolling && !hold.sideways;
                    let far_enough = moved.x.abs().max(moved.y.abs()) > SLOP;
                    let began =
                        undecided && far_enough && moved.y.abs() >= moved.x.abs() && furthest > 0.0;
                    if undecided && far_enough && !began {
                        if let Some(hold) = &mut state.hold {
                            hold.sideways = true;
                        }
                    }
                    if began {
                        if let Some(hold) = &mut state.hold {
                            hold.scrolling = true;
                            // Scroll from here, so the content does not jump by the slop.
                            hold.pressed_at = position;
                        }
                        // Whatever was pressed under the finger is let go without a tap.
                        for_content = Some(match finger {
                            Some(id) => Event::Touch(touch::Event::FingerLost { id, position }),
                            None => Event::Mouse(mouse::Event::CursorLeft),
                        });
                        content_cursor = mouse::Cursor::Unavailable;
                    } else if hold.scrolling {
                        for_content = None;
                        captured = true;
                    }
                    state.drag_to(position.y, now, furthest, length);
                    if began || hold.scrolling {
                        shell.request_redraw(window::RedrawRequest::NextFrame);
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerLifted { .. })
            | Event::Touch(touch::Event::FingerLost { .. }) => {
                let finger = match &event {
                    Event::Touch(
                        touch::Event::FingerLifted { id, .. } | touch::Event::FingerLost { id, .. },
                    ) => Some(*id),
                    _ => None,
                };
                if let Some(hold) = state.hold.filter(|hold| hold.finger == finger) {
                    if hold.scrolling {
                        // The end of a scroll is not a tap on whatever is under the finger.
                        content_cursor = mouse::Cursor::Unavailable;
                        captured = true;
                    }
                    state.let_go(now, furthest);
                    shell.request_redraw(window::RedrawRequest::NextFrame);
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if over.is_some() => {
                let lines = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => y * WHEEL_LINE,
                    mouse::ScrollDelta::Pixels { y, .. } => *y,
                };
                if furthest > 0.0 {
                    state.motion = Motion::Still;
                    state.offset = (state.offset - lines).clamp(0.0, furthest);
                    state.bar_touched = now;
                    shell.request_redraw(window::RedrawRequest::NextFrame);
                    for_content = None;
                    captured = true;
                }
            }
            _ => {}
        }

        let status = match for_content {
            Some(event) => self.content.as_widget_mut().on_event(
                &mut children[0],
                event,
                content_layout,
                content_cursor,
                renderer,
                clipboard,
                shell,
                &visible,
            ),
            None => event::Status::Ignored,
        };
        if captured {
            event::Status::Captured
        } else {
            status
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<State>();
        let shift = Vector::new(0.0, state.offset.round());
        match (layout.children().next(), cursor.position_over(bounds)) {
            (Some(content), Some(position)) => self.content.as_widget().mouse_interaction(
                &tree.children[0],
                content,
                mouse::Cursor::Available(position + shift),
                &Rectangle {
                    y: bounds.y + shift.y,
                    ..bounds
                },
                renderer,
            ),
            _ => mouse::Interaction::None,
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
        let Some(content_layout) = layout.children().next() else {
            return;
        };
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let state = tree.state.downcast_ref::<State>();
        let (furthest, length) = Self::range(layout);
        // Whole pixels, so text stays sharp while it moves.
        let shift = Vector::new(0.0, state.offset.round());
        let scrolling = state.hold.is_some_and(|hold| hold.scrolling);
        let content_cursor = match cursor.position_over(bounds) {
            // Nothing lights up under a finger that is scrolling.
            Some(position) if !scrolling => mouse::Cursor::Available(position + shift),
            _ => mouse::Cursor::Unavailable,
        };

        renderer.with_layer(clip, |renderer| {
            renderer.with_translation(Vector::new(0.0, -shift.y), |renderer| {
                self.content.as_widget().draw(
                    &tree.children[0],
                    renderer,
                    theme,
                    style,
                    content_layout,
                    content_cursor,
                    &Rectangle {
                        y: clip.y + shift.y,
                        ..clip
                    },
                );
            });
        });

        let opacity = state.bar.value(clock::now());
        if furthest > 0.0 && opacity > 0.01 {
            let content = furthest + length;
            let track = length - 2.0 * BAR_MARGIN;
            // Stretched past an end, the bar shortens, as it does on iOS.
            let beyond = (-state.offset).max(state.offset - furthest).max(0.0);
            let bar = (track * length / content - beyond).max(SHORTEST_BAR.min(track));
            let travel = track - bar;
            let top = bounds.y + BAR_MARGIN + travel * (state.offset / furthest).clamp(0.0, 1.0);
            renderer.with_layer(clip, |renderer| {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: bounds.x + bounds.width - BAR_WIDTH - BAR_MARGIN,
                            y: top,
                            width: BAR_WIDTH,
                            height: bar,
                        },
                        border: Border {
                            radius: (BAR_WIDTH / 2.0).into(),
                            ..Border::default()
                        },
                        ..renderer::Quad::default()
                    },
                    Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.42 * opacity)),
                );
            });
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let offset = tree.state.downcast_ref::<State>().offset.round();
        let content = layout.children().next()?;
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            content,
            renderer,
            translation - Vector::new(0.0, offset),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> State {
        State {
            offset: 0.0,
            hold: None,
            motion: Motion::Still,
            bar: Animated::resting(0.0, tuning::FADE),
            bar_touched: f64::NEG_INFINITY,
        }
    }

    fn hold_at(y: f32, now: f64, offset: f32) -> Hold {
        Hold {
            finger: None,
            pressed_at: Point::new(100.0, y),
            offset_then: offset,
            scrolling: true,
            sideways: false,
            trail: Trail::starting(now, y),
        }
    }

    #[test]
    fn a_flick_carries_on_and_slows_to_a_stop() {
        // Worked by hand: at 0.998 a millisecond, content let go at 1000 px/s travels
        // 1000 / (1000 * -ln 0.998) = 499.5 px in all, and half of that in the first 346 ms.
        let (far, slow) = coast(1000.0, 10.0);
        assert!((far - 499.5).abs() < 0.5, "{far}");
        assert!(slow.abs() < 0.01);
        let (half, speed) = coast(1000.0, 0.346);
        assert!((half - 249.7).abs() < 1.0, "{half}");
        assert!((speed - 500.0).abs() < 2.0, "{speed}");
        // The other way round, mirrored.
        assert!((coast(-1000.0, 10.0).0 + 499.5).abs() < 0.5);
    }

    #[test]
    fn pulling_past_an_end_gives_less_and_less() {
        let length = 700.0;
        // A small pull moves the content by a little over half of it.
        let small = rubber_band(20.0, length);
        assert!(small > 9.0 && small < 11.0, "{small}");
        // A long pull moves it less than half as far, and never beyond the list's height.
        assert!(rubber_band(600.0, length) < 300.0);
        assert!(rubber_band(1.0e6, length) < length);
        assert_eq!(rubber_band(-5.0, length), 0.0);
        let mut last = 0.0;
        for pull in 1..400 {
            let moved = rubber_band(pull as f32, length);
            assert!(moved > last);
            last = moved;
        }
    }

    #[test]
    fn dragging_follows_the_finger_and_a_flick_keeps_going() {
        let (furthest, length) = (1000.0, 700.0);
        let mut state = fresh();
        state.hold = Some(hold_at(500.0, 0.0, 0.0));

        // Finger moves up 300 px in 60 ms: content scrolls 300 px.
        for step in 1..=6 {
            state.drag_to(
                500.0 - 50.0 * step as f32,
                0.01 * step as f64,
                furthest,
                length,
            );
        }
        assert_eq!(state.offset, 300.0);

        // Lifted while moving at 5000 px/s: it coasts on, then stops inside the list.
        state.let_go(0.06, furthest);
        assert!(matches!(state.motion, Motion::Coasting(..)));
        assert!(state.step(0.2, furthest));
        assert!(state.offset > 600.0, "{}", state.offset);
    }

    #[test]
    fn a_finger_that_stops_before_lifting_does_not_flick() {
        let mut state = fresh();
        state.hold = Some(hold_at(500.0, 0.0, 0.0));
        state.drag_to(400.0, 0.02, 1000.0, 700.0);
        state.let_go(0.5, 1000.0);
        assert!(matches!(state.motion, Motion::Still));
        assert_eq!(state.offset, 100.0);
    }

    #[test]
    fn overshoot_stretches_then_settles_exactly_on_the_end() {
        let (furthest, length) = (1000.0, 700.0);
        let mut state = fresh();
        state.hold = Some(hold_at(300.0, 0.0, 0.0));

        // Pulled down 200 px at the top: the content follows by less than that.
        state.drag_to(500.0, 0.05, furthest, length);
        assert!(
            state.offset < -60.0 && state.offset > -130.0,
            "{}",
            state.offset
        );

        state.let_go(0.5, furthest);
        assert!(matches!(state.motion, Motion::Settling(_)));
        let mut now = 0.5;
        while state.step(now, furthest) && now < 5.0 {
            now += 1.0 / 60.0;
        }
        assert_eq!(state.offset, 0.0);
        assert!(now < 4.0, "settled and the bar faded by {now}");

        // A flick that runs into the bottom end bounces back onto it.
        state.offset = 950.0;
        state.motion = Motion::Coasting(950.0, 3000.0, now);
        let mut furthest_reached: f32 = 0.0;
        let end = now + 3.0;
        while state.step(now, furthest) && now < end {
            furthest_reached = furthest_reached.max(state.offset);
            now += 1.0 / 60.0;
        }
        assert!(furthest_reached > furthest, "it overshoots a little");
        assert_eq!(state.offset, furthest);
    }
}
