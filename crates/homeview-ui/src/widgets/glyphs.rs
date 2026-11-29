//! Small marks for the Wi-Fi list: a tick, a padlock, signal bars and the "more" circle.

use iced::widget::canvas::{self, Canvas, LineCap, LineJoin, Path, Stroke};
use iced::{mouse, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme};

use crate::widgets::cached::Cached;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Tick,
    Padlock,
    /// One to three bars lit, of three.
    Signal(u8),
    /// The letter i in a circle: more about this.
    Info,
}

/// A mark `size` pixels across.
pub fn glyph<'a, Message: 'a>(kind: Glyph, size: f32, color: Color) -> Element<'a, Message> {
    Canvas::new(Mark { kind, color })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

#[derive(Clone, Copy, PartialEq)]
struct Mark {
    kind: Glyph,
    color: Color,
}

impl<Message> canvas::Program<Message> for Mark {
    type State = Cached<Mark>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mark = *self;
        vec![state.draw(renderer, bounds.size(), mark, |frame| {
            let size = bounds.width.min(bounds.height);
            let at = |x: f32, y: f32| Point::new(x * size, y * size);
            let pen = |width: f32, color: Color| {
                Stroke::default()
                    .with_width(width * size)
                    .with_color(color)
                    .with_line_cap(LineCap::Round)
                    .with_line_join(LineJoin::Round)
            };
            let faint = Color {
                a: self.color.a * 0.28,
                ..self.color
            };
            match self.kind {
                Glyph::Tick => {
                    let tick = Path::new(|builder| {
                        builder.move_to(at(0.16, 0.54));
                        builder.line_to(at(0.40, 0.78));
                        builder.line_to(at(0.84, 0.24));
                    });
                    frame.stroke(&tick, pen(0.13, self.color));
                }
                Glyph::Padlock => {
                    let shackle = Path::new(|builder| {
                        builder.move_to(at(0.30, 0.46));
                        builder.line_to(at(0.30, 0.34));
                        builder.arc_to(at(0.30, 0.12), at(0.50, 0.12), 0.20 * size);
                        builder.arc_to(at(0.70, 0.12), at(0.70, 0.34), 0.20 * size);
                        builder.line_to(at(0.70, 0.46));
                    });
                    frame.stroke(&shackle, pen(0.10, self.color));
                    let body = Path::rounded_rectangle(
                        at(0.18, 0.44),
                        Size::new(0.64 * size, 0.46 * size),
                        (0.10 * size).into(),
                    );
                    frame.fill(&body, self.color);
                }
                Glyph::Signal(bars) => {
                    for bar in 0..3_u8 {
                        let height = 0.30 + 0.25 * f32::from(bar);
                        let shape = Path::rounded_rectangle(
                            at(0.10 + 0.30 * f32::from(bar), 0.90 - height),
                            Size::new(0.20 * size, height * size),
                            (0.06 * size).into(),
                        );
                        frame.fill(&shape, if bar < bars { self.color } else { faint });
                    }
                }
                Glyph::Info => {
                    frame.stroke(
                        &Path::circle(at(0.5, 0.5), 0.40 * size),
                        pen(0.08, self.color),
                    );
                    frame.fill(&Path::circle(at(0.5, 0.30), 0.065 * size), self.color);
                    frame.stroke(
                        &Path::line(at(0.5, 0.46), at(0.5, 0.72)),
                        pen(0.10, self.color),
                    );
                }
            }
        })]
    }
}
