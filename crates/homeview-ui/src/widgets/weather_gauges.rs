//! Drawn gauges for the Weather screen and the Home Screen forecast list.
//!
//! Every gauge scales with the canvas it is given and caches its geometry, redrawing only when
//! its inputs change.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use homeview_core::weather::{range_bar_fractions, PressureTrend};
use homeview_i18n::{tr, tr_as};
use iced::alignment::{Horizontal, Vertical};
use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, LineCap, Path, Stroke, Text};
use iced::{Color, Font, Point, Rectangle, Renderer, Size, Theme};

use crate::theme;
use crate::widgets::cached::Cached;

/// Smallest label size drawn inside a gauge, before the Text Size multiplier.
const MIN_LABEL: f32 = 13.0;

/// Maps a Celsius temperature onto the cold-to-hot forecast gradient.
pub fn temp_color(celsius: f32) -> Color {
    const STOPS: [(f32, [f32; 3]); 6] = [
        (-2.0, [0.290, 0.722, 0.980]),
        (6.0, [0.353, 0.784, 0.980]),
        (13.0, [0.204, 0.780, 0.349]),
        (19.0, [1.000, 0.839, 0.039]),
        (26.0, [1.000, 0.624, 0.039]),
        (34.0, [1.000, 0.231, 0.188]),
    ];

    let rgb = |c: [f32; 3]| Color::from_rgb(c[0], c[1], c[2]);
    if celsius <= STOPS[0].0 {
        return rgb(STOPS[0].1);
    }
    for pair in STOPS.windows(2) {
        let (t0, c0) = pair[0];
        let (t1, c1) = pair[1];
        if celsius <= t1 {
            let f = ((celsius - t0) / (t1 - t0)).clamp(0.0, 1.0);
            return Color::from_rgb(
                c0[0] + (c1[0] - c0[0]) * f,
                c0[1] + (c1[1] - c0[1]) * f,
                c0[2] + (c1[2] - c0[2]) * f,
            );
        }
    }
    rgb(STOPS[STOPS.len() - 1].1)
}

fn label(content: String, position: Point, size: f32, font: Font, color: Color) -> Text {
    Text {
        content,
        position,
        color,
        size: size.into(),
        font,
        horizontal_alignment: Horizontal::Center,
        vertical_alignment: Vertical::Center,
        ..Text::default()
    }
}

fn round_stroke(color: Color, width: f32) -> Stroke<'static> {
    Stroke::default()
        .with_color(color)
        .with_width(width)
        .with_line_cap(LineCap::Round)
}

/// Draws a horizontal capsule filled with a gradient sampled from `color_at(0.0..=1.0)`.
fn gradient_capsule(
    frame: &mut Frame,
    x0: f32,
    width: f32,
    cy: f32,
    thickness: f32,
    color_at: impl Fn(f32) -> Color,
) {
    let steps = 24usize;
    let r = thickness * 0.5;
    for i in 0..steps {
        let u0 = i as f32 / steps as f32;
        let u1 = (i + 1) as f32 / steps as f32;
        let color = color_at((u0 + u1) * 0.5);
        if i == 0 || i + 1 == steps {
            // Rounded ends.
            let cx = if i == 0 { x0 + r } else { x0 + width - r };
            frame.fill(&Path::circle(Point::new(cx, cy), r), color);
        }
        let sx0 = (x0 + width * u0).max(x0 + r);
        let sx1 = (x0 + width * u1).min(x0 + width - r);
        if sx1 > sx0 {
            frame.fill_rectangle(
                Point::new(sx0 - 0.5, cy - r),
                Size::new(sx1 - sx0 + 1.0, thickness),
                color,
            );
        }
    }
}

/// A ringed white marker dot, used on every bar.
fn marker_dot(frame: &mut Frame, at: Point, radius: f32) {
    frame.fill(
        &Path::circle(at, radius * 1.55),
        Color::from_rgba(0.04, 0.10, 0.20, 0.90),
    );
    frame.fill(&Path::circle(at, radius), Color::WHITE);
}

/// One day's temperature span inside the range of the whole forecast.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TempRangeBar {
    pub day_low_c: f32,
    pub day_high_c: f32,
    pub overall_min_c: f32,
    pub overall_max_c: f32,
    pub current_c: Option<f32>,
}

