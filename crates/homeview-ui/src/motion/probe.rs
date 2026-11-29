//! Frame timing for `--bench`: when each frame was presented, what it cost, and whether
//! something was moving.
//!
//! Switched off unless a benchmark is running. Off, every call here is one atomic load and
//! the screen is built and drawn exactly as without it. On, the renderer's measuring
//! (`iced_wgpu::bench`, see `vendor/iced_wgpu/PATCH.md`) records every presented frame with
//! the time spent in each phase, and this module adds the phases only the app can see:
//! handling messages, building the screen, layout, widget events and drawing.

use std::fmt::{self, Write as _};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{overlay, Clipboard, Shell};
use iced::{event, mouse, Element, Event, Length, Rectangle, Size, Vector};
pub use iced_wgpu::bench::{Frame, Phase};

static ON: AtomicBool = AtomicBool::new(false);

pub fn enable() {
    ON.store(true, Ordering::Relaxed);
    iced_wgpu::bench::enable();
}

pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Something that moves on its own (a sliding panel) was drawn in this frame.
pub fn mark_moving() {
    iced_wgpu::bench::moving();
}

/// The stage has drawn a frame. `moving` says whether a transition was under way.
pub fn frame(moving: bool) {
    if moving {
        iced_wgpu::bench::moving();
    }
}

/// The frames presented since the last call.
pub fn take() -> Vec<Frame> {
    iced_wgpu::bench::take()
}

/// The time now when measuring; `None` when off.
pub fn start() -> Option<Instant> {
    iced_wgpu::bench::start()
}

pub fn finish(phase: Phase, started: Option<Instant>) {
    iced_wgpu::bench::finish(phase, started);
}

/// Lists a message with the frame it ends up in, by the start of how it prints. Printing
/// stops after a few dozen characters, so a message carrying a picture costs no more than
/// one carrying a number.
pub fn message(message: &impl fmt::Debug) {
    if !is_on() {
        return;
    }
    let mut name = Bounded(String::new());
    let _ = write!(name, "{message:?}");
    iced_wgpu::bench::message(name.0);
}

const NAME_LIMIT: usize = 48;

struct Bounded(String);

impl fmt::Write for Bounded {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for c in text.chars() {
            if self.0.len() >= NAME_LIMIT {
                return Err(fmt::Error);
            }
            self.0.push(c);
        }
        Ok(())
    }
}

/// Wraps the whole screen so its diff, layout, events and drawing are timed. When the
/// benchmark is off the screen is handed back untouched.
pub fn measured<'a, Message: 'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    if is_on() {
        Element::new(Measured { content })
    } else {
        content
    }
}

/// Passes everything straight to its content, with the same state tree, so nothing about
/// the screen changes; only the clock is read around the calls.
struct Measured<'a, Message> {
    content: Element<'a, Message>,
}

impl<Message> Widget<Message, iced::Theme, iced::Renderer> for Measured<'_, Message> {
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        let started = start();
        self.content.as_widget().diff(tree);
        finish(Phase::Diff, started);
    }

    fn layout(
        &self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let started = start();
        let node = self.content.as_widget().layout(tree, renderer, limits);
        finish(Phase::Layout, started);
        node
    }

    fn operate(
        &self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget()
            .operate(tree, layout, renderer, operation);
    }

    fn on_event(
        &mut self,
        tree: &mut Tree,
        event: Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) -> event::Status {
        let started = start();
        let status = self.content.as_widget_mut().on_event(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
        finish(Phase::Events, started);
        status
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let started = start();
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
        finish(Phase::Draw, started);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, translation)
    }
}

/// A frame drawn at 59.95 Hz that takes longer than this has missed at least one refresh.
pub const BUDGET_MS: f32 = 1000.0 / 59.95 * 1.5;

/// One frame, as the report shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameCost {
    /// Milliseconds since the tap (or the start of the rest) when it was presented.
    pub at_ms: f32,
    /// Milliseconds since the frame before (or the tap, whichever was later).
    pub gap_ms: f32,
    /// Milliseconds in each phase, in the order of `Phase::ALL`.
    pub phases_ms: [f32; 16],
    pub passes: u32,
    pub draws: u32,
    pub uploads: u32,
    pub moving: bool,
    pub messages: Vec<String>,
    /// Passes by kind (their label), so the report can say who owns them.
    pub pass_kinds: Vec<(&'static str, u32)>,
}

impl FrameCost {
    /// The time the frame took that no phase accounts for: waiting in the event loop for
    /// a timer or a wake-up, and whatever else the program did in between.
    pub fn other_ms(&self) -> f32 {
        (self.gap_ms - self.phases_ms.iter().sum::<f32>()).max(0.0)
    }

