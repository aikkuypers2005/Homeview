//! The turning activity indicator shown while something is being looked for or loaded.

use iced::widget::canvas::{self, Canvas, Path, Stroke};
use iced::{mouse, Color, Element, Length, Point, Rectangle, Renderer, Theme};

use crate::motion::clock;
use crate::widgets::cached::Cached;
use crate::widgets::motion::ticking;

const SPOKES: usize = 8;
/// Full turns per second.
const TURNS_PER_SECOND: f32 = 1.1;

/// A spinner `size` pixels across. It turns while `moving`; with Reduce Motion it is passed
/// false and stands still.
pub fn spinner<'a, Message: 'a>(size: f32, color: Color, moving: bool) -> Element<'a, Message> {
    ticking(
        Canvas::new(Spinner { color, moving })
            .width(Length::Fixed(size))
            .height(Length::Fixed(size)),
        moving,
    )
}

struct Spinner {
    color: Color,
    moving: bool,
}

/// Which spoke is brightest at `phase`.
fn leading_spoke(phase: f32) -> usize {
    let turns = (phase * TURNS_PER_SECOND).rem_euclid(1.0);
    ((turns * SPOKES as f32) as usize).min(SPOKES - 1)
}

impl<Message> canvas::Program<Message> for Spinner {
    type State = Cached<(Color, usize)>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let lead = leading_spoke(if self.moving { clock::phase() } else { 0.0 });
        vec![
            state.draw(renderer, bounds.size(), (self.color, lead), |frame| {
                let center = frame.center();
                let radius = bounds.width.min(bounds.height) / 2.0;

                for spoke in 0..SPOKES {
                    // Spokes fade the further they trail behind the leading one.
                    let behind = (lead + SPOKES - spoke) % SPOKES;
                    let alpha = 1.0 - behind as f32 / SPOKES as f32 * 0.82;
                    let angle = spoke as f32 / SPOKES as f32 * std::f32::consts::TAU
                        - std::f32::consts::FRAC_PI_2;
                    let (sin, cos) = angle.sin_cos();
                    let from = Point::new(
                        center.x + cos * radius * 0.48,
                        center.y + sin * radius * 0.48,
                    );
                    let to = Point::new(
                        center.x + cos * radius * 0.92,
                        center.y + sin * radius * 0.92,
                    );
                    frame.stroke(
                        &Path::line(from, to),
                        Stroke::default()
                            .with_width((radius * 0.20).max(1.5))
                            .with_line_cap(canvas::LineCap::Round)
                            .with_color(Color {
                                a: self.color.a * alpha,
                                ..self.color
                            }),
                    );
                }
            }),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_leading_spoke_advances_and_wraps() {
        assert_eq!(leading_spoke(0.0), 0);
        let one_turn = 1.0 / TURNS_PER_SECOND;
        // Sampled in the middle of a spoke's turn, away from the rounding at its edges.
        assert_eq!(leading_spoke(one_turn * 0.55), 4);
        assert_eq!(leading_spoke(one_turn * 1.55), 4);
        assert_eq!(leading_spoke(one_turn * 0.95), SPOKES - 1);
        // Never out of range, whatever the clock says.
        for step in 0..1000 {
            assert!(leading_spoke(step as f32 * 0.0137) < SPOKES);
        }
        assert!(leading_spoke(-0.2) < SPOKES);
    }
}