impl<Message> canvas::Program<Message> for TempRangeBar {
    type State = Cached<TempRangeBar>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let bar = *self;
        vec![state.draw(renderer, bounds.size(), bar, |frame| {
            let w = bounds.width.max(12.0);
            let h = bounds.height.max(6.0);
            let thickness = 6.0_f32.min(h);
            let cy = h * 0.5;

            frame.fill(
                &Path::rounded_rectangle(
                    Point::new(0.0, cy - thickness * 0.5),
                    Size::new(w, thickness),
                    (thickness * 0.5).into(),
                ),
                Color::from_rgba(0.0, 0.0, 0.0, 0.28),
            );

            let (f0, f1) = range_bar_fractions(
                bar.day_low_c,
                bar.day_high_c,
                bar.overall_min_c,
                bar.overall_max_c,
            );
            // Keep even a one-degree day visible as a short pill, without leaving the track.
            let seg_w = ((f1 - f0) * w).max(thickness * 2.0).min(w);
            let x0 = (f0 * w).min(w - seg_w);
            gradient_capsule(frame, x0, seg_w, cy, thickness, |u| {
                temp_color(bar.day_low_c + (bar.day_high_c - bar.day_low_c) * u)
            });

            if let Some(current) = bar.current_c {
                let span = (bar.overall_max_c - bar.overall_min_c).max(1.0);
                let fc = ((current - bar.overall_min_c) / span).clamp(f0, f1);
                let cx = (fc * w).clamp(thickness, w - thickness);
                marker_dot(frame, Point::new(cx, cy), thickness * 0.6);
            }
        })]
    }
}

/// The UV scale from low (green) to extreme (violet) with a marker at the current index.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvSpectrumBar {
    pub uv_index: f32,
}

impl<Message> canvas::Program<Message> for UvSpectrumBar {
    type State = Cached<UvSpectrumBar>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let bar = *self;
        vec![state.draw(renderer, bounds.size(), bar, |frame| {
            const COLORS: [[f32; 3]; 5] = [
                [0.188, 0.820, 0.345],
                [1.000, 0.839, 0.039],
                [1.000, 0.624, 0.039],
                [1.000, 0.271, 0.227],
                [0.749, 0.353, 0.949],
            ];
            let w = bounds.width.max(20.0);
            let cy = bounds.height * 0.5;
            let thickness = 6.0;

            gradient_capsule(frame, 0.0, w, cy, thickness, |u| {
                let scaled = u.clamp(0.0, 1.0) * (COLORS.len() - 1) as f32;
                let idx = (scaled.floor() as usize).min(COLORS.len() - 2);
                let f = scaled - idx as f32;
                let (a, b) = (COLORS[idx], COLORS[idx + 1]);
                Color::from_rgb(
                    a[0] + (b[0] - a[0]) * f,
                    a[1] + (b[1] - a[1]) * f,
                    a[2] + (b[2] - a[2]) * f,
                )
            });

            let x = (bar.uv_index / 11.0).clamp(0.0, 1.0) * (w - 12.0) + 6.0;
            marker_dot(frame, Point::new(x, cy), 4.0);
        })]
    }
}

/// A plain 0..=1 level bar with a marker, used for humidity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelBar {
    pub fraction: f32,
    pub from: Color,
    pub to: Color,
}

impl<Message> canvas::Program<Message> for LevelBar {
    type State = Cached<LevelBar>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let bar = *self;
        vec![state.draw(renderer, bounds.size(), bar, |frame| {
            let w = bounds.width.max(20.0);
            let cy = bounds.height * 0.5;
            gradient_capsule(frame, 0.0, w, cy, 6.0, |u| {
                Color::from_rgb(
                    bar.from.r + (bar.to.r - bar.from.r) * u,
                    bar.from.g + (bar.to.g - bar.from.g) * u,
                    bar.from.b + (bar.to.b - bar.from.b) * u,
                )
            });
            let x = bar.fraction.clamp(0.0, 1.0) * (w - 12.0) + 6.0;
            marker_dot(frame, Point::new(x, cy), 4.0);
        })]
    }
}

/// Actual temperature (hollow marker) against what it feels like (solid marker).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FeelsLikeBar {
    pub actual_c: f32,
    pub feels_c: f32,
}

