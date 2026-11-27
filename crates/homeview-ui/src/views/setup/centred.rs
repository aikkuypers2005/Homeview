//! Words centred line by line. iced lays a wrapped paragraph out as a block with every line
//! starting at the left, however it is aligned; Apple centres each line of a title and its
//! sentence. This breaks the words into lines itself and centres each one.

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::text::{self, Paragraph as _, Renderer as _};
use iced::advanced::widget::{tree, Tree, Widget};
use iced::alignment::{Horizontal, Vertical};
use iced::{mouse, Color, Element, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme};

use crate::app::Message;

/// How tall a line is, as a share of the text size.
const LINE_HEIGHT: f32 = 1.3;

/// `words` in `size`-pixel `font`, wrapped to the width it is given, every line centred.
pub fn centred<'a>(
    words: impl Into<String>,
    size: f32,
    font: Font,
    color: Color,
) -> Element<'a, Message> {
    Element::new(Centred {
        words: words.into(),
        size,
        font,
        color,
    })
}

struct Centred {
    words: String,
    size: f32,
    font: Font,
    color: Color,
}

#[derive(Default)]
struct Lines {
    /// What the lines were worked out for: the words, their size and the width.
    made_for: Option<(String, f32, f32)>,
    lines: Vec<String>,
}

impl Centred {
    fn text<C>(&self, content: C, width: f32) -> text::Text<C> {
        text::Text {
            content,
            bounds: Size::new(width, self.size * LINE_HEIGHT),
            size: Pixels(self.size),
            line_height: text::LineHeight::Relative(LINE_HEIGHT),
            font: self.font,
            horizontal_alignment: Horizontal::Center,
            vertical_alignment: Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        }
    }

    fn width_of(&self, words: &str) -> f32 {
        <Renderer as text::Renderer>::Paragraph::with_text(self.text(words, f32::INFINITY))
            .min_width()
    }
}

/// Breaks `words` into lines no wider than `width`, as `measure` measures them. A word wider
/// than the whole width gets a line of its own.
pub fn break_lines(words: &str, width: f32, measure: impl Fn(&str) -> f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for paragraph in words.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let candidate = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if line.is_empty() || measure(&candidate) <= width {
                line = candidate;
            } else {
                lines.push(std::mem::replace(&mut line, word.to_string()));
            }
        }
        lines.push(line);
    }
    lines
}

impl Widget<Message, Theme, Renderer> for Centred {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Lines>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Lines::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &self,
        tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let width = limits.max().width;
        let state = tree.state.downcast_mut::<Lines>();
        let wanted = (self.words.clone(), self.size, width);
        if state.made_for.as_ref() != Some(&wanted) {
            state.lines = break_lines(&self.words, width, |words| self.width_of(words));
            state.made_for = Some(wanted);
        }
        let height = state.lines.len() as f32 * self.size * LINE_HEIGHT;
        layout::Node::new(Size::new(width, height))
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<Lines>();
        for (index, line) in state.lines.iter().enumerate() {
            let top = bounds.y + index as f32 * self.size * LINE_HEIGHT;
            renderer.fill_text(
                self.text(line.clone(), bounds.width),
                Point::new(bounds.center_x(), top),
                self.color,
                *viewport,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::break_lines;

    /// Every character is ten pixels wide.
    fn measure(words: &str) -> f32 {
        words.chars().count() as f32 * 10.0
    }

    #[test]
    fn words_are_kept_whole_and_each_line_fits() {
        let lines = break_lines("Choose how large text should be.", 120.0, measure);
        assert_eq!(lines, vec!["Choose how", "large text", "should be."]);
        assert!(lines.iter().all(|line| measure(line) <= 120.0));
    }

    #[test]
    fn a_word_too_wide_made_forany_line_gets_one_of_its_own() {
        let lines = break_lines("a Wi-Fi-netwerkinstellingen b", 50.0, measure);
        assert_eq!(lines, vec!["a", "Wi-Fi-netwerkinstellingen", "b"]);
    }

    #[test]
    fn a_short_sentence_stays_on_one_line() {
        assert_eq!(break_lines("Back", 500.0, measure), vec!["Back"]);
    }
}
