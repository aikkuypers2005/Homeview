use std::f32::consts::{PI, TAU};

use iced::mouse;
use iced::touch;
use iced::widget::canvas::{self, Event, Geometry, LineCap, Path, Stroke};
use iced::{Color, Point, Rectangle, Renderer, Theme};

use crate::widgets::cached::Cached;

/// Apple Home-inspired interactive 270-degree circular Thermostat Arc Dial.
pub struct ThermostatDial<'a, Message> {
    pub target_c: f32,
    pub current_c: f32,
    pub min_c: f32,
    pub max_c: f32,
    pub active_color: Color,
    pub is_off: bool,
    pub on_change: Box<dyn Fn(f32) -> Message + 'a>,
}

#[derive(Default)]
pub struct ThermostatDialState {
    dragging: bool,
    cache: Cached<DialKey>,
}

/// Everything the dial's drawing depends on.
type DialKey = (f32, f32, f32, f32, Color, bool);

impl<'a, Message> ThermostatDial<'a, Message> {
    // 270° horseshoe starting at bottom-left (135° = 0.75 * PI) sweeping clockwise 270° (1.5 * PI)
    const START_ANGLE: f32 = 0.75 * PI;
    const SWEEP_ANGLE: f32 = 1.50 * PI;

    pub fn new(
        target_c: f32,
        current_c: f32,
        min_c: f32,
        max_c: f32,
        active_color: Color,
        is_off: bool,
        on_change: impl Fn(f32) -> Message + 'a,
    ) -> Self {
        Self {
            target_c,
            current_c,
            min_c,
            max_c,
            active_color,
            is_off,
            on_change: Box::new(on_change),
        }
    }

    fn ratio_for(&self, temp: f32) -> f32 {
        let span = (self.max_c - self.min_c).max(f32::EPSILON);
        ((temp - self.min_c) / span).clamp(0.0, 1.0)
    }

    fn angle_for_ratio(ratio: f32) -> f32 {
        Self::START_ANGLE + ratio.clamp(0.0, 1.0) * Self::SWEEP_ANGLE
    }

    fn temp_from_point(&self, bounds: Rectangle, pt: Point) -> Option<f32> {
        let center = Point::new(
            bounds.x + bounds.width * 0.5,
            bounds.y + bounds.height * 0.5,
        );
        let dx = pt.x - center.x;
        let dy = pt.y - center.y;
        let dist = (dx * dx + dy * dy).sqrt();
        let radius = bounds.width.min(bounds.height) * 0.42;

        // Ignore taps right in the dead-center text readout or far outside the ring
        if dist < radius * 0.45 || dist > radius * 1.30 {
            return None;
        }

        let mut ang = dy.atan2(dx);
        if ang < 0.0 {
            ang += TAU;
        }
        let mut rel = ang - Self::START_ANGLE;
        if rel < 0.0 {
            rel += TAU;
        }

        // Clamp inside the 90° bottom gap to whichever endpoint is closer
        let ratio = if rel > Self::SWEEP_ANGLE {
            let dead_mid = Self::SWEEP_ANGLE + (TAU - Self::SWEEP_ANGLE) * 0.5;
            if rel < dead_mid {
                1.0
            } else {
                0.0
            }
        } else {
            (rel / Self::SWEEP_ANGLE).clamp(0.0, 1.0)
        };

        let raw = self.min_c + ratio * (self.max_c - self.min_c);
        Some((raw * 2.0).round() / 2.0)
    }
}

impl<'a, Message> canvas::Program<Message> for ThermostatDial<'a, Message> {
    type State = ThermostatDialState;

