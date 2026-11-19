#![allow(dead_code)]

use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, LineCap, LineJoin, Path, Stroke};
use iced::{Color, Point, Rectangle, Renderer, Theme};

pub struct ClimateSparkline {
    pub samples: Vec<f32>,
    pub target_c: f32,
    pub accent: Color,
}

impl<Message> canvas::Program<Message> for ClimateSparkline {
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
        let w = bounds.width;
        let h = bounds.height;

        if self.samples.len() < 2 || w < 10.0 || h < 10.0 {
            return vec![frame.into_geometry()];
        }

        let mut min_v = self.target_c;
        let mut max_v = self.target_c;
        for &s in &self.samples {
            min_v = min_v.min(s);
            max_v = max_v.max(s);
        }
        min_v -= 0.7;
        max_v += 0.7;
        let span = (max_v - min_v).max(1.0);

        let pad_y = 8.0;
        let map_y = |v: f32| -> f32 {
            let norm = ((v - min_v) / span).clamp(0.0, 1.0);
            (h - pad_y) - norm * (h - pad_y * 2.0)
        };

        // Subtle horizontal baseline & mid-grid rules
        for frac in [0.25_f32, 0.75_f32] {
            let gy = pad_y + frac * (h - pad_y * 2.0);
            let grid = Path::line(Point::new(0.0, gy), Point::new(w, gy));
            frame.stroke(
                &grid,
                Stroke::default()
                    .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.05))
                    .with_width(1.0),
            );
        }

        // Target setpoint dashed reference line
        let target_y = map_y(self.target_c);
        let mut x_cursor = 0.0;
        while x_cursor < w {
            let seg_end = (x_cursor + 6.0).min(w);
            let dash = Path::line(
                Point::new(x_cursor, target_y),
                Point::new(seg_end, target_y),
            );
            frame.stroke(
                &dash,
                Stroke::default()
                    .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.24))
                    .with_width(1.2),
            );
            x_cursor += 11.0;
        }

        let step_x = (w - 8.0) / (self.samples.len() - 1) as f32;

        // Soft shaded area under curve
        let area = Path::new(|b| {
            b.move_to(Point::new(4.0, h - 2.0));
            for (i, &val) in self.samples.iter().enumerate() {
                b.line_to(Point::new(4.0 + i as f32 * step_x, map_y(val)));
            }
            b.line_to(Point::new(
                4.0 + (self.samples.len() - 1) as f32 * step_x,
                h - 2.0,
            ));
            b.close();
        });
        frame.fill(
            &area,
            Color {
                a: 0.14,
                ..self.accent
            },
        );

        // Smooth rounded curve
        let curve = Path::new(|b| {
            for (i, &val) in self.samples.iter().enumerate() {
                let pt = Point::new(4.0 + i as f32 * step_x, map_y(val));
                if i == 0 {
                    b.move_to(pt);
                } else {
                    b.line_to(pt);
                }
            }
        });
        frame.stroke(
            &curve,
            Stroke::default()
                .with_color(self.accent)
                .with_width(2.6)
                .with_line_cap(LineCap::Round)
                .with_line_join(LineJoin::Round),
        );

        // Glowing current endpoint dot with outer halo
        if let Some(&last) = self.samples.last() {
            let end_pt = Point::new(4.0 + (self.samples.len() - 1) as f32 * step_x, map_y(last));
            frame.fill(
                &Path::circle(end_pt, 7.0),
                Color {
                    a: 0.24,
                    ..self.accent
                },
            );
            frame.fill(&Path::circle(end_pt, 3.8), self.accent);
        }

        vec![frame.into_geometry()]
    }
}
