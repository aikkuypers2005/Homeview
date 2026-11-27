//! Hello: greetings in several languages, each written from left to right as if by a pen,
//! held, then faded, over a slow glow in the logo's colours. A tap anywhere begins setup.

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::text::{self, Paragraph as _, Renderer as _};
use iced::advanced::widget::{tree, Tree, Widget};
use iced::advanced::Shell;
use iced::alignment::{Horizontal, Vertical};
use iced::widget::{mouse_area, shader, stack};
use iced::{event, mouse, window};
use iced::{Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme};

use crate::app::{Message, SetupMessage};
use crate::motion::{clock, tuning};
use crate::theme::{self, type_scale, UiAccessSettings};
use crate::widgets::aura_background::HomePodAura;

/// The handwriting typeface (Borel, SIL Open Font License; the licence is beside the file).
/// Only Hello uses it.
pub const FONT_HANDWRITING: Font = Font::with_name("Borel");

/// The greetings, in the order they are written. They are greetings, not translations: they
/// stay as they are whatever language is chosen.
pub const GREETINGS: [&str; 9] = [
    "hello", "hallo", "bonjour", "hola", "ciao", "olá", "hej", "ahoj", "merhaba",
];

/// The logo's colours, for the glow: sky, rose, and a violet between them.
const GLOW: [[f32; 3]; 3] = [
    [0.208, 0.839, 0.961],
    [0.941, 0.282, 0.608],
    [0.42, 0.0, 0.78],
];

/// Borel's letters reach well above and below the line, so it needs this much line height.
const LINE_HEIGHT: f32 = 2.1;
/// How far strokes may run out past the letters' own width, before the first letter and after
/// the last, as a share of the lettering's size. The pen starts close to the first letter so
/// ink shows from the first moment; the end leaves room for a trailing flourish.
const LEAD_IN: f32 = 0.04;
const OVERHANG: f32 = 0.2;
/// The lettering's size as a share of the screen's width.
const LETTERING_SHARE: f32 = 0.115;

/// Which greeting shows `elapsed` seconds after Hello appeared, and how far along it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Greeting {
    pub index: usize,
    /// How much of it has been written, from 0 (nothing) to 1 (all of it).
    pub written: f32,
    /// How much it has faded: 1 fully there, 0 gone.
    pub opacity: f32,
}

/// One greeting from its first stroke to the start of the next.
fn round_secs() -> f64 {
    tuning::HELLO_WRITE_SECS
        + tuning::HELLO_HOLD_SECS
        + tuning::HELLO_FADE_SECS
        + tuning::HELLO_GAP_SECS
}

/// A pen starts and ends a word a little slower than it moves through the middle.
fn pen(share: f64) -> f32 {
    let share = share.clamp(0.0, 1.0);
    let eased = 0.5 - 0.5 * (std::f64::consts::PI * share).cos();
    (0.4 * share + 0.6 * eased) as f32
}

/// The greeting on screen `elapsed` seconds after Hello appeared. With `reduce_motion` it is
/// not written stroke by stroke: the whole word fades in instead, and fades out as usual.
pub fn greeting_at(elapsed: f64, reduce_motion: bool) -> Greeting {
    let elapsed = elapsed.max(0.0);
    let round = (elapsed / round_secs()).floor();
    let index = (round as usize) % GREETINGS.len();
    let t = elapsed - round * round_secs();
    let fade_starts = tuning::HELLO_WRITE_SECS + tuning::HELLO_HOLD_SECS;
    let fade_out = if t < fade_starts {
        1.0
    } else {
        (1.0 - (t - fade_starts) / tuning::HELLO_FADE_SECS).max(0.0)
    };
    if reduce_motion {
        let fade_in = (t / tuning::HELLO_FADE_SECS).min(1.0);
        return Greeting {
            index,
            written: 1.0,
            opacity: (fade_in.min(fade_out)) as f32,
        };
    }
    Greeting {
        index,
        written: pen(t / tuning::HELLO_WRITE_SECS),
        opacity: fade_out as f32,
    }
}

/// How bright "Tap to begin" is: nothing until the first greeting is written, then it fades
/// in and breathes slowly. With `reduce_motion` it stays still once it is there.
pub fn hint_opacity(elapsed: f64, reduce_motion: bool) -> f32 {
    let shown_for = elapsed - tuning::HELLO_WRITE_SECS;
    if shown_for <= 0.0 {
        return 0.0;
    }
    let fade_in = (shown_for / tuning::HELLO_HINT_FADE_IN_SECS).min(1.0) as f32;
    if reduce_motion {
        return fade_in;
    }
    let breath = (std::f64::consts::TAU * shown_for / tuning::HELLO_HINT_BREATH_SECS).cos();
    let dim = tuning::HELLO_HINT_DIMMEST;
    let level = dim + (1.0 - dim) * (0.5 + 0.5 * breath as f32);
    fade_in * level
}

