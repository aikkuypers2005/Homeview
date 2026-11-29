//! The Homeview logo: a white house with a chimney and three slider holes, sitting on an
//! app-icon shape filled with the Home Screen's cyan-to-rose glow.
//!
//! It is drawn as shapes, so it is sharp at any size. The same numbers are in
//! `scripts/make-logo.ps1`, which writes the picture files in `assets/logo`.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use iced::widget::canvas::{self, gradient, Canvas, Gradient, Path};
use iced::{mouse, Color, Element, Length, Point, Rectangle, Renderer, Theme};

/// The outline is a superellipse with this exponent, as an iOS app icon's is.
const OUTLINE_POWER: f32 = 5.0;
const SKY: Color = Color::from_rgb(0.208, 0.839, 0.961);
const ROSE: Color = Color::from_rgb(0.941, 0.282, 0.608);
const VEIL: Color = Color::from_rgba(0.24, 0.08, 0.47, 0.18);

// House geometry in `assets/logo/source.png` (1024 x 1012) coordinates, shared with
// `scripts/make-logo.ps1`.
const SRC_CX: f32 = 512.0;
const SRC_CY: f32 = 504.35;
const SRC_WIDTH: f32 = 524.8;
const HOUSE_WIDTH_FRACTION: f32 = 0.62;
const HOUSE_CENTER_Y_FRACTION: f32 = 0.49;

/// Pixel width of the white house in `os/boot/homeos-splash.tga` (and `.png`), matching
/// `scripts/make-logo.ps1`. The kernel centres that TGA on black, so the house's bounding-box
/// centre sits at `SPLASH_CENTER_OFFSET_PX` from the screen's centre on any display. Homeview's
/// first screen will draw the white house at this exact pixel size and place so the hand-over
/// from the boot logo is seamless.
#[allow(dead_code)]
pub const SPLASH_HOUSE_WIDTH_PX: f32 = 240.0;

/// Offset in pixels of the boot splash house's bounding-box centre from the screen's centre.
/// Because `os/boot/homeos-splash.tga` pads the house evenly on all four sides and the kernel
/// centres the image, the house sits at the exact horizontal and vertical centre `(0.0, 0.0)`.
#[allow(dead_code)]
pub const SPLASH_CENTER_OFFSET_PX: (f32, f32) = (0.0, 0.0);

const EAVE_DX: f32 = 234.7;
const EAVE_Y: f32 = 512.0;
const PEAK_BY: f32 = 282.5;
const R_EAVE: f32 = 27.7;
const R_PEAK: f32 = 45.0;

const CHIM_X0: f32 = 633.0;
const CHIM_X1: f32 = 726.0;
const CHIM_Y0: f32 = 316.0;
const CHIM_R: f32 = 18.0;

const BODY_X0: f32 = 303.0;
const BODY_X1: f32 = 721.0;
const BODY_Y1: f32 = 747.0;
const BODY_R: f32 = 36.0;

/// Each slider hole: `(track_x0, track_x1, track_y, track_r, knob_x, knob_y, knob_r)`.
const SLIDERS: [(f32, f32, f32, f32, f32, f32, f32); 3] = [
    (377.4, 645.7, 503.9, 12.0, 465.2, 503.9, 31.2),
    (377.4, 645.7, 584.6, 12.0, 569.3, 585.0, 31.2),
    (377.4, 645.7, 664.7, 12.0, 485.4, 664.9, 31.3),
];

/// The logo, `size` pixels across.
pub fn logo<'a, Message: 'a>(size: f32) -> Element<'a, Message> {
    Canvas::new(Logo)
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

struct Logo;

#[derive(Clone, Copy)]
struct Placement {
    scale: f32,
    ox: f32,
    oy: f32,
}

impl Placement {
    fn for_tile(size: f32) -> Self {
        let scale = HOUSE_WIDTH_FRACTION * size / SRC_WIDTH;
        Self {
            scale,
            ox: 0.5 * size - SRC_CX * scale,
            oy: HOUSE_CENTER_Y_FRACTION * size - SRC_CY * scale,
        }
    }

    fn point(self, x: f32, y: f32) -> Point {
        Point::new(self.ox + x * self.scale, self.oy + y * self.scale)
    }

    fn radius(self, r: f32) -> f32 {
        r * self.scale
    }
}

