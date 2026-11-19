use std::f32::consts::{FRAC_PI_2, PI, TAU};

use homeview_core::weather::{range_bar_fractions, PressureTrend};

use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, LineCap, LineJoin, Path, Stroke, Text};
use iced::{Color, Font, Point, Rectangle, Renderer, Size, Theme};

/// Maps Celsius temperatures to Apple Weather's signature forecast gradient palette.
pub fn apple_temp_color(celsius: f32) -> Color {
    let stops: [(f32, [f32; 3]); 6] = [
        (-2.0, [0.290, 0.722, 0.980]), // #4AB8FA Icy Cyan
        (6.0, [0.353, 0.784, 0.980]),  // #5AC8FA Cool Sky Cyan
        (13.0, [0.204, 0.780, 0.349]), // #34C759 Mild Spring Green
        (19.0, [1.000, 0.839, 0.039]), // #FFD60A Warm Sun Yellow
        (26.0, [1.000, 0.624, 0.039]), // #FF9F0A Hot Amber Orange
        (34.0, [1.000, 0.231, 0.188]), // #FF3B30 Extreme Red
    ];

    if celsius <= stops[0].0 {
        let c = stops[0].1;
        return Color::from_rgb(c[0], c[1], c[2]);
    }
    for win in stops.windows(2) {
        let (t0, c0) = win[0];
        let (t1, c1) = win[1];
        if celsius <= t1 {
            let f = ((celsius - t0) / (t1 - t0)).clamp(0.0, 1.0);
            return Color::from_rgb(
                c0[0] + (c1[0] - c0[0]) * f,
                c0[1] + (c1[1] - c0[1]) * f,
                c0[2] + (c1[2] - c0[2]) * f,
            );
        }
    }
    let last = stops[stops.len() - 1].1;
    Color::from_rgb(last[0], last[1], last[2])
}

/// 1:1 Apple Weather 10-Day Forecast Proportional Temperature Range Bar.
#[derive(Debug, Clone, Copy)]
pub struct TempRangeBar {
    pub day_low_c: f32,
    pub day_high_c: f32,
    pub overall_min_c: f32,
    pub overall_max_c: f32,
    pub current_c: Option<f32>,
}

impl<Message> canvas::Program<Message> for TempRangeBar {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width.max(12.0);
        let h = bounds.height.max(6.0);
        let bar_h = 6.0_f32.min(h);
        let y0 = (h - bar_h) * 0.5;
        let cy = h * 0.5;

        // Recessed dark capsule track
        let track = Path::rounded_rectangle(
            Point::new(0.0, y0),
            Size::new(w, bar_h),
            (bar_h * 0.5).into(),
        );
        frame.fill(&track, Color::from_rgba(0.0, 0.0, 0.0, 0.28));

        let span = (self.overall_max_c - self.overall_min_c).max(1.0);
        let (f0, f1) = range_bar_fractions(
            self.day_low_c,
            self.day_high_c,
            self.overall_min_c,
            self.overall_max_c,
        );

        // Keep even a one-degree day visible as a short pill, without leaving the track.
        let seg_w = ((f1 - f0) * w).max(bar_h * 2.0).min(w);
        let x0 = (f0 * w).min(w - seg_w);

        // Smooth multi-step color interpolation along the active temperature bar
        let steps = 14usize;
        for i in 0..steps {
            let u0 = i as f32 / steps as f32;
            let u1 = (i + 1) as f32 / steps as f32;
            let u_mid = (u0 + u1) * 0.5;
            let temp_here = self.day_low_c + (self.day_high_c - self.day_low_c) * u_mid;
            let col = apple_temp_color(temp_here);

            let sx0 = x0 + seg_w * u0;
            let sx1 = x0 + seg_w * u1;
            if i == 0 || i + 1 == steps {
                frame.stroke(
                    &Path::line(
                        Point::new(sx0 + bar_h * 0.35, cy),
                        Point::new(sx1 - bar_h * 0.35, cy),
                    ),
                    Stroke::default()
                        .with_color(col)
                        .with_width(bar_h)
                        .with_line_cap(LineCap::Round),
                );
            } else {
                frame.fill_rectangle(
                    Point::new(sx0 - 0.5, y0),
                    Size::new((sx1 - sx0) + 1.0, bar_h),
                    col,
                );
            }
        }