impl<Message> canvas::Program<Message> for FeelsLikeBar {
    type State = Cached<FeelsLikeBar>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let bar = *self;
        vec![state.draw(renderer, bounds.size(), bar, |frame| {
            let w = bounds.width.max(20.0);
            let cy = bounds.height * 0.5;
            // A window of at least 12 degrees centred between the two readings.
            let mid = (bar.actual_c + bar.feels_c) * 0.5;
            let half = ((bar.actual_c - bar.feels_c).abs() * 0.5 + 3.0).max(6.0);
            let (lo, hi) = (mid - half, mid + half);
            gradient_capsule(frame, 0.0, w, cy, 6.0, |u| temp_color(lo + (hi - lo) * u));

            let x_for = |t: f32| ((t - lo) / (hi - lo)).clamp(0.0, 1.0) * (w - 12.0) + 6.0;
            // Actual: a ring. Feels like: the solid marker.
            let actual = Point::new(x_for(bar.actual_c), cy);
            frame.fill(
                &Path::circle(actual, 6.2),
                Color::from_rgba(0.04, 0.10, 0.20, 0.90),
            );
            frame.stroke(
                &Path::circle(actual, 4.0),
                Stroke::default().with_color(Color::WHITE).with_width(1.6),
            );
            marker_dot(frame, Point::new(x_for(bar.feels_c), cy), 4.0);
        })]
    }
}

/// The sun's path over the day, crossing the horizon line at sunrise and sunset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolarArcGauge {
    pub solar_progress: f32,
}

impl<Message> canvas::Program<Message> for SolarArcGauge {
    type State = Cached<SolarArcGauge>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let gauge = *self;
        vec![state.draw(renderer, bounds.size(), gauge, |frame| {
            let w = bounds.width.max(40.0);
            let h = bounds.height.max(36.0);
            let pad_x = 8.0;
            let usable_w = w - pad_x * 2.0;
            let horizon_y = h * 0.62;
            let amp = (h * 0.42).min(usable_w * 0.30);

            frame.stroke(
                &Path::line(
                    Point::new(pad_x, horizon_y),
                    Point::new(w - pad_x, horizon_y),
                ),
                Stroke::default()
                    .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.30))
                    .with_width(1.2),
            );

            // Below the horizon before 0.20 and after 0.80, highest at 0.50.
            let y_at = |u: f32| horizon_y - ((u - 0.50) * (TAU / 1.20)).cos() * amp;

            let samples = 64usize;
            for i in 0..samples {
                let u0 = i as f32 / samples as f32;
                let u1 = (i + 1) as f32 / samples as f32;
                let (y0, y1) = (y_at(u0), y_at(u1));
                let above = (y0 + y1) * 0.5 <= horizon_y;
                frame.stroke(
                    &Path::line(
                        Point::new(pad_x + u0 * usable_w, y0),
                        Point::new(pad_x + u1 * usable_w, y1),
                    ),
                    round_stroke(
                        if above {
                            Color::from_rgba(1.0, 1.0, 1.0, 0.92)
                        } else {
                            Color::from_rgba(0.70, 0.80, 0.94, 0.42)
                        },
                        if above { 3.0 } else { 2.2 },
                    ),
                );
            }

            let p = gauge.solar_progress.clamp(0.03, 0.97);
            let sun = Point::new(pad_x + p * usable_w, y_at(p));
            if sun.y <= horizon_y {
                frame.fill(
                    &Path::circle(sun, 13.0),
                    Color::from_rgba(1.0, 0.86, 0.35, 0.32),
                );
                frame.fill(&Path::circle(sun, 6.0), Color::WHITE);
            } else {
                frame.fill(&Path::circle(sun, 5.5), Color::from_rgb8(160, 188, 226));
            }
        })]
    }
}

/// A compass showing where the wind is blowing to, with the speed in the centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindCompassGauge {
    pub wind_kph: f32,
    /// Meteorological direction: where the wind comes **from**, in degrees.
    pub direction_deg: u16,
    /// The Text Size multiplier.
    pub text_scale: f32,
}