/// Points around the outline, for a logo `size` across.
fn outline(size: f32) -> Vec<Point> {
    let radius = size / 2.0;
    (0..120)
        .map(|step| {
            let angle = step as f32 / 120.0 * TAU;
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

/// Appends a clockwise circular arc as cubic Bezier segments so the subpath stays continuous
/// (`Builder::arc` calls `move_to`, which would split the closed outline).
fn push_arc(
    b: &mut canvas::path::Builder,
    center: Point,
    radius: f32,
    start_angle: f32,
    end_angle: f32,
    move_first: bool,
) {
    let span = end_angle - start_angle;
    let segments = ((span.abs() / FRAC_PI_2).ceil() as usize).max(1);
    let step = span / segments as f32;
    let k = (4.0 / 3.0) * (step / 4.0).tan();

    let on_circle = |angle: f32| {
        Point::new(
            center.x + radius * angle.cos(),
            center.y + radius * angle.sin(),
        )
    };

    if move_first {
        b.move_to(on_circle(start_angle));
    }
    for i in 0..segments {
        let a = start_angle + step * i as f32;
        let next = a + step;
        let p0 = on_circle(a);
        let p3 = on_circle(next);
        let c1 = Point::new(p0.x - k * radius * a.sin(), p0.y + k * radius * a.cos());
        let c2 = Point::new(
            p3.x + k * radius * next.sin(),
            p3.y - k * radius * next.cos(),
        );
        b.bezier_curve_to(c1, c2, p3);
    }
}

fn house_path(p: Placement) -> Path {
    let dx = EAVE_DX;
    let dy = EAVE_Y - PEAK_BY;
    let len = dx.hypot(dy);
    let ux = dx / len;
    let uy = dy / len;
    let y_apex = PEAK_BY - R_EAVE / ux;
    let peak_cy = y_apex + R_PEAK / ux;
    let ang_l = (-ux).atan2(-uy);
    let ang_r = (-ux).atan2(uy);

    let chim_roof_l_y = y_apex + (CHIM_X0 - SRC_CX) * (dy / dx);
    let chim_roof_r_y = y_apex + (CHIM_X1 - SRC_CX) * (dy / dx);

    let re_cx = SRC_CX + EAVE_DX;
    let re_cy = EAVE_Y;
    let re_in_x = re_cx - R_EAVE * uy;
    let re_in_y = re_cy + R_EAVE * ux;
    let body_r_top_y = re_in_y - (re_in_x - BODY_X1) * (dy / dx);

    let le_cx = SRC_CX - EAVE_DX;
    let le_cy = EAVE_Y;
    let le_in_x = le_cx + R_EAVE * uy;
    let le_in_y = le_cy + R_EAVE * ux;
    let body_l_top_y = le_in_y - (BODY_X0 - le_in_x) * (dy / dx);

    Path::new(|b| {
        push_arc(
            b,
            p.point(SRC_CX, peak_cy),
            p.radius(R_PEAK),
            ang_l,
            ang_r,
            true,
        );
        b.line_to(p.point(CHIM_X0, chim_roof_l_y));
        b.line_to(p.point(CHIM_X0, CHIM_Y0 + CHIM_R));
        push_arc(
            b,
            p.point(CHIM_X0 + CHIM_R, CHIM_Y0 + CHIM_R),
            p.radius(CHIM_R),
            PI,
            1.5 * PI,
            false,
        );
        b.line_to(p.point(CHIM_X1 - CHIM_R, CHIM_Y0));
        push_arc(
            b,
            p.point(CHIM_X1 - CHIM_R, CHIM_Y0 + CHIM_R),
            p.radius(CHIM_R),
            1.5 * PI,
            2.0 * PI,
            false,
        );
        b.line_to(p.point(CHIM_X1, chim_roof_r_y));
        b.line_to(p.point(re_cx + R_EAVE * uy, re_cy - R_EAVE * ux));
        push_arc(
            b,
            p.point(re_cx, re_cy),
            p.radius(R_EAVE),
            ang_r,
            ang_r + PI,
            false,
        );
        b.line_to(p.point(BODY_X1, body_r_top_y));
        b.line_to(p.point(BODY_X1, BODY_Y1 - BODY_R));
        push_arc(
            b,
            p.point(BODY_X1 - BODY_R, BODY_Y1 - BODY_R),
            p.radius(BODY_R),
            0.0,
            FRAC_PI_2,
            false,
        );
        b.line_to(p.point(BODY_X0 + BODY_R, BODY_Y1));
        push_arc(
            b,
            p.point(BODY_X0 + BODY_R, BODY_Y1 - BODY_R),
            p.radius(BODY_R),
            FRAC_PI_2,
            PI,
            false,
        );
        b.line_to(p.point(BODY_X0, body_l_top_y));
        b.line_to(p.point(le_cx + R_EAVE * uy, le_cy + R_EAVE * ux));
        push_arc(
            b,
            p.point(le_cx, le_cy),
            p.radius(R_EAVE),
            ang_l - PI,
            ang_l,
            false,
        );
        b.close();
    })
}

fn slider_path(p: Placement, slider: (f32, f32, f32, f32, f32, f32, f32)) -> Path {
    let (sx0, sx1, sy, sr, kx, ky, kr) = slider;
    let dy_top = (sy - sr) - ky;
    let dy_bot = (sy + sr) - ky;
    let dx_top = (kr * kr - dy_top * dy_top).sqrt();
    let dx_bot = (kr * kr - dy_bot * dy_bot).sqrt();
    let a_tl = dy_top.atan2(-dx_top);
    let a_tr = dy_top.atan2(dx_top);
    let a_br = dy_bot.atan2(dx_bot);
    let a_bl = dy_bot.atan2(-dx_bot);

    Path::new(|b| {
        push_arc(
            b,
            p.point(sx0 + sr, sy),
            p.radius(sr),
            FRAC_PI_2,
            1.5 * PI,
            true,
        );
        b.line_to(p.point(kx - dx_top, sy - sr));
        push_arc(b, p.point(kx, ky), p.radius(kr), a_tl, a_tr, false);
        b.line_to(p.point(sx1 - sr, sy - sr));
        push_arc(
            b,
            p.point(sx1 - sr, sy),
            p.radius(sr),
            -FRAC_PI_2,
            FRAC_PI_2,
            false,
        );
        b.line_to(p.point(kx + dx_bot, sy + sr));
        push_arc(b, p.point(kx, ky), p.radius(kr), a_br, a_bl, false);
        b.close();
    })
}

impl<Message> canvas::Program<Message> for Logo {
    type State = crate::widgets::cached::Cached<()>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        vec![state.draw(renderer, bounds.size(), (), |frame| {
            let size = bounds.width.min(bounds.height);
            let at = |x: f32, y: f32| Point::new(x * size, y * size);
            let tile_glow = Gradient::Linear(
                gradient::Linear::new(at(0.12, 0.0), at(0.88, 1.0))
                    .add_stop(0.0, SKY)
                    .add_stop(1.0, ROSE),
            );

            // The icon shape, in the colours of the Home Screen, slightly deepened.
            let shape = closed(&outline(size));
            frame.fill(&shape, tile_glow.clone());
            frame.fill(&shape, VEIL);

            // The white house, then the three slider holes repainted with the tile's own glow and veil
            // because iced's canvas cannot erase.
            let placement = Placement::for_tile(size);
            frame.fill(&house_path(placement), Color::WHITE);
            for slider in SLIDERS {
                let hole = slider_path(placement, slider);
                frame.fill(&hole, tile_glow.clone());
                frame.fill(&hole, VEIL);
            }
        })]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outline_fills_its_box_and_the_house_with_sliders_sits_inside_it() {
        let size = 100.0;
        let points = outline(size);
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

        // Placement: 62% wide, centred horizontally, 1% above vertical centre.
        let p = Placement::for_tile(size);
        let house_left = p.point(SRC_CX - EAVE_DX - R_EAVE, EAVE_Y).x;
        let house_right = p.point(SRC_CX + EAVE_DX + R_EAVE, EAVE_Y).x;
        let dx = EAVE_DX;
        let dy = EAVE_Y - PEAK_BY;
        let ux = dx / dx.hypot(dy);
        let peak_top_y = (PEAK_BY - R_EAVE / ux) + R_PEAK / ux - R_PEAK;
        let house_top = p.point(SRC_CX, peak_top_y).y;
        let house_bottom = p.point(SRC_CX, BODY_Y1).y;

        assert!(((house_right - house_left) - 62.0).abs() < 0.05);
        assert!((((house_left + house_right) * 0.5) - 50.0).abs() < 0.05);
        assert!((((house_top + house_bottom) * 0.5) - 49.0).abs() < 0.05);

        // Extreme points of the house and chimney stay well inside the superellipse.
        for pt in [
            p.point(SRC_CX, peak_top_y),
            p.point(CHIM_X1, CHIM_Y0),
            p.point(SRC_CX + EAVE_DX + R_EAVE, EAVE_Y),
            p.point(BODY_X1, BODY_Y1),
            p.point(BODY_X0, BODY_Y1),
            p.point(SRC_CX - EAVE_DX - R_EAVE, EAVE_Y),
        ] {
            let u = (pt.x / size - 0.5) * 2.0;
            let v = (pt.y / size - 0.5) * 2.0;
            assert!(
                u.abs().powf(OUTLINE_POWER) + v.abs().powf(OUTLINE_POWER) < 0.85,
                "{pt:?} sits too close to the tile edge"
            );
        }

        // Slider holes stay inside the house body and do not overlap each other vertically.
        let mut prev_bottom = 0.0_f32;
        for &(sx0, sx1, sy, sr, kx, ky, kr) in &SLIDERS {
            assert!(sx0 > BODY_X0 && sx1 < BODY_X1);
            assert!(kx - kr > BODY_X0 && kx + kr < BODY_X1);
            let top = (sy - sr).min(ky - kr);
            let bottom = (sy + sr).max(ky + kr);
            assert!(top > prev_bottom && bottom < BODY_Y1);
            prev_bottom = bottom;
        }
    }

    #[test]
    fn the_boot_splash_house_fits_every_hdmi_screen_centred() {
        let house_height_px = (BODY_Y1 - 261.7) * (SPLASH_HOUSE_WIDTH_PX / SRC_WIDTH);
        assert!(SPLASH_HOUSE_WIDTH_PX > 0.0 && SPLASH_HOUSE_WIDTH_PX <= 1920.0);
        assert!(house_height_px > 0.0 && house_height_px <= 1080.0);
        // Fits comfortably inside the smallest supported HDMI mode (1280x720) with wide margins.
        assert!(SPLASH_HOUSE_WIDTH_PX < 1280.0 * 0.25 && house_height_px < 720.0 * 0.4);
        assert_eq!(SPLASH_CENTER_OFFSET_PX, (0.0, 0.0));
    }
}
