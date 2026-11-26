//! The sideways push between full-screen steps, the way Apple's setup screens move from one
//! step to the next.
//!
//! Going forward, the new step slides in from the right edge while the step being left drifts
//! a third of the way to the left and fades into the black behind it. Going back is the same
//! film played backwards: the step being left slides out to the right, uncovering the earlier
//! step, which drifts back in from the left and brightens.

use iced::advanced::layout::{self, Layout};
use iced::advanced::overlay;
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{Clipboard, Shell};
use iced::{event, mouse, window};
use iced::{
    Background, Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector,
};

use super::spring::{Animated, Spring};
use super::{clock, probe, tuning};

/// Which way a push goes.
// Nothing uses the pager until the Setup Assistant arrives.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// To a later step: it comes in from the right.
    Forward,
    /// To an earlier step: it comes back in from the left.
    Back,
}

/// Shows one full-screen step at a time and pushes sideways from one to the next.
///
/// `key` names the step in `current`. When it changes, a push starts from the step that was
/// showing to the new one, in `direction`. The caller then passes the step being left as
/// `leaving`, and keeps passing it until `on_settled` arrives; after that, `None`.
///
/// While a push is under way neither step can be touched. A push turned round while it is
/// still moving (Back during a Forward push to the step just left, or the reverse) carries
/// on from where everything is, with no jump. A second push the same way does not: the step
/// in the middle jumps from the right side to the left. So the caller takes no Continue or
/// Back until `on_settled` has arrived. With `reduce_motion`, steps fade through black
/// instead of moving; with `instant`, the new step is simply there.
///
/// Each step is drawn on black, so steps with see-through backgrounds never show through one
/// another.
// Nothing uses the pager until the Setup Assistant arrives.
#[allow(dead_code)]
#[allow(clippy::too_many_arguments)]
pub fn pager<'a, Message: Clone + 'a>(
    key: u64,
    direction: Direction,
    leaving: Option<Element<'a, Message>>,
    current: Element<'a, Message>,
    reduce_motion: bool,
    instant: bool,
    on_settled: Message,
) -> Element<'a, Message> {
    Element::new(Pager {
        key,
        direction,
        leaving,
        current,
        reduce_motion,
        instant,
        on_settled,
    })
}

struct Pager<'a, Message> {
    key: u64,
    direction: Direction,
    leaving: Option<Element<'a, Message>>,
    current: Element<'a, Message>,
    reduce_motion: bool,
    instant: bool,
    on_settled: Message,
}

/// Where a step sits, as a share of the pager's width (negative is to the left), and how much
/// of it can be seen (0 hidden in the black, 1 fully there).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub offset: f32,
    pub shown: f32,
}

/// Where both steps are at one moment of a push, and which of them is drawn on top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Poses {
    pub leaving: Pose,
    pub current: Pose,
    pub current_on_top: bool,
}

/// Where both steps are, `progress` of the way through a push (0 just started, 1 finished).
///
/// Forward: the new step slides in from the right, on top, fully visible, while the old one
/// drifts `parallax` of the width to the left and fades. Back is exactly that played in
/// reverse: what Forward shows at some moment, Back shows at the opposite moment with the
/// two steps' roles swapped. That is also why a push turned around halfway carries on without
/// a jump.
///
/// With `reduce_motion` nothing moves: the old step fades out to black, then the new one fades
/// in. A true cross-fade would need each step drawn half see-through, which iced cannot do
/// without photographing it first; passing through black is honest on black setup screens.
pub fn poses(progress: f32, direction: Direction, parallax: f32, reduce_motion: bool) -> Poses {
    let progress = progress.clamp(0.0, 1.0);
    if reduce_motion {
        return Poses {
            leaving: Pose {
                offset: 0.0,
                shown: (1.0 - 2.0 * progress).max(0.0),
            },
            current: Pose {
                offset: 0.0,
                shown: (2.0 * progress - 1.0).max(0.0),
            },
            current_on_top: true,
        };
    }
    match direction {
        Direction::Forward => Poses {
            leaving: Pose {
                offset: -parallax * progress,
                shown: 1.0 - progress,
            },
            current: Pose {
                offset: 1.0 - progress,
                shown: 1.0,
            },
            current_on_top: true,
        },
        Direction::Back => {
            let remaining = 1.0 - progress;
            Poses {
                leaving: Pose {
                    offset: progress,
                    shown: 1.0,
                },
                current: Pose {
                    offset: -parallax * remaining,
                    shown: progress,
                },
                current_on_top: false,
            }
        }
    }
}