        // Current temperature ringed dot on "Today"
        if let Some(cur) = self.current_c {
            let fc = ((cur - self.overall_min_c) / span).clamp(f0, f1);
            let cx = (fc * w).clamp(bar_h * 0.5, w - bar_h * 0.5);
            frame.fill(
                &Path::circle(Point::new(cx, cy), bar_h * 0.90),
                Color::from_rgba(0.06, 0.14, 0.26, 0.85),
            );
            frame.fill(
                &Path::circle(Point::new(cx, cy), bar_h * 0.58),
                Color::WHITE,
            );
        }

        vec![frame.into_geometry()]
    }
}

/// 1:1 Apple Weather Rainbow UV Index Bar with Ringed White Indicator Dot.
#[derive(Debug, Clone, Copy)]
pub struct UvSpectrumBar {
    pub uv_index: f32,
}

impl<Message> canvas::Program<Message> for UvSpectrumBar {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width.max(20.0);
        let cy = bounds.height * 0.5;
        let bar_h = 6.0_f32;

        let uv_colors: [Color; 5] = [
            Color::from_rgb8(48, 209, 88),  // Low Green
            Color::from_rgb8(255, 214, 10), // Moderate Yellow
            Color::from_rgb8(255, 159, 10), // High Orange
            Color::from_rgb8(255, 69, 58),  // Very High Red
            Color::from_rgb8(191, 90, 242), // Extreme Violet
        ];

        let steps = 28usize;
        for i in 0..steps {
            let u = i as f32 / (steps - 1) as f32;
            let scaled = u * (uv_colors.len() - 1) as f32;
            let idx = (scaled.floor() as usize).min(uv_colors.len() - 2);
            let frac = scaled - idx as f32;
            let c0 = uv_colors[idx];
            let c1 = uv_colors[idx + 1];
            let col = Color::from_rgb(
                c0.r + (c1.r - c0.r) * frac,
                c0.g + (c1.g - c0.g) * frac,
                c0.b + (c1.b - c0.b) * frac,
            );

            let x0 = (i as f32 / steps as f32) * w;
            let x1 = ((i + 1) as f32 / steps as f32) * w;
            frame.stroke(
                &Path::line(Point::new(x0.max(3.0), cy), Point::new(x1.min(w - 3.0), cy)),
                Stroke::default()
                    .with_color(col)
                    .with_width(bar_h)
                    .with_line_cap(LineCap::Round),
            );
        }

        let norm = (self.uv_index / 11.0).clamp(0.02, 0.98);
        let dot_x = norm * w;
        frame.fill(
            &Path::circle(Point::new(dot_x, cy), 6.2),
            Color::from_rgba(0.06, 0.14, 0.26, 0.90),
        );
        frame.fill(&Path::circle(Point::new(dot_x, cy), 4.0), Color::WHITE);

        vec![frame.into_geometry()]
    }
}

/// 1:1 Apple Weather Sunrise / Sunset Horizon Cosine Curve.
#[derive(Debug, Clone, Copy)]
pub struct SolarArcGauge {
    pub solar_progress: f32,
}

impl<Message> canvas::Program<Message> for SolarArcGauge {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width.max(40.0);
        let h = bounds.height.max(36.0);
        let pad_x = 8.0;
        let usable_w = w - pad_x * 2.0;
        let horizon_y = h * 0.60;
        let amp = h * 0.36;

