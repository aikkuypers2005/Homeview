use std::time::{Duration, Instant};

use iced::mouse;
use iced::touch;
use iced::widget::canvas::{self, Event, Geometry, Path, Stroke};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};

use crate::motion::clock;
use crate::widgets::cached::Cached;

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

/// The value is reported at most this often while a finger drags the slider. The slider
/// itself follows the finger on every frame; only the messages are spaced out, so a slow
/// device (a light, a speaker) is not flooded.
const REPORT_INTERVAL: Duration = Duration::from_millis(33);
/// After the finger lifts, the slider stays where it was left for this long, so it does not
/// jump back while the device is still catching up.
const HOLD_AFTER_RELEASE: Duration = Duration::from_millis(600);

/// Everything the slider's drawn geometry depends on.
type SliderKey = (f32, PillOrientation, SliderVisualStyle, Color, bool, bool);

#[derive(Default)]
pub struct PillSliderState {
    dragging: bool,
    /// The value under the finger, and when the finger lifted (if it has).
    local: Option<(f32, Option<Instant>)>,
    last_report: Option<Instant>,
    /// The value under the finger has not been reported yet.
    unreported: bool,
    cache: Cached<SliderKey>,
}

impl PillSliderState {
    /// The finger is at `value`. Returns the value to report now, if it is time.
    fn drag_to(&mut self, value: f32, now: Instant) -> Option<f32> {
        self.local = Some((value, None));
        let due = self
            .last_report
            .map_or(true, |last| now.duration_since(last) >= REPORT_INTERVAL);
        self.unreported = !due;
        if due {
            self.last_report = Some(now);
        }
        due.then_some(value)
    }

    /// The finger has lifted. Returns the last value if it was never reported.
    fn release(&mut self, now: Instant) -> Option<f32> {
        self.dragging = false;
        let (value, _) = self.local?;
        self.local = Some((value, Some(now)));
        std::mem::take(&mut self.unreported).then_some(value)
    }

    /// The value to draw: the finger's while it drags and for a moment after, otherwise
    /// the one the app gives.
    fn shown(&self, given: f32, now: Instant) -> f32 {
        match self.local {
            Some((value, None)) if self.dragging => value,
            Some((value, Some(lifted))) if now.duration_since(lifted) < HOLD_AFTER_RELEASE => value,
            _ => given,
        }
    }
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

    fn normalized(&self, value: f32) -> f32 {
        let span = (self.max - self.min).max(f32::EPSILON);
        ((value - self.min) / span).clamp(0.0, 1.0)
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
        let now = clock::instant();
        let pressed_at = match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => cursor.position(),
            Event::Touch(touch::Event::FingerPressed { position, .. }) => Some(position),
            _ => None,
        };
        let moved_to = match event {
            Event::Mouse(mouse::Event::CursorMoved { position })
            | Event::Touch(touch::Event::FingerMoved { position, .. }) => Some(position),
            _ => None,
        };
        let lifted = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                | Event::Touch(touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. })
        );

        let report = if let Some(position) = pressed_at.filter(|at| bounds.contains(*at)) {
            // A press is always reported at once.
            state.dragging = true;
            state.last_report = None;
            state.drag_to(self.value_at_point(bounds, position), now)
        } else if let (Some(position), true) = (moved_to, state.dragging) {
            state.drag_to(self.value_at_point(bounds, position), now)
        } else if lifted && state.dragging {
            state.release(now)
        } else {
            return (canvas::event::Status::Ignored, None);
        };
        (
            canvas::event::Status::Captured,
            report.map(|value| (self.on_change)(value)),
        )
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let w = bounds.width;
        let h = bounds.height;
        let ratio = self.normalized(state.shown(self.value, clock::instant()));
        let active = self.style == SliderVisualStyle::MediaScrubber
            && (state.dragging || cursor.is_over(bounds));
        let key: SliderKey = (
            ratio,
            self.orientation,
            self.style,
            self.accent,
            self.muted,
            active,
        );

        vec![state.cache.draw(renderer, bounds.size(), key, |frame| {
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

                let knob_r = if active { 6.5 } else { 4.8 };
                let knob_x = (w * ratio).clamp(knob_r, (w - knob_r).max(knob_r));
                frame.fill(
                    &Path::circle(Point::new(knob_x, h * 0.5), knob_r),
                    self.accent,
                );
                return;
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
                        let fill_path = Path::rounded_rectangle(
                            Point::ORIGIN,
                            Size::new(fill_w, h),
                            radius.into(),
                        );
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
        })]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slider_follows_the_finger_but_reports_at_a_steady_pace() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut state = PillSliderState {
            dragging: true,
            ..PillSliderState::default()
        };

        // The first position is reported at once; the next two come too soon after it.
        assert_eq!(state.drag_to(10.0, at(0)), Some(10.0));
        assert_eq!(state.drag_to(11.0, at(8)), None);
        assert_eq!(state.drag_to(12.0, at(16)), None);
        // What is drawn is always where the finger is, reported or not.
        assert_eq!(state.shown(50.0, at(16)), 12.0);
        // Once the interval has passed, the current position goes out.
        assert_eq!(state.drag_to(13.0, at(40)), Some(13.0));

        // Lifting right after an unreported move reports that last position.
        assert_eq!(state.drag_to(14.0, at(45)), None);
        assert_eq!(state.release(at(50)), Some(14.0));
        assert!(!state.dragging);

        // The slider stays where it was left while the device catches up, then follows it.
        assert_eq!(state.shown(13.0, at(300)), 14.0);
        assert_eq!(state.shown(14.0, at(2000)), 14.0);
        assert_eq!(state.shown(20.0, at(2000)), 20.0);
    }

    #[test]
    fn lifting_after_a_reported_move_sends_nothing_more() {
        let start = Instant::now();
        let mut state = PillSliderState {
            dragging: true,
            ..PillSliderState::default()
        };
        assert_eq!(state.drag_to(30.0, start), Some(30.0));
        assert_eq!(state.release(start + Duration::from_millis(5)), None);
    }
}