    fn update(
        &self,
        state: &mut Self::State,
        event: Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> (canvas::event::Status, Option<Message>) {
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(pos) = cursor.position() {
                    if let Some(next) = self.temp_from_point(bounds, pos) {
                        state.dragging = true;
                        return (
                            canvas::event::Status::Captured,
                            Some((self.on_change)(next)),
                        );
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.dragging => {
                if let Some(next) = self.temp_from_point(bounds, position) {
                    return (
                        canvas::event::Status::Captured,
                        Some((self.on_change)(next)),
                    );
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.dragging => {
                state.dragging = false;
                return (canvas::event::Status::Captured, None);
            }
            Event::Touch(touch::Event::FingerPressed { position, .. }) => {
                if let Some(next) = self.temp_from_point(bounds, position) {
                    state.dragging = true;
                    return (
                        canvas::event::Status::Captured,
                        Some((self.on_change)(next)),
                    );
                }
            }
            Event::Touch(touch::Event::FingerMoved { position, .. }) if state.dragging => {
                if let Some(next) = self.temp_from_point(bounds, position) {
                    return (
                        canvas::event::Status::Captured,
                        Some((self.on_change)(next)),
                    );
                }
            }
            Event::Touch(touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. })
                if state.dragging =>
            {
                state.dragging = false;
                return (canvas::event::Status::Captured, None);
            }
            _ => {}
        }
        (canvas::event::Status::Ignored, None)
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let key: DialKey = (
            self.target_c,
            self.current_c,
            self.min_c,
            self.max_c,
            self.active_color,
            self.is_off,
        );
        vec![state.cache.draw(renderer, bounds.size(), key, |frame| {
            let cx = bounds.width * 0.5;
            let cy = bounds.height * 0.5;
            let center = Point::new(cx, cy);
            let radius = bounds.width.min(bounds.height) * 0.41;
            let track_w = (radius * 0.15).clamp(14.0, 30.0);

            // Subtle inner dial face disc
            frame.fill(
                &Path::circle(center, radius - track_w * 0.85),
                Color::from_rgba(1.0, 1.0, 1.0, 0.035),
            );

            // Subtle outer calibration ticks around the 270° arc
            let ticks = 26;
            for i in 0..=ticks {
                let r_frac = i as f32 / ticks as f32;
                let ang = Self::angle_for_ratio(r_frac);
                let inner_r = radius + track_w * 0.72;
                let outer_r = radius + track_w * (if i % 2 == 0 { 1.08 } else { 0.92 });
                let p1 = Point::new(cx + ang.cos() * inner_r, cy + ang.sin() * inner_r);
                let p2 = Point::new(cx + ang.cos() * outer_r, cy + ang.sin() * outer_r);
                frame.stroke(
                    &Path::line(p1, p2),
                    Stroke::default()
                        .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.18))
                        .with_width(1.4)
                        .with_line_cap(LineCap::Round),
                );
            }

            // Background 270° recessed horseshoe track
            let bg_arc = Path::new(|b| {
                b.arc(canvas::path::Arc {
                    center,
                    radius,
                    start_angle: iced::Radians(Self::START_ANGLE),
                    end_angle: iced::Radians(Self::START_ANGLE + Self::SWEEP_ANGLE),
                });
            });
            frame.stroke(
                &bg_arc,
                Stroke::default()
                    .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.10))
                    .with_width(track_w)
                    .with_line_cap(LineCap::Round),
            );

            let target_ratio = self.ratio_for(self.target_c);
            let target_ang = Self::angle_for_ratio(target_ratio);

            // Active filled arc from min_c up to target_c
            if !self.is_off && target_ratio > 0.01 {
                let active_arc = Path::new(|b| {
                    b.arc(canvas::path::Arc {
                        center,
                        radius,
                        start_angle: iced::Radians(Self::START_ANGLE),
                        end_angle: iced::Radians(target_ang),
                    });
                });
                frame.stroke(
                    &active_arc,
                    Stroke::default()
                        .with_color(self.active_color)
                        .with_width(track_w)
                        .with_line_cap(LineCap::Round),
                );
            }

            // Current room temperature indicator dot on the track
            let curr_ratio = self.ratio_for(self.current_c);
            let curr_ang = Self::angle_for_ratio(curr_ratio);
            let curr_pt = Point::new(cx + curr_ang.cos() * radius, cy + curr_ang.sin() * radius);
            frame.fill(
                &Path::circle(curr_pt, track_w * 0.24),
                Color::from_rgba(1.0, 1.0, 1.0, 0.78),
            );

            // Tactile Apple Home white circular thumb knob at target angle
            if !self.is_off {
                let thumb_pt = Point::new(
                    cx + target_ang.cos() * radius,
                    cy + target_ang.sin() * radius,
                );
                let knob_r = track_w * 0.68;
                frame.fill(
                    &Path::circle(thumb_pt, knob_r + 2.5),
                    Color::from_rgba(0.0, 0.0, 0.0, 0.35),
                );
                frame.fill(&Path::circle(thumb_pt, knob_r), Color::WHITE);
                frame.fill(&Path::circle(thumb_pt, knob_r * 0.38), self.active_color);
            }
        })]
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.dragging {
            return mouse::Interaction::Grabbing;
        }
        if let Some(pos) = cursor.position() {
            if self.temp_from_point(bounds, pos).is_some() {
                return mouse::Interaction::Pointer;
            }
        }
        mouse::Interaction::default()
    }
}