/// The moment screenshot runs show: the first greeting written and held.
pub const PICTURED_AT: f64 = tuning::HELLO_WRITE_SECS + 0.6;

/// Hello, the whole screen. `since` is when it appeared on the animation clock; `frozen`
/// shows one fixed moment instead (screenshot runs).
pub fn view<'a>(
    since: f64,
    frozen: Option<f64>,
    viewport: Size,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let glow: Element<'a, Message> = shader(HomePodAura {
        energy: tuning::HELLO_GLOW_ENERGY,
        palette: GLOW,
        alert: false,
        reduce_motion: access.reduce_motion,
        paused: false,
        instant: frozen.is_some(),
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into();
    let lettering = Element::new(Lettering {
        since,
        frozen,
        reduce_motion: access.reduce_motion,
        size: (viewport.width * LETTERING_SHARE).clamp(120.0, 260.0),
        hint: homeview_i18n::tr("Tap to begin"),
        hint_size: access.px(type_scale::HEADLINE + 2.0),
    });
    mouse_area(
        stack![glow, lettering]
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .on_press(Message::Setup(SetupMessage::Begin))
    .into()
}

/// Draws the greeting being written and the hint under it.
struct Lettering {
    since: f64,
    frozen: Option<f64>,
    reduce_motion: bool,
    size: f32,
    hint: &'static str,
    hint_size: f32,
}

#[derive(Default)]
struct LetteringState {
    /// The width of each greeting at `measured_at` pixels, so the pen knows where a word ends.
    widths: Vec<f32>,
    measured_at: f32,
}

impl Lettering {
    fn text<C>(&self, content: C, size: f32, font: Font, width: f32) -> text::Text<C> {
        text::Text {
            content,
            bounds: Size::new(width, size * LINE_HEIGHT),
            size: Pixels(size),
            line_height: text::LineHeight::Relative(LINE_HEIGHT),
            font,
            horizontal_alignment: Horizontal::Center,
            vertical_alignment: Vertical::Center,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        }
    }
}

impl Widget<Message, Theme, Renderer> for Lettering {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<LetteringState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(LetteringState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &self,
        tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<LetteringState>();
        if state.measured_at != self.size || state.widths.len() != GREETINGS.len() {
            state.widths = GREETINGS
                .iter()
                .map(|greeting| {
                    let measure = self.text(*greeting, self.size, FONT_HANDWRITING, f32::INFINITY);
                    <Renderer as text::Renderer>::Paragraph::with_text(measure).min_width()
                })
                .collect();
            state.measured_at = self.size;
        }
        layout::Node::new(limits.max())
    }