    /// Time spent preparing data for the graphics chip.
    pub fn prepare_ms(&self) -> f32 {
        [
            Phase::Text,
            Phase::Quads,
            Phase::Meshes,
            Phase::Images,
            Phase::Primitives,
        ]
        .iter()
        .map(|phase| self.phase(*phase))
        .sum()
    }

    pub fn phase(&self, phase: Phase) -> f32 {
        self.phases_ms[phase as usize]
    }
}

/// Turns the renderer's frames into costs measured from `from`.
pub fn costs(from: Instant, frames: &[Frame]) -> Vec<FrameCost> {
    let mut previous = from;
    frames
        .iter()
        .filter(|frame| frame.at >= from)
        .map(|frame| {
            let cost = FrameCost {
                at_ms: ms(frame.at.duration_since(from)),
                gap_ms: ms(frame.at.duration_since(previous)),
                phases_ms: frame.micros.map(|micros| micros as f32 / 1000.0),
                passes: frame.passes,
                draws: frame.draws,
                uploads: frame.uploads,
                moving: frame.moving,
                messages: frame.messages.clone(),
                pass_kinds: frame.pass_kinds.clone(),
            };
            previous = frame.at;
            cost
        })
        .collect()
}

fn ms(duration: std::time::Duration) -> f32 {
    duration.as_secs_f32() * 1000.0
}

/// What one transition's frames say about how smooth it was.
#[derive(Debug, Clone, PartialEq)]
pub struct Pacing {
    /// Milliseconds from the tap to the first frame that shows movement.
    pub first_frame_ms: f32,
    /// Frames drawn while the transition was moving.
    pub frames: usize,
    pub median_ms: f32,
    pub worst_ms: f32,
    /// Share of frames that took more than one and a half times the median, 0 to 1.
    pub late_share: f32,
}

/// Works out the pacing of a transition from its frame costs (see [`costs`]).
pub fn pacing(costs: &[FrameCost]) -> Option<Pacing> {
    let moving: Vec<f32> = costs
        .iter()
        .filter(|cost| cost.moving)
        .map(|cost| cost.at_ms)
        .collect();
    let first = *moving.first()?;
    let mut gaps: Vec<f32> = moving.windows(2).map(|pair| pair[1] - pair[0]).collect();
    if gaps.is_empty() {
        return None;
    }
    let worst = gaps.iter().copied().fold(0.0, f32::max);
    gaps.sort_by(f32::total_cmp);
    let median = gaps[gaps.len() / 2];
    let late = gaps.iter().filter(|gap| **gap > median * 1.5).count();
    Some(Pacing {
        first_frame_ms: first,
        frames: moving.len(),
        median_ms: median,
        worst_ms: worst,
        late_share: late as f32 / gaps.len() as f32,
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn frame(at: Instant, moving: bool) -> Frame {
        Frame {
            at,
            micros: [0; 16],
            passes: 1,
            draws: 2,
            uploads: 0,
            moving,
            messages: Vec::new(),
            pass_kinds: Vec::new(),
        }
    }

    #[test]
    fn pacing_counts_only_moving_frames_after_the_tap() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let frames = [
            frame(at(0), false),
            frame(at(10), true),
            frame(at(27), true),
            frame(at(44), true),
            frame(at(94), true),
            frame(at(111), true),
            frame(at(300), false),
        ];
        let pacing = pacing(&costs(at(5), &frames)).unwrap();
        assert_eq!(pacing.frames, 5);
        assert!((pacing.first_frame_ms - 5.0).abs() < 0.01);
        assert!((pacing.median_ms - 17.0).abs() < 0.01);
        assert!((pacing.worst_ms - 50.0).abs() < 0.01);
        assert!((pacing.late_share - 0.25).abs() < 0.001);

        let still = [frame(at(1), true), frame(at(400), false)];
        assert_eq!(super::pacing(&costs(at(5), &still)), None);
    }

    #[test]
    fn a_frame_is_timed_from_the_frame_before_or_the_tap_whichever_is_later() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut slow = frame(at(30), true);
        slow.micros[Phase::Draw as usize] = 4_000;
        slow.micros[Phase::Text as usize] = 2_500;
        let costs = costs(at(10), &[frame(at(0), false), slow, frame(at(47), true)]);
        assert_eq!(costs.len(), 2);
        assert!((costs[0].gap_ms - 20.0).abs() < 0.01);
        assert!((costs[0].other_ms() - 13.5).abs() < 0.01);
        assert!((costs[0].prepare_ms() - 2.5).abs() < 0.01);
        assert!((costs[1].gap_ms - 17.0).abs() < 0.01);
    }

    #[test]
    fn a_message_is_listed_by_the_start_of_how_it_prints() {
        let long = format!("Home({})", "x".repeat(1000));
        let mut name = Bounded(String::new());
        assert!(write!(name, "{long:?}").is_err());
        assert_eq!(name.0, format!("\"Home({}", "x".repeat(NAME_LIMIT - 6)));
    }
}