impl<Message> canvas::Program<Message> for WindCompassGauge {
    type State = Cached<(u16, f32)>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let gauge = *self;
        let side = bounds.width.min(bounds.height).max(80.0);
        let center = Point::new(bounds.width * 0.5, bounds.height * 0.5);
        let outer = side * 0.47;
        let hub = side * 0.21;
        let cardinal_size = (side * 0.085).max(MIN_LABEL) * gauge.text_scale;
        let on = |angle: f32, radius: f32| {
            Point::new(
                center.x + angle.cos() * radius,
                center.y + angle.sin() * radius,
            )
        };

        // Keep vector paths cached while drawing the 6 short labels in a live Frame so they
        // share the main retained glyph atlas instead of allocating and dropping a private
        // singleton `TextAtlas` on every Weather open/close.
        let paths = state.draw(
            renderer,
            bounds.size(),
            (gauge.direction_deg, gauge.text_scale),
            |frame| {
                // A tick every 5 degrees, longer every 30, leaving room for the cardinal letters.
                for i in 0..72 {
                    let deg = i * 5;
                    if deg % 90 == 0 {
                        continue;
                    }
                    let angle = (deg as f32).to_radians() - FRAC_PI_2;
                    let major = deg % 30 == 0;
                    let len = side * if major { 0.050 } else { 0.030 };
                    frame.stroke(
                        &Path::line(on(angle, outer - len), on(angle, outer)),
                        Stroke::default()
                            .with_color(Color::from_rgba(
                                1.0,
                                1.0,
                                1.0,
                                if major { 0.60 } else { 0.30 },
                            ))
                            .with_width(if major { 1.6 } else { 1.1 }),
                    );
                }

                // The arrow runs from the upwind side, through the hub, to the downwind side.
                let from = (gauge.direction_deg as f32).to_radians() - FRAC_PI_2;
                let to = from + PI;
                let reach = outer - cardinal_size * 1.25;
                let shaft = (side * 0.018).max(2.2);
                let white = Color::WHITE;

                frame.stroke(
                    &Path::line(on(from, hub + 3.0), on(from, reach)),
                    round_stroke(white, shaft),
                );
                frame.fill(&Path::circle(on(from, reach), shaft * 1.6), white);

                let tip = on(to, reach + shaft * 2.0);
                frame.stroke(
                    &Path::line(on(to, hub + 3.0), on(to, reach - shaft * 2.0)),
                    round_stroke(white, shaft),
                );
                let head = shaft * 4.2;
                let normal = to + FRAC_PI_2;
                let base = on(to, reach + shaft * 2.0 - head);
                frame.fill(
                    &Path::new(|b| {
                        b.move_to(tip);
                        b.line_to(Point::new(
                            base.x + normal.cos() * head * 0.55,
                            base.y + normal.sin() * head * 0.55,
                        ));
                        b.line_to(Point::new(
                            base.x - normal.cos() * head * 0.55,
                            base.y - normal.sin() * head * 0.55,
                        ));
                        b.close();
                    }),
                    white,
                );

                frame.fill(
                    &Path::circle(center, hub),
                    Color::from_rgba(0.03, 0.10, 0.22, 0.70),
                );
                frame.stroke(
                    &Path::circle(center, hub),
                    Stroke::default()
                        .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.20))
                        .with_width(1.0),
                );
            },
        );

        let mut labels = Frame::new(renderer, bounds.size());
        for (letter, deg, is_north) in [
            (tr_as("compass", "N"), 0.0_f32, true),
            (tr_as("compass", "E"), 90.0, false),
            (tr_as("compass", "S"), 180.0, false),
            (tr_as("compass", "W"), 270.0, false),
        ] {
            let at = on(deg.to_radians() - FRAC_PI_2, outer - cardinal_size * 0.55);
            labels.fill_text(label(
                letter.to_string(),
                at,
                cardinal_size,
                theme::FONT_BOLD,
                if is_north {
                    Color::from_rgb8(255, 105, 97)
                } else {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.90)
                },
            ));
        }

        let unit_size = MIN_LABEL * gauge.text_scale;
        let speed_size = (hub * 0.80).max(18.0) * gauge.text_scale.min(1.08);
        labels.fill_text(label(
            format!("{:.0}", gauge.wind_kph),
            Point::new(center.x, center.y - unit_size * 0.45),
            speed_size,
            theme::FONT_SEMIBOLD,
            Color::WHITE,
        ));
        labels.fill_text(label(
            tr("km/h").to_string(),
            Point::new(center.x, center.y + speed_size * 0.50),
            unit_size,
            theme::FONT_REGULAR,
            Color::from_rgba(1.0, 1.0, 1.0, 0.82),
        ));

        vec![paths, labels.into_geometry()]
    }
}