        // Horizon line
        frame.stroke(
            &Path::line(
                Point::new(pad_x, horizon_y),
                Point::new(w - pad_x, horizon_y),
            ),
            Stroke::default()
                .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.26))
                .with_width(1.2),
        );

        let eval_y = |u: f32| -> f32 {
            // u in 0..=1: below horizon for u < 0.20 or u > 0.80, peaks at u = 0.50
            let phase = (u - 0.50) * (TAU / 1.20);
            horizon_y - phase.cos() * amp
        };

        let samples = 48usize;
        for i in 0..samples {
            let u0 = i as f32 / samples as f32;
            let u1 = (i + 1) as f32 / samples as f32;
            let y0 = eval_y(u0);
            let y1 = eval_y(u1);
            let above = ((y0 + y1) * 0.5) <= horizon_y;

            let col = if above {
                Color::from_rgba(0.95, 0.97, 1.0, 0.90)
            } else {
                Color::from_rgba(0.62, 0.75, 0.92, 0.34)
            };

            frame.stroke(
                &Path::line(
                    Point::new(pad_x + u0 * usable_w, y0),
                    Point::new(pad_x + u1 * usable_w, y1),
                ),
                Stroke::default()
                    .with_color(col)
                    .with_width(if above { 2.8 } else { 2.0 })
                    .with_line_cap(LineCap::Round),
            );
        }

        let p = self.solar_progress.clamp(0.04, 0.96);
        let sx = pad_x + p * usable_w;
        let sy = eval_y(p);
        let sun_above = sy <= horizon_y;

        if sun_above {
            frame.fill(
                &Path::circle(Point::new(sx, sy), 11.0),
                Color::from_rgba(1.0, 0.86, 0.35, 0.30),
            );
            frame.fill(&Path::circle(Point::new(sx, sy), 5.4), Color::WHITE);
        } else {
            frame.fill(
                &Path::circle(Point::new(sx, sy), 5.0),
                Color::from_rgb8(152, 182, 224),
            );
        }

        vec![frame.into_geometry()]
    }
}

/// 1:1 Apple Weather 360° Wind Compass with Degree Ticks, Red North Marker, & Vector Arrow.
#[derive(Debug, Clone, Copy)]
pub struct WindCompassGauge {
    pub wind_kph: f32,
    pub direction_deg: u16,
}

impl<Message> canvas::Program<Message> for WindCompassGauge {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let side = bounds.width.min(bounds.height).max(60.0);
        let center = Point::new(bounds.width * 0.5, bounds.height * 0.5);
        let outer_r = side * 0.46;
        let inner_hub_r = side * 0.24;

        // 72 degree ticks around the 360° dial
        for i in 0..72 {
            let deg = i * 5;
            if deg % 90 == 0 {
                continue;
            }
            let ang = (deg as f32).to_radians() - FRAC_PI_2;
            let is_major = deg % 30 == 0;
            let len = if is_major { 6.5 } else { 4.0 };
            let p1 = Point::new(
                center.x + ang.cos() * (outer_r - len),
                center.y + ang.sin() * (outer_r - len),
            );
            let p2 = Point::new(
                center.x + ang.cos() * outer_r,
                center.y + ang.sin() * outer_r,
            );
            frame.stroke(
                &Path::line(p1, p2),
                Stroke::default()
                    .with_color(Color::from_rgba(
                        1.0,
                        1.0,
                        1.0,
                        if is_major { 0.55 } else { 0.25 },
                    ))
                    .with_width(if is_major { 1.4 } else { 1.0 }),
            );
        }

        // Apple red tiny North triangle above 'N'
        let tri_n = Path::new(|b| {
            b.move_to(Point::new(center.x, center.y - outer_r - 2.0));
            b.line_to(Point::new(center.x - 3.2, center.y - outer_r + 3.5));
            b.line_to(Point::new(center.x + 3.2, center.y - outer_r + 3.5));
            b.close();
        });
        frame.fill(&tri_n, Color::from_rgb8(255, 69, 58));