struct PagerState {
    key: u64,
    /// The step the last push left, whose widget state is kept in the second child tree so a
    /// push turned around gets it back exactly as it was.
    leaving_key: Option<u64>,
    direction: Direction,
    /// How far the later of the two steps has come in: 0 the earlier step fills the screen,
    /// 1 the later one does. Forward pushes run it up, Back pushes run it down, so turning a
    /// push around is simply sending it the other way, and the spring keeps its speed.
    ahead: Animated,
    /// Whether the push under way fades instead of moving (Reduce Motion when it started).
    fading: bool,
    settled_reported: bool,
}

impl PagerState {
    /// Progress of the push under way, 0 to 1.
    fn progress(&self, now: f64) -> f32 {
        let ahead = self.ahead.value(now);
        match self.direction {
            Direction::Forward => ahead,
            Direction::Back => 1.0 - ahead,
        }
    }
}

/// Where `ahead` stands when a push in `direction` has finished.
fn finished_at(direction: Direction) -> f32 {
    match direction {
        Direction::Forward => 1.0,
        Direction::Back => 0.0,
    }
}

impl<Message: Clone> Pager<'_, Message> {
    fn spring(&self) -> Spring {
        if self.reduce_motion {
            tuning::FADE
        } else {
            tuning::SETUP_PUSH
        }
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Pager<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<PagerState>()
    }

    fn state(&self) -> tree::State {
        // A pager starts at rest on its current step. If it is handed a leaving step straight
        // away there is nothing to push from, so it reports settled at once to let the caller
        // drop it.
        let end = finished_at(self.direction);
        tree::State::new(PagerState {
            key: self.key,
            leaving_key: None,
            direction: self.direction,
            ahead: Animated::resting(end, self.spring()),
            fading: self.reduce_motion,
            settled_reported: self.leaving.is_none(),
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![
            Tree::new(&self.current),
            self.leaving.as_ref().map_or_else(Tree::empty, Tree::new),
        ]
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<PagerState>();
        if state.key != self.key {
            // The step that was showing becomes the one being left, and keeps its widget
            // state. Going back to the step just left brings its state back too.
            if state.leaving_key == Some(self.key) {
                tree.children.swap(0, 1);
            } else {
                tree.children[1] = std::mem::replace(&mut tree.children[0], Tree::empty());
                tree.children[0] = Tree::new(&self.current);
            }
            state.leaving_key = Some(state.key);
            state.key = self.key;

            let now = clock::now();
            let target = finished_at(self.direction);
            if self.instant {
                state.ahead.jump(target);
            } else {
                // From rest, start at the far end. Mid-push, carry on from wherever things
                // are: a push the other way turns around, one the same way keeps going.
                if state.ahead.at_rest() {
                    state.ahead.jump(1.0 - target);
                }
                state.ahead.go(target, self.spring(), now);
                state.ahead.head_start(tuning::HEAD_START_SECS);
            }
            state.direction = self.direction;
            state.fading = self.reduce_motion;
            state.settled_reported = false;
        }
        if self.leaving.is_none() {
            state.leaving_key = None;
        }

        tree.children[0].diff(&self.current);
        match &self.leaving {
            Some(leaving) => tree.children[1].diff(leaving),
            None => tree.children[1] = Tree::empty(),
        }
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
        // Both steps get the whole pager, wherever they are drawn.
        let size = limits.max();
        let full = layout::Limits::new(size, size);
        let current = self
            .current
            .as_widget()
            .layout(&mut tree.children[0], renderer, &full);
        let leaving = match &self.leaving {
            Some(leaving) => leaving
                .as_widget()
                .layout(&mut tree.children[1], renderer, &full),
            None => layout::Node::new(size),
        };
        layout::Node::with_children(
            size,
            vec![
                current.move_to(Point::ORIGIN),
                leaving.move_to(Point::ORIGIN),
            ],
        )
    }

    fn operate(
        &self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(current) = layout.children().next() {
            self.current
                .as_widget()
                .operate(&mut tree.children[0], current, renderer, operation);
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
        let Some(current) = layout.children().next() else {
            return event::Status::Ignored;
        };
        let state = tree.state.downcast_mut::<PagerState>();
        if let Event::Window(window::Event::RedrawRequested(_)) = event {
            if state.ahead.is_moving(clock::now()) {
                shell.request_redraw(window::RedrawRequest::NextFrame);
            } else if !state.settled_reported {
                state.settled_reported = true;
                shell.publish(self.on_settled.clone());
            }
        }
        // A step on its way in or out cannot be touched, and the touch goes no further:
        // nothing behind the pager should react either.
        if !state.ahead.at_rest() && matches!(event, Event::Mouse(_) | Event::Touch(_)) {
            return event::Status::Captured;
        }
        self.current.as_widget_mut().on_event(
            &mut tree.children[0],
            event,
            current,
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
        let state = tree.state.downcast_ref::<PagerState>();
        match layout.children().next() {
            Some(current) if state.ahead.at_rest() => self.current.as_widget().mouse_interaction(
                &tree.children[0],
                current,
                cursor,
                viewport,
                renderer,
            ),
            _ => mouse::Interaction::None,
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        // Pop-ups belong to the step that can be touched, and only once it has arrived.
        if !tree.state.downcast_ref::<PagerState>().ahead.at_rest() {
            return None;
        }
        let current = layout.children().next()?;
        self.current
            .as_widget_mut()
            .overlay(&mut tree.children[0], current, renderer, translation)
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
        let mut children = layout.children();
        let (Some(current_layout), Some(leaving_layout)) = (children.next(), children.next())
        else {
            return;
        };
        let state = tree.state.downcast_ref::<PagerState>();
        let bounds = layout.bounds();
        let pushing = !state.ahead.at_rest();
        if pushing {
            probe::mark_moving();
        }
        let poses = poses(
            state.progress(clock::now()),
            state.direction,
            tuning::SETUP_PUSH_PARALLAX,
            state.fading,
        );
        // Nothing under a moving step reacts to the pointer, so nothing shows hover either.
        let cursor = if pushing {
            mouse::Cursor::Unavailable
        } else {
            cursor
        };

        let draw_step = |renderer: &mut Renderer,
                         element: &Element<'_, Message>,
                         child: &Tree,
                         step: Layout<'_>,
                         pose: Pose| {
            let offset = (pose.offset * bounds.width).round();
            if pose.shown <= 0.0 || offset.abs() >= bounds.width {
                return;
            }
            let shift = Vector::new(offset, 0.0);
            let backing = step.bounds();
            // The renderer paints each layer in a fixed order (rectangles first, words and
            // pictures last), whatever order things were drawn in. So anything that has to
            // cover what came before it gets a layer of its own, opened after it. Layers are
            // opened before shifting so they cut off at the pager's edges, not the step's.
            renderer.with_layer(bounds, |renderer| {
                renderer.with_translation(shift, |renderer| {
                    // Black behind the step, so the step beneath never shows through it.
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds: backing,
                            ..renderer::Quad::default()
                        },
                        Background::Color(Color::BLACK),
                    );
                    element
                        .as_widget()
                        .draw(child, renderer, theme, style, step, cursor, viewport);
                });
            });
            // Fading is a black veil of growing opacity over the step: one rectangle, and
            // exact on a black screen.
            if pose.shown < 1.0 {
                renderer.with_layer(bounds, |renderer| {
                    renderer.with_translation(shift, |renderer| {
                        renderer.fill_quad(
                            renderer::Quad {
                                bounds: backing,
                                ..renderer::Quad::default()
                            },
                            Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 1.0 - pose.shown)),
                        );
                    });
                });
            }
        };
        let draw_current = |renderer: &mut Renderer| {
            draw_step(
                renderer,
                &self.current,
                &tree.children[0],
                current_layout,
                poses.current,
            );
        };
        let draw_leaving = |renderer: &mut Renderer| {
            if let Some(leaving) = &self.leaving {
                draw_step(
                    renderer,
                    leaving,
                    &tree.children[1],
                    leaving_layout,
                    poses.leaving,
                );
            }
        };

        if poses.current_on_top {
            draw_leaving(renderer);
            draw_current(renderer);
        } else {
            draw_current(renderer);
            draw_leaving(renderer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARALLAX: f32 = 0.33;

    #[test]
    fn a_forward_push_starts_with_the_old_step_in_place_and_the_new_one_beyond_the_right_edge() {
        let start = poses(0.0, Direction::Forward, PARALLAX, false);
        assert_eq!(
            start.leaving,
            Pose {
                offset: 0.0,
                shown: 1.0
            }
        );
        assert_eq!(
            start.current,
            Pose {
                offset: 1.0,
                shown: 1.0
            }
        );
        assert!(start.current_on_top);
    }

    #[test]
    fn a_forward_push_ends_with_the_new_step_exactly_in_place_and_the_old_one_gone() {
        let end = poses(1.0, Direction::Forward, PARALLAX, false);
        assert_eq!(
            end.current,
            Pose {
                offset: 0.0,
                shown: 1.0
            }
        );
        assert_eq!(end.leaving.offset, -PARALLAX);
        assert_eq!(end.leaving.shown, 0.0);
    }

    #[test]
    fn halfway_forward_the_old_step_has_drifted_a_sixth_left_and_is_half_faded() {
        let half = poses(0.5, Direction::Forward, PARALLAX, false);
        assert!((half.leaving.offset + PARALLAX / 2.0).abs() < 1e-6);
        assert!((half.leaving.shown - 0.5).abs() < 1e-6);
        assert!((half.current.offset - 0.5).abs() < 1e-6);
        assert_eq!(half.current.shown, 1.0);
    }

    #[test]
    fn a_back_push_ends_with_the_earlier_step_exactly_in_place_and_the_other_off_to_the_right() {
        let end = poses(1.0, Direction::Back, PARALLAX, false);
        assert_eq!(end.current.offset, 0.0);
        assert_eq!(end.current.shown, 1.0);
        assert_eq!(
            end.leaving,
            Pose {
                offset: 1.0,
                shown: 1.0
            }
        );
        let start = poses(0.0, Direction::Back, PARALLAX, false);
        assert_eq!(
            start.leaving,
            Pose {
                offset: 0.0,
                shown: 1.0
            }
        );
        assert_eq!(start.current.offset, -PARALLAX);
        assert_eq!(start.current.shown, 0.0);
    }

    #[test]
    fn back_shows_what_forward_shows_at_the_opposite_moment_with_the_steps_swapped() {
        for step in 0..=20 {
            let progress = step as f32 / 20.0;
            let forward = poses(progress, Direction::Forward, PARALLAX, false);
            let back = poses(1.0 - progress, Direction::Back, PARALLAX, false);
            for (a, b) in [
                (forward.leaving, back.current),
                (forward.current, back.leaving),
            ] {
                assert!((a.offset - b.offset).abs() < 1e-6, "at {progress}");
                assert!((a.shown - b.shown).abs() < 1e-6, "at {progress}");
            }
            assert_ne!(forward.current_on_top, back.current_on_top);
        }
    }

    #[test]
    fn the_two_steps_always_cover_the_whole_screen_between_them() {
        for direction in [Direction::Forward, Direction::Back] {
            for step in 0..=20 {
                let poses = poses(step as f32 / 20.0, direction, PARALLAX, false);
                let (left, right) = if poses.leaving.offset < poses.current.offset {
                    (poses.leaving.offset, poses.current.offset)
                } else {
                    (poses.current.offset, poses.leaving.offset)
                };
                assert!(left <= 0.0 && right <= left + 1.0 && right >= 0.0);
            }
        }
    }

    #[test]
    fn with_reduce_motion_nothing_moves_and_the_steps_fade_through_black() {
        for direction in [Direction::Forward, Direction::Back] {
            let start = poses(0.0, direction, PARALLAX, true);
            assert_eq!(
                start.leaving,
                Pose {
                    offset: 0.0,
                    shown: 1.0
                }
            );
            assert_eq!(start.current.shown, 0.0);
            let half = poses(0.5, direction, PARALLAX, true);
            assert_eq!((half.leaving.shown, half.current.shown), (0.0, 0.0));
            let end = poses(1.0, direction, PARALLAX, true);
            assert_eq!(
                end.current,
                Pose {
                    offset: 0.0,
                    shown: 1.0
                }
            );
            assert_eq!(end.leaving.shown, 0.0);
            for step in 0..=20 {
                let poses = poses(step as f32 / 20.0, direction, PARALLAX, true);
                assert_eq!((poses.leaving.offset, poses.current.offset), (0.0, 0.0));
            }
        }
    }

    #[test]
    fn progress_beyond_either_end_is_held_at_that_end() {
        let over = poses(1.02, Direction::Forward, PARALLAX, false);
        assert_eq!(over, poses(1.0, Direction::Forward, PARALLAX, false));
        let under = poses(-0.02, Direction::Back, PARALLAX, false);
        assert_eq!(under, poses(0.0, Direction::Back, PARALLAX, false));
    }

    #[test]
    fn turning_a_push_around_halfway_leaves_every_step_where_it_was() {
        // Forward 3 to 4 is halfway when Back to 3 is asked for. The pager keeps `ahead`
        // where it is, so Back starts at progress 1 - 0.5: step 3 (now current) must be
        // where it was as the leaving step, and step 4 (now leaving) where it was as current.
        let ahead = 0.37;
        let forward = poses(ahead, Direction::Forward, PARALLAX, false);
        let back = poses(1.0 - ahead, Direction::Back, PARALLAX, false);
        assert!((forward.leaving.offset - back.current.offset).abs() < 1e-6);
        assert!((forward.leaving.shown - back.current.shown).abs() < 1e-6);
        assert!((forward.current.offset - back.leaving.offset).abs() < 1e-6);
    }
}