/// A 240-degree barometer dial with the reading and its trend in the centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PressureDialGauge {
    pub pressure_hpa: f32,
    pub trend: PressureTrend,
    /// The Text Size multiplier.
    pub text_scale: f32,
}

impl PressureDialGauge {
    /// Sea-level pressure range covered by the dial.
    const RANGE: (f32, f32) = (970.0, 1050.0);
}

impl<Message> canvas::Program<Message> for PressureDialGauge {
    type State = Cached<f32>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let gauge = *self;
        let side = bounds.width.min(bounds.height).max(80.0);
        let center = Point::new(bounds.width * 0.5, bounds.height * 0.5 + side * 0.06);
        let r = side * 0.45;
        let start = 150.0_f32.to_radians();

        // Keep ticks and needle cached while drawing the 5 short labels in a live Frame so
        // they share the main retained glyph atlas instead of a private singleton `TextAtlas`.
        let paths = state.draw(renderer, bounds.size(), gauge.pressure_hpa, |frame| {
            let sweep = 240.0_f32.to_radians();
            let (lo, hi) = Self::RANGE;
            let norm = ((gauge.pressure_hpa - lo) / (hi - lo)).clamp(0.0, 1.0);
            let on = |angle: f32, radius: f32| {
                Point::new(
                    center.x + angle.cos() * radius,
                    center.y + angle.sin() * radius,
                )
            };

            let ticks = 48usize;
            let tick_len = side * 0.060;
            for i in 0..=ticks {
                let u = i as f32 / ticks as f32;
                let angle = start + u * sweep;
                let near = (u - norm).abs() < 0.06;
                frame.stroke(
                    &Path::line(on(angle, r - tick_len), on(angle, r)),
                    round_stroke(
                        Color::from_rgba(1.0, 1.0, 1.0, if near { 0.90 } else { 0.32 }),
                        (side * 0.012).max(1.6),
                    ),
                );
            }

            let needle = start + norm * sweep;
            frame.stroke(
                &Path::line(
                    on(needle, r - tick_len * 1.7),
                    on(needle, r + tick_len * 0.35),
                ),
                round_stroke(Color::WHITE, (side * 0.026).max(3.4)),
            );
        });

        let mut labels = Frame::new(renderer, bounds.size());
        let value_size = (side * 0.17).max(18.0) * gauge.text_scale.min(1.08);
        let small = MIN_LABEL * gauge.text_scale;
        let trend = match gauge.trend {
            PressureTrend::Rising => tr("Rising"),
            PressureTrend::Falling => tr("Falling"),
            PressureTrend::Steady => tr("Steady"),
        };
        labels.fill_text(label(
            trend.to_string(),
            Point::new(center.x, center.y - value_size * 0.80),
            small,
            theme::FONT_SEMIBOLD,
            Color::from_rgba(1.0, 1.0, 1.0, 0.86),
        ));
        labels.fill_text(label(
            format!("{:.0}", gauge.pressure_hpa),
            center,
            value_size,
            theme::FONT_SEMIBOLD,
            Color::WHITE,
        ));
        labels.fill_text(label(
            "hPa".to_string(),
            Point::new(center.x, center.y + value_size * 0.78),
            small,
            theme::FONT_REGULAR,
            Color::from_rgba(1.0, 1.0, 1.0, 0.82),
        ));

        // "Low" and "High" at the two ends of the dial.
        let end_y = center.y + (start.sin() * r) + small * 1.2;
        labels.fill_text(label(
            tr_as("pressure", "Low").to_string(),
            Point::new(center.x - r * 0.72, end_y),
            small,
            theme::FONT_REGULAR,
            Color::from_rgba(1.0, 1.0, 1.0, 0.78),
        ));
        labels.fill_text(label(
            tr_as("pressure", "High").to_string(),
            Point::new(center.x + r * 0.72, end_y),
            small,
            theme::FONT_REGULAR,
            Color::from_rgba(1.0, 1.0, 1.0, 0.78),
        ));

        vec![paths, labels.into_geometry()]
    }
}