        // Cardinal labels N, E, S, W
        let cardinals = [
            ("N", Point::new(center.x, center.y - outer_r + 10.5)),
            ("E", Point::new(center.x + outer_r - 8.5, center.y)),
            ("S", Point::new(center.x, center.y + outer_r - 9.5)),
            ("W", Point::new(center.x - outer_r + 8.5, center.y)),
        ];
        for (lbl, pos) in cardinals {
            frame.fill_text(Text {
                content: lbl.to_string(),
                position: pos,
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.88),
                size: 11.0.into(),
                font: Font {
                    weight: iced::font::Weight::Bold,
                    ..Font::DEFAULT
                },
                horizontal_alignment: iced::alignment::Horizontal::Center,
                vertical_alignment: iced::alignment::Vertical::Center,
                ..Text::default()
            });
        }

        // Meteorological wind_direction_deg is where wind blows FROM; arrow points downwind (+180°)
        let from_rad = (self.direction_deg as f32).to_radians() - FRAC_PI_2;
        let to_rad = from_rad + PI;

        // Upwind tail circle + shaft outside center hub
        let tail_center = Point::new(
            center.x + from_rad.cos() * (outer_r - 4.0),
            center.y + from_rad.sin() * (outer_r - 4.0),
        );
        let tail_inner = Point::new(
            center.x + from_rad.cos() * (inner_hub_r + 2.0),
            center.y + from_rad.sin() * (inner_hub_r + 2.0),
        );
        frame.stroke(
            &Path::line(tail_inner, tail_center),
            Stroke::default().with_color(Color::WHITE).with_width(2.2),
        );
        frame.fill(&Path::circle(tail_center, 3.2), Color::WHITE);

        // Downwind shaft + crisp arrowhead
        let tip = Point::new(
            center.x + to_rad.cos() * (outer_r - 1.5),
            center.y + to_rad.sin() * (outer_r - 1.5),
        );
        let head_start = Point::new(
            center.x + to_rad.cos() * (inner_hub_r + 2.0),
            center.y + to_rad.sin() * (inner_hub_r + 2.0),
        );
        frame.stroke(
            &Path::line(head_start, tip),
            Stroke::default().with_color(Color::WHITE).with_width(2.2),
        );
        let wing_l = Point::new(
            tip.x - to_rad.cos() * 7.5 + (-to_rad.sin()) * 4.2,
            tip.y - to_rad.sin() * 7.5 + (to_rad.cos()) * 4.2,
        );
        let wing_r = Point::new(
            tip.x - to_rad.cos() * 7.5 - (-to_rad.sin()) * 4.2,
            tip.y - to_rad.sin() * 7.5 - (to_rad.cos()) * 4.2,
        );
        let arrow = Path::new(|b| {
            b.move_to(tip);
            b.line_to(wing_l);
            b.line_to(wing_r);
            b.close();
        });
        frame.fill(&arrow, Color::WHITE);

        // Center wind speed hub
        frame.fill(
            &Path::circle(center, inner_hub_r),
            Color::from_rgba(0.08, 0.20, 0.38, 0.55),
        );
        frame.stroke(
            &Path::circle(center, inner_hub_r),
            Stroke::default()
                .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.18))
                .with_width(1.0),
        );

        frame.fill_text(Text {
            content: format!("{:.0}", self.wind_kph),
            position: Point::new(center.x, center.y - 5.0),
            color: Color::WHITE,
            size: 16.0.into(),
            font: Font {
                weight: iced::font::Weight::Bold,
                ..Font::DEFAULT
            },
            horizontal_alignment: iced::alignment::Horizontal::Center,
            vertical_alignment: iced::alignment::Vertical::Center,
            ..Text::default()
        });
        frame.fill_text(Text {
            content: "km/h".to_string(),
            position: Point::new(center.x, center.y + 9.0),
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.78),
            size: 10.0.into(),
            horizontal_alignment: iced::alignment::Horizontal::Center,
            vertical_alignment: iced::alignment::Vertical::Center,
            ..Text::default()
        });

        vec![frame.into_geometry()]
    }
}

