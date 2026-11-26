//! The Homeview logo: a house with a view. Inside the house is a screen showing the glow of
//! the Home Screen; around it, the same colours fill an app-icon shape.
//!
//! It is drawn as shapes, so it is sharp at any size. The same numbers are in
//! `scripts/make-logo.ps1`, which writes the picture files in `assets/logo`.

use iced::widget::canvas::{self, gradient, Canvas, Gradient, LineJoin, Path, Stroke};
use iced::{mouse, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme};

/// The outline is a superellipse with this exponent, as an iOS app icon's is.
const OUTLINE_POWER: f32 = 5.0;
const SKY: Color = Color::from_rgb(0.208, 0.839, 0.961);
const ROSE: Color = Color::from_rgb(0.941, 0.282, 0.608);
const SCREEN: Color = Color::from_rgb(0.086, 0.086, 0.110);
/// The house, as fractions of the logo's size: roof peak, then clockwise.
const HOUSE: [(f32, f32); 5] = [
    (0.50, 0.245),
    (0.775, 0.475),
    (0.775, 0.745),
    (0.225, 0.745),
    (0.225, 0.475),
];
/// Width of the round pen that softens the house's corners.
const HOUSE_ROUNDING: f32 = 0.085;

/// The logo, `size` pixels across.
pub fn logo<'a, Message: 'a>(size: f32) -> Element<'a, Message> {
    Canvas::new(Logo)
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

struct Logo;

/// Points around the outline, for a logo `size` across.
fn outline(size: f32) -> Vec<Point> {
    let radius = size / 2.0;
    (0..120)
        .map(|step| {
            let angle = step as f32 / 120.0 * std::f32::consts::TAU;
            let (sin, cos) = angle.sin_cos();
            let along =
                |value: f32| value.signum() * value.abs().powf(2.0 / OUTLINE_POWER) * radius;
            Point::new(radius + along(cos), radius + along(sin))
        })
        .collect()
}

fn closed(points: &[Point]) -> Path {
    Path::new(|builder| {
        if let Some((first, rest)) = points.split_first() {
            builder.move_to(*first);
            for point in rest {
                builder.line_to(*point);
            }
            builder.close();
        }
    })
}

impl<Message> canvas::Program<Message> for Logo {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let size = bounds.width.min(bounds.height);
        let at = |x: f32, y: f32| Point::new(x * size, y * size);
        let glow = |from: Point, to: Point| {
            Gradient::Linear(
                gradient::Linear::new(from, to)
                    .add_stop(0.0, SKY)
                    .add_stop(1.0, ROSE),
            )
        };

        // The icon shape, in the colours of the Home Screen, slightly deepened.
        let shape = closed(&outline(size));
        frame.fill(&shape, glow(at(0.12, 0.0), at(0.88, 1.0)));
        frame.fill(&shape, Color::from_rgba(0.24, 0.08, 0.47, 0.18));

        // The house.
        let house: Vec<Point> = HOUSE.iter().map(|(x, y)| at(*x, *y)).collect();
        let house = closed(&house);
        frame.fill(&house, Color::WHITE);
        frame.stroke(
            &house,
            Stroke::default()
                .with_width(HOUSE_ROUNDING * size)
                .with_color(Color::WHITE)
                .with_line_join(LineJoin::Round),
        );

        // The view: a screen in the house, with the Home Screen's glow on it.
        let rounded = |x: f32, y: f32, w: f32, h: f32, r: f32| {
            Path::rounded_rectangle(at(x, y), Size::new(w * size, h * size), (r * size).into())
        };
        frame.fill(&rounded(0.315, 0.47, 0.37, 0.225, 0.04), SCREEN);
        frame.fill(
            &rounded(0.345, 0.50, 0.31, 0.165, 0.025),
            glow(at(0.345, 0.52), at(0.655, 0.645)),
        );
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outline_fills_its_box_and_the_house_sits_inside_it() {
        let points = outline(100.0);
        let (mut left, mut right) = (f32::MAX, f32::MIN);
        for point in &points {
            assert!(point.x >= -0.01 && point.x <= 100.01 && point.y >= -0.01 && point.y <= 100.01);
            left = left.min(point.x);
            right = right.max(point.x);
        }
        assert!(left < 0.5 && right > 99.5, "it reaches both edges");
        // Squarer than a circle: the corner on the diagonal is well outside a circle's.
        let corner = points[15];
        assert!(corner.x > 90.0 && corner.y > 90.0, "{corner:?}");
        // The house, pen included, keeps clear of the outline.
        for (x, y) in HOUSE {
            assert!(x - HOUSE_ROUNDING / 2.0 > 0.15 && x + HOUSE_ROUNDING / 2.0 < 0.85);
            assert!(y - HOUSE_ROUNDING / 2.0 > 0.15 && y + HOUSE_ROUNDING / 2.0 < 0.85);
        }
    }
}
