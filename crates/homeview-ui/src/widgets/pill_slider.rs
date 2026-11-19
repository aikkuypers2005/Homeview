use iced::mouse;
use iced::touch;
use iced::widget::canvas::{self, Event, Frame, Geometry, Path, Stroke};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillOrientation {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliderVisualStyle {
    ThickPill,
    MediaScrubber,
}

pub struct PillSlider<'a, Message> {
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub orientation: PillOrientation,
    pub style: SliderVisualStyle,
    pub accent: Color,
    pub muted: bool,
    pub on_change: Box<dyn Fn(f32) -> Message + 'a>,
}

#[derive(Default)]
pub struct PillSliderState {
    dragging: bool,
}

impl<'a, Message> PillSlider<'a, Message> {
    pub fn horizontal(
        value: f32,
        min: f32,
        max: f32,
        accent: Color,
        on_change: impl Fn(f32) -> Message + 'a,
    ) -> Self {
        Self {
            value,
            min,
            max,
            orientation: PillOrientation::Horizontal,
            style: SliderVisualStyle::ThickPill,
            accent,
            muted: false,
            on_change: Box::new(on_change),
        }
    }

    #[allow(dead_code)]
    pub fn scrubber(
        value: f32,
        min: f32,
        max: f32,
        accent: Color,
        on_change: impl Fn(f32) -> Message + 'a,
    ) -> Self {
        Self {
            value,
            min,
            max,
            orientation: PillOrientation::Horizontal,
            style: SliderVisualStyle::MediaScrubber,
            accent,
            muted: false,
            on_change: Box::new(on_change),
        }
    }

    pub fn vertical(
        value: f32,
        min: f32,
        max: f32,
        accent: Color,
        on_change: impl Fn(f32) -> Message + 'a,
    ) -> Self {
        Self {
            value,
            min,
            max,
            orientation: PillOrientation::Vertical,
            style: SliderVisualStyle::ThickPill,
            accent,
            muted: false,
            on_change: Box::new(on_change),
        }
    }

    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    fn normalized(&self) -> f32 {
        let span = (self.max - self.min).max(f32::EPSILON);
        ((self.value - self.min) / span).clamp(0.0, 1.0)
    }

    fn value_at_point(&self, bounds: Rectangle, pos: Point) -> f32 {
        let ratio = match self.orientation {
            PillOrientation::Horizontal => {
                ((pos.x - bounds.x) / bounds.width.max(1.0)).clamp(0.0, 1.0)
            }
            PillOrientation::Vertical => {
                (1.0 - (pos.y - bounds.y) / bounds.height.max(1.0)).clamp(0.0, 1.0)
            }
        };
        self.min + ratio * (self.max - self.min)
    }
}

impl<'a, Message> canvas::Program<Message> for PillSlider<'a, Message> {
    type State = PillSliderState;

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
                    if bounds.contains(pos) {
                        state.dragging = true;
                        let next = self.value_at_point(bounds, pos);
                        return (
                            canvas::event::Status::Captured,
                            Some((self.on_change)(next)),
                        );
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.dragging => {
                let next = self.value_at_point(bounds, position);
                return (
                    canvas::event::Status::Captured,
                    Some((self.on_change)(next)),
                );
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.dragging => {
                state.dragging = false;
                return (canvas::event::Status::Captured, None);
            }
            Event::Touch(touch::Event::FingerPressed { position, .. }) => {
                if bounds.contains(position) {
                    state.dragging = true;
                    let next = self.value_at_point(bounds, position);
                    return (
                        canvas::event::Status::Captured,
                        Some((self.on_change)(next)),
                    );
                }
            }
            Event::Touch(touch::Event::FingerMoved { position, .. }) if state.dragging => {
                let next = self.value_at_point(bounds, position);
                return (
                    canvas::event::Status::Captured,
                    Some((self.on_change)(next)),
                );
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
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        let ratio = self.normalized();

        if self.style == SliderVisualStyle::MediaScrubber {
            let track_h = 6.0_f32;
            let track_y = (h - track_h) * 0.5;
            let track = Path::rounded_rectangle(
                Point::new(0.0, track_y),
                Size::new(w, track_h),
                3.0.into(),
            );
            frame.fill(&track, Color::from_rgba(1.0, 1.0, 1.0, 0.14));

            let fill_w = (w * ratio).max(track_h).min(w);
            if ratio > 0.005 {
                let filled = Path::rounded_rectangle(
                    Point::new(0.0, track_y),
                    Size::new(fill_w, track_h),
                    3.0.into(),
                );
                frame.fill(&filled, Color::from_rgba(0.96, 0.97, 0.98, 0.88));
            }

            let active = state.dragging || cursor.is_over(bounds);
            let knob_r = if active { 6.5 } else { 4.8 };
            let knob_x = (w * ratio).clamp(knob_r, (w - knob_r).max(knob_r));
            frame.fill(
                &Path::circle(Point::new(knob_x, h * 0.5), knob_r),
                self.accent,
            );
            return vec![frame.into_geometry()];
        }

        let radius = (w.min(h) * 0.44).min(22.0);

        // Recessed dark pill track
        let track = Path::rounded_rectangle(Point::ORIGIN, Size::new(w, h), radius.into());
        frame.fill(&track, Color::from_rgba(1.0, 1.0, 1.0, 0.09));

        let fill_color = if self.muted {
            Color::from_rgba(0.45, 0.48, 0.56, 0.55)
        } else {
            Color {
                a: 0.94,
                ..self.accent
            }
        };

        if ratio > 0.01 {
            let lum = 0.2126 * fill_color.r + 0.7152 * fill_color.g + 0.0722 * fill_color.b;
            let grip_color = if lum > 0.55 {
                Color::from_rgba(0.08, 0.10, 0.14, 0.45)
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, 0.85)
            };

            match self.orientation {
                PillOrientation::Horizontal => {
                    let fill_w = (w * ratio).max(radius * 1.2).min(w);
                    let fill_path =
                        Path::rounded_rectangle(Point::ORIGIN, Size::new(fill_w, h), radius.into());
                    frame.fill(&fill_path, fill_color);

                    let bar_x = (fill_w - 11.0).max(radius * 0.5);
                    let grip = Path::rounded_rectangle(
                        Point::new(bar_x, h * 0.28),
                        Size::new(3.2, h * 0.44),
                        2.0.into(),
                    );
                    frame.fill(&grip, grip_color);
                }
                PillOrientation::Vertical => {
                    let fill_h = (h * ratio).max(radius * 1.2).min(h);
                    let top_y = h - fill_h;
                    let fill_path = Path::rounded_rectangle(
                        Point::new(0.0, top_y),
                        Size::new(w, fill_h),
                        radius.into(),
                    );
                    frame.fill(&fill_path, fill_color);

                    let bar_y = (top_y + 11.0).min(h - radius * 0.5);
                    let grip = Path::rounded_rectangle(
                        Point::new(w * 0.30, bar_y),
                        Size::new(w * 0.40, 3.5),
                        2.0.into(),
                    );
                    frame.fill(&grip, grip_color);
                }
            }
        }

        frame.stroke(
            &track,
            Stroke::default()
                .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.14))
                .with_width(1.0),
        );

        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.dragging || cursor.is_over(bounds) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}