    fn on_event(
        &mut self,
        _tree: &mut Tree,
        event: Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) -> event::Status {
        if self.frozen.is_none() {
            if let Event::Window(window::Event::RedrawRequested(_)) = event {
                shell.request_redraw(window::RedrawRequest::NextFrame);
            }
        }
        event::Status::Ignored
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
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<LetteringState>();
        let elapsed = self.frozen.unwrap_or_else(|| clock::now() - self.since);
        let greeting = greeting_at(elapsed, self.reduce_motion);
        let word = GREETINGS[greeting.index];
        let width = state
            .widths
            .get(greeting.index)
            .copied()
            .unwrap_or(bounds.width);
        let centre = Point::new(bounds.center_x(), bounds.center_y() - self.size * 0.12);

        // The pen's path runs from a little before the word to a little after it.
        let start = centre.x - width / 2.0 - self.size * LEAD_IN;
        let end = centre.x + width / 2.0 + self.size * OVERHANG;
        let pen_at = start + (end - start) * greeting.written;
        let softness = if greeting.written < 1.0 {
            self.size * tuning::HELLO_PEN_SOFTNESS
        } else {
            0.0
        };
        let ink = |alpha: f32| Color {
            a: alpha.clamp(0.0, 1.0),
            ..theme::SYSTEM_WHITE
        };
        let lettering = self.text(word.to_string(), self.size, FONT_HANDWRITING, bounds.width);
        let strip = |from: f32, to: f32| Rectangle {
            x: from.floor(),
            y: bounds.y,
            width: (to - from).max(0.0).ceil(),
            height: bounds.height,
        };
        let mut draw_word = |clip: Rectangle, alpha: f32| {
            if clip.width <= 0.0 || alpha <= 0.0 {
                return;
            }
            renderer.fill_text(lettering.clone(), centre, ink(alpha), clip);
        };

        // What the pen has passed is fully inked; just behind the pen the ink thins out, so
        // the word seems to flow from its tip instead of being uncovered by a hard edge.
        let solid_to = pen_at - softness;
        draw_word(strip(bounds.x, solid_to), greeting.opacity);
        if softness > 0.0 {
            let steps = tuning::HELLO_PEN_STEPS.max(1);
            let slice = softness / steps as f32;
            for step in 0..steps {
                let from = solid_to + slice * step as f32;
                let thinning = 1.0 - (step as f32 + 0.5) / steps as f32;
                draw_word(strip(from, from + slice), greeting.opacity * thinning);
            }
        }

        let hint_alpha = hint_opacity(elapsed, self.reduce_motion);
        if hint_alpha > 0.0 {
            let hint = self.text(
                self.hint.to_string(),
                self.hint_size,
                theme::FONT_SEMIBOLD,
                bounds.width,
            );
            let at = Point::new(bounds.center_x(), bounds.y + bounds.height - 120.0);
            renderer.fill_text(
                text::Text {
                    line_height: text::LineHeight::default(),
                    ..hint
                },
                at,
                Color {
                    a: hint_alpha,
                    ..theme::SYSTEM_WHITE
                },
                bounds,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WRITE: f64 = tuning::HELLO_WRITE_SECS;
    const HOLD: f64 = tuning::HELLO_HOLD_SECS;
    const FADE: f64 = tuning::HELLO_FADE_SECS;

    #[test]
    fn hello_starts_unwritten_and_is_written_left_to_right_by_its_time() {
        let start = greeting_at(0.0, false);
        assert_eq!(start.index, 0);
        assert_eq!(start.written, 0.0);
        assert_eq!(start.opacity, 1.0);

        let mut last = 0.0;
        for tenth in 1..=13 {
            let now = greeting_at(WRITE * f64::from(tenth) / 13.0, false);
            assert!(now.written > last, "the pen only moves forward");
            last = now.written;
        }
        assert_eq!(greeting_at(WRITE, false).written, 1.0);
        let halfway = greeting_at(WRITE / 2.0, false).written;
        assert!(
            (halfway - 0.5).abs() < 0.01,
            "halfway in time is halfway along: {halfway}"
        );
    }

    #[test]
    fn a_written_greeting_is_held_then_faded_then_the_next_begins() {
        let held = greeting_at(WRITE + HOLD / 2.0, false);
        assert_eq!((held.index, held.written, held.opacity), (0, 1.0, 1.0));

        let fading = greeting_at(WRITE + HOLD + FADE / 2.0, false);
        assert_eq!(fading.index, 0);
        assert!((fading.opacity - 0.5).abs() < 1e-6);

        let gone = greeting_at(WRITE + HOLD + FADE + 0.01, false);
        assert_eq!(gone.opacity, 0.0);

        let next = greeting_at(round_secs() + 0.01, false);
        assert_eq!(next.index, 1, "hallo follows hello");
        assert!(next.written < 0.05);
        assert_eq!(GREETINGS[next.index], "hallo");
    }

    #[test]
    fn after_the_last_greeting_it_starts_again_with_hello() {
        let all = GREETINGS.len() as f64;
        assert_eq!(
            greeting_at(round_secs() * (all - 1.0) + 0.1, false).index,
            8
        );
        assert_eq!(greeting_at(round_secs() * all + 0.1, false).index, 0);
    }

    #[test]
    fn with_reduce_motion_a_greeting_fades_in_whole_instead_of_being_written() {
        let start = greeting_at(0.0, true);
        assert_eq!((start.written, start.opacity), (1.0, 0.0));
        let half = greeting_at(FADE / 2.0, true);
        assert!((half.opacity - 0.5).abs() < 1e-6);
        assert_eq!(greeting_at(WRITE, true).opacity, 1.0);
    }

    #[test]
    fn tap_to_begin_waits_for_the_first_word_then_breathes_but_never_vanishes() {
        assert_eq!(hint_opacity(WRITE / 2.0, false), 0.0);
        let mut dimmest = f32::MAX;
        let mut brightest = 0.0_f32;
        for step in 0..200 {
            let at = WRITE + tuning::HELLO_HINT_FADE_IN_SECS + f64::from(step) * 0.05;
            let level = hint_opacity(at, false);
            dimmest = dimmest.min(level);
            brightest = brightest.max(level);
        }
        assert!(dimmest >= tuning::HELLO_HINT_DIMMEST - 1e-3);
        assert!(brightest > 0.99);
        assert_eq!(
            hint_opacity(WRITE + 5.0, true),
            1.0,
            "still with Reduce Motion"
        );
    }

    #[test]
    fn every_greeting_is_written_in_lower_case_letters_the_typeface_has() {
        // Borel was checked to have each of these letters; anything new must be checked too.
        let known = "abcdefghijklmnopqrstuvwxyzá";
        for greeting in GREETINGS {
            assert!(
                greeting.chars().all(|c| known.contains(c)),
                "{greeting} has a letter nobody checked"
            );
        }
    }
}
