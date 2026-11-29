//! The ring that empties as the time to press the Hue Bridge button runs out.

use homeview_i18n::tr;
use iced::widget::canvas::{self, Canvas, Path, Stroke};
use iced::widget::{column, container, stack, text};
use iced::{mouse, Alignment, Color, Element, Length, Radians, Rectangle, Renderer, Theme};

use crate::theme::{self, type_scale, UiAccessSettings};

/// How long the hub waits for the button, in seconds. The ring is full at this many.
const LINK_WINDOW_SECS: u32 = 30;
const RING_SIZE: f32 = 112.0;
const RING_THICKNESS: f32 = 8.0;

/// How much of the ring is still filled with `seconds_left` to go.
fn remaining_fraction(seconds_left: u32) -> f32 {
    (seconds_left as f32 / LINK_WINDOW_SECS as f32).clamp(0.0, 1.0)
}

/// Draws the ring with the seconds left as a number in its middle.
pub(super) fn countdown_ring<'a, Message: 'a>(
    seconds_left: u32,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let ring = Canvas::new(Ring {
        fraction: remaining_fraction(seconds_left),
        high_contrast: access.high_contrast,
    })
    .width(Length::Fixed(RING_SIZE))
    .height(Length::Fixed(RING_SIZE));

    let reading = container(
        column![
            text(seconds_left.to_string())
                .size(access.px(type_scale::TITLE))
                .font(theme::FONT_BOLD)
                .color(theme::TEXT_PRIMARY),
            text(tr("seconds"))
                .size(access.px(type_scale::CAPTION))
                .color(theme::IOS_GRAY),
        ]
        .align_x(Alignment::Center),
    )
    .width(Length::Fixed(RING_SIZE))
    .height(Length::Fixed(RING_SIZE))
    .center_x(Length::Fixed(RING_SIZE))
    .center_y(Length::Fixed(RING_SIZE));

    stack![ring, reading].into()
}

#[derive(Clone, Copy, PartialEq)]
struct Ring {
    fraction: f32,
    high_contrast: bool,
}

impl<Message> canvas::Program<Message> for Ring {
    type State = crate::widgets::cached::Cached<Ring>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let ring = *self;
        vec![state.draw(renderer, bounds.size(), ring, |frame| {
            let center = frame.center();
            let radius = (bounds.width.min(bounds.height) - RING_THICKNESS) / 2.0;
            let stroke = |color: Color| {
                Stroke::default()
                    .with_width(RING_THICKNESS)
                    .with_line_cap(canvas::LineCap::Round)
                    .with_color(color)
            };

            // The empty track, then the time left drawn over it clockwise from the top.
            let track_alpha = if self.high_contrast { 0.32 } else { 0.14 };
            frame.stroke(
                &Path::circle(center, radius),
                stroke(Color::from_rgba(1.0, 1.0, 1.0, track_alpha)),
            );
            if self.fraction > 0.0 {
                let top = -std::f32::consts::FRAC_PI_2;
                let remaining = Path::new(|builder| {
                    builder.arc(canvas::path::Arc {
                        center,
                        radius,
                        start_angle: Radians(top),
                        end_angle: Radians(top + self.fraction * std::f32::consts::TAU),
                    });
                });
                frame.stroke(&remaining, stroke(theme::SYSTEM_BLUE));
            }
        })]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_is_full_at_the_start_and_empty_at_the_end() {
        assert_eq!(remaining_fraction(LINK_WINDOW_SECS), 1.0);
        assert_eq!(remaining_fraction(0), 0.0);
        assert_eq!(remaining_fraction(15), 0.5);
    }

    #[test]
    fn more_time_than_expected_still_draws_a_full_ring() {
        assert_eq!(remaining_fraction(LINK_WINDOW_SECS * 3), 1.0);
    }
}