/// 1:1 Apple Weather 240° Radial Barometer Pressure Dial.
#[derive(Debug, Clone, Copy)]
pub struct PressureDialGauge {
    pub pressure_hpa: f32,
    pub trend: PressureTrend,
}

impl<Message> canvas::Program<Message> for PressureDialGauge {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let side = bounds.width.min(bounds.height).max(60.0);
        let center = Point::new(bounds.width * 0.5, bounds.height * 0.54);
        let r = side * 0.43;

        let start_ang = (150.0_f32).to_radians();
        let sweep = (240.0_f32).to_radians();
        let norm = ((self.pressure_hpa - 980.0) / (1045.0 - 980.0)).clamp(0.02, 0.98);

        let ticks = 36usize;
        for i in 0..=ticks {
            let u = i as f32 / ticks as f32;
            let ang = start_ang + u * sweep;
            let dist_to_cur = (u - norm).abs();
            let alpha = if dist_to_cur < 0.08 { 0.85 } else { 0.28 };
            let p1 = Point::new(
                center.x + ang.cos() * (r - 6.5),
                center.y + ang.sin() * (r - 6.5),
            );
            let p2 = Point::new(center.x + ang.cos() * r, center.y + ang.sin() * r);
            frame.stroke(
                &Path::line(p1, p2),
                Stroke::default()
                    .with_color(Color::from_rgba(1.0, 1.0, 1.0, alpha))
                    .with_width(1.6)
                    .with_line_cap(LineCap::Round),
            );
        }

        // Bold white active pressure needle tick
        let cur_ang = start_ang + norm * sweep;
        let np1 = Point::new(
            center.x + cur_ang.cos() * (r - 10.5),
            center.y + cur_ang.sin() * (r - 10.5),
        );
        let np2 = Point::new(
            center.x + cur_ang.cos() * (r + 2.0),
            center.y + cur_ang.sin() * (r + 2.0),
        );
        frame.stroke(
            &Path::line(np1, np2),
            Stroke::default()
                .with_color(Color::WHITE)
                .with_width(3.4)
                .with_line_cap(LineCap::Round)
                .with_line_join(LineJoin::Round),
        );

        let trend = match self.trend {
            PressureTrend::Rising => "↑",
            PressureTrend::Falling => "↓",
            PressureTrend::Steady => "=",
        };
        frame.fill_text(Text {
            content: trend.to_string(),
            position: Point::new(center.x, center.y - 16.0),
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.85),
            size: 13.0.into(),
            font: Font {
                weight: iced::font::Weight::Bold,
                ..Font::DEFAULT
            },
            horizontal_alignment: iced::alignment::Horizontal::Center,
            vertical_alignment: iced::alignment::Vertical::Center,
            ..Text::default()
        });
        frame.fill_text(Text {
            content: format!("{:.0}", self.pressure_hpa),
            position: Point::new(center.x, center.y + 1.0),
            color: Color::WHITE,
            size: 17.0.into(),
            font: Font {
                weight: iced::font::Weight::Bold,
                ..Font::DEFAULT
            },
            horizontal_alignment: iced::alignment::Horizontal::Center,
            vertical_alignment: iced::alignment::Vertical::Center,
            ..Text::default()
        });
        frame.fill_text(Text {
            content: "hPa".to_string(),
            position: Point::new(center.x, center.y + 16.0),
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.72),
            size: 11.0.into(),
            horizontal_alignment: iced::alignment::Horizontal::Center,
            vertical_alignment: iced::alignment::Vertical::Center,
            ..Text::default()
        });

        vec![frame.into_geometry()]
    }
}
