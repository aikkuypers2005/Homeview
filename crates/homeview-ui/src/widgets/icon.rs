use std::f32::consts::{FRAC_PI_4, PI};

use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, LineCap, LineJoin, Path, Stroke};
use iced::widget::container;
use iced::{Background, Border, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme};

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    Home,
    HouseAmber,
    Gear,
    PhotosPinwheel,
    SunCloud,
    SpotifyWaves,
    WindHaze,
    RockerSwitch,
    Doorway,
    HomePod,
    DeskLamp,
    PendantLamp,
    HumidityGrid,
    Lightbulb,
    LampFloor,
    LightStrip,
    Sliders,
    Play,
    Pause,
    SkipBack,
    SkipForward,
    SpeakerWave,
    SpeakerMute,
    MusicNote,
    Bell,
    Video,
    Expand,
    Battery,
    Flame,
    Leaf,
    Sparkles,
    Power,
    Thermometer,
    Droplet,
    Plus,
    Minus,
    Pin,
    ChevronLeft,
    ChevronRight,
    Search,
    Wifi,
    SunBrightness,
    QrCode,
    Checkmark,
    WeatherSunny,
    WeatherClearNight,
    WeatherPartlyCloudyNight,
    WeatherCloudy,
    WeatherRain,
    WeatherSnow,
    WeatherThunder,
    Sunrise,
    Sunset,
    Calendar,
    Eye,
    Gauge,
    LocationArrow,
}

#[derive(Debug, Clone, Copy)]
pub struct VectorIcon {
    pub kind: IconKind,
    pub color: Color,
}

pub fn icon<'a, Message: 'a>(kind: IconKind, size: f32, color: Color) -> Element<'a, Message> {
    iced::widget::canvas(VectorIcon { kind, color })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

pub fn icon_badge<'a, Message: 'a>(
    kind: IconKind,
    diameter: f32,
    icon_size: f32,
    fg: Color,
    bg: Color,
) -> Element<'a, Message> {
    container(icon(kind, icon_size, fg))
        .width(Length::Fixed(diameter))
        .height(Length::Fixed(diameter))
        .center_x(Length::Fixed(diameter))
        .center_y(Length::Fixed(diameter))
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.12),
                width: 1.0,
                radius: 999.0.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// Apple Settings rounded-square ("squircle") icon badge (`7px` radius at `32px`, `15px` at `64px`).
pub fn app_squircle_badge<'a, Message: 'a>(
    kind: IconKind,
    box_size: f32,
    icon_size: f32,
    fg: Color,
    bg: Color,
) -> Element<'a, Message> {
    let radius = (box_size * 0.23).round().max(7.0);
    container(icon(kind, icon_size, fg))
        .width(Length::Fixed(box_size))
        .height(Length::Fixed(box_size))
        .center_x(Length::Fixed(box_size))
        .center_y(Length::Fixed(box_size))
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(bg)),
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.14),
                width: 1.0,
                radius: radius.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// Maps a `WeatherCondition` + `is_day` to its multicolor Apple Weather vector icon.
pub fn weather_condition_icon<'a, Message: 'a>(
    cond: homeview_core::weather::WeatherCondition,
    is_day: bool,
    size: f32,
) -> Element<'a, Message> {
    use homeview_core::weather::WeatherCondition;
    let kind = match cond {
        WeatherCondition::Clear => {
            if is_day {
                IconKind::WeatherSunny
            } else {
                IconKind::WeatherClearNight
            }
        }
        WeatherCondition::PartlyCloudy => {
            if is_day {
                IconKind::SunCloud
            } else {
                IconKind::WeatherPartlyCloudyNight
            }
        }
        WeatherCondition::Cloudy => IconKind::WeatherCloudy,
        WeatherCondition::Fog => IconKind::WindHaze,
        WeatherCondition::Drizzle | WeatherCondition::Rain | WeatherCondition::HeavyRain => {
            IconKind::WeatherRain
        }
        WeatherCondition::Snow => IconKind::WeatherSnow,
        WeatherCondition::Thunderstorm => IconKind::WeatherThunder,
    };
    icon(kind, size, Color::WHITE)
}

impl<Message> canvas::Program<Message> for VectorIcon {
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
        let s = bounds.width.min(bounds.height).max(1.0) / 24.0;
        let p = |x: f32, y: f32| Point::new(x * s, y * s);
        let stroke_w = (2.05 * s).max(1.4);

        let stroke = || {
            Stroke::default()
                .with_color(self.color)
                .with_width(stroke_w)
                .with_line_cap(LineCap::Round)
                .with_line_join(LineJoin::Round)
        };

        let thin_stroke = || {
            Stroke::default()
                .with_color(self.color)
                .with_width((1.65 * s).max(1.2))
                .with_line_cap(LineCap::Round)
                .with_line_join(LineJoin::Round)
        };

        match self.kind {
            IconKind::HouseAmber => {
                let body = Path::new(|b| {
                    b.move_to(p(5.2, 11.0));
                    b.line_to(p(12.0, 5.0));
                    b.line_to(p(18.8, 11.0));
                    b.line_to(p(18.8, 20.2));
                    b.line_to(p(5.2, 20.2));
                    b.close();
                });
                frame.fill(&body, Color::from_rgb8(255, 159, 10));
                let inner_glow = Path::rounded_rectangle(
                    p(8.2, 11.8),
                    Size::new(7.6 * s, 8.4 * s),
                    (1.6 * s).into(),
                );
                frame.fill(&inner_glow, Color::from_rgb8(255, 214, 42));
                let roof = Path::new(|b| {
                    b.move_to(p(3.0, 11.8));
                    b.line_to(p(12.0, 3.8));
                    b.line_to(p(21.0, 11.8));
                });
                frame.stroke(
                    &roof,
                    Stroke::default()
                        .with_color(Color::from_rgb8(245, 130, 8))
                        .with_width((2.6 * s).max(1.8))
                        .with_line_cap(LineCap::Round)
                        .with_line_join(LineJoin::Round),
                );
            }
            IconKind::Gear => {
                let outer = Path::circle(p(12.0, 12.0), 6.2 * s);
                frame.stroke(
                    &outer,
                    Stroke::default()
                        .with_color(self.color)
                        .with_width((2.4 * s).max(1.6)),
                );
                for i in 0..8 {
                    let ang = (i as f32) * FRAC_PI_4;
                    let x1 = 12.0 + ang.cos() * 6.4;
                    let y1 = 12.0 + ang.sin() * 6.4;
                    let x2 = 12.0 + ang.cos() * 9.3;
                    let y2 = 12.0 + ang.sin() * 9.3;
                    frame.stroke(
                        &Path::line(p(x1, y1), p(x2, y2)),
                        Stroke::default()
                            .with_color(self.color)
                            .with_width((2.5 * s).max(1.6))
                            .with_line_cap(LineCap::Round),
                    );
                }
                frame.stroke(&Path::circle(p(12.0, 12.0), 2.8 * s), thin_stroke());
            }
            IconKind::PhotosPinwheel => {
                let colors = [
                    Color::from_rgba8(255, 59, 48, 0.85),  // Red
                    Color::from_rgba8(255, 149, 0, 0.85),  // Orange
                    Color::from_rgba8(255, 204, 0, 0.85),  // Yellow
                    Color::from_rgba8(52, 199, 89, 0.85),  // Green
                    Color::from_rgba8(0, 199, 190, 0.85),  // Teal
                    Color::from_rgba8(0, 122, 255, 0.85),  // Blue
                    Color::from_rgba8(175, 82, 222, 0.85), // Purple
                    Color::from_rgba8(255, 45, 85, 0.85),  // Pink
                ];
                for (i, &col) in colors.iter().enumerate() {
                    let ang = (i as f32) * FRAC_PI_4 - PI * 0.5;
                    let cx = 12.0 + ang.cos() * 4.4;
                    let cy = 12.0 + ang.sin() * 4.4;
                    frame.fill(&Path::circle(p(cx, cy), 3.6 * s), col);
                }
            }
            IconKind::SunCloud => {
                // Warm golden sun peeking from upper-left
                frame.fill(
                    &Path::circle(p(9.0, 9.0), 4.8 * s),
                    Color::from_rgb8(255, 204, 0),
                );
                // Crisp layered white Apple Weather cloud in foreground
                frame.fill(&Path::circle(p(11.5, 14.2), 4.2 * s), Color::WHITE);
                frame.fill(&Path::circle(p(15.8, 12.8), 5.0 * s), Color::WHITE);
                frame.fill(&Path::circle(p(18.8, 15.2), 3.4 * s), Color::WHITE);
                let base = Path::rounded_rectangle(
                    p(8.2, 13.8),
                    Size::new(13.2 * s, 5.0 * s),
                    (2.5 * s).into(),
                );
                frame.fill(&base, Color::WHITE);
            }
            IconKind::SpotifyWaves => {
                // Three signature curved acoustic arcs
                let w1 = Path::new(|b| {
                    b.move_to(p(5.2, 8.8));
                    b.bezier_curve_to(p(10.0, 6.8), p(15.2, 7.2), p(19.2, 9.6));
                });
                let w2 = Path::new(|b| {
                    b.move_to(p(6.4, 12.6));
                    b.bezier_curve_to(p(10.5, 11.0), p(14.6, 11.4), p(17.8, 13.4));
                });
                let w3 = Path::new(|b| {
                    b.move_to(p(7.6, 16.2));
                    b.bezier_curve_to(p(10.8, 15.0), p(14.0, 15.3), p(16.5, 16.8));
                });
                frame.stroke(
                    &w1,
                    Stroke::default()
                        .with_color(self.color)
                        .with_width((2.5 * s).max(1.8))
                        .with_line_cap(LineCap::Round),
                );
                frame.stroke(&w2, stroke());
                frame.stroke(&w3, thin_stroke());
            }
            IconKind::WindHaze => {
                frame.stroke(&Path::line(p(2.5, 7.0), p(15.5, 7.0)), stroke());
                frame.stroke(&Path::line(p(18.5, 7.0), p(21.5, 7.0)), stroke());
                frame.stroke(&Path::line(p(5.5, 12.0), p(21.5, 12.0)), stroke());
                frame.stroke(&Path::line(p(2.5, 17.0), p(12.5, 17.0)), stroke());
                frame.stroke(&Path::line(p(15.8, 17.0), p(19.5, 17.0)), stroke());
            }
            IconKind::RockerSwitch => {
                let plate = Path::rounded_rectangle(
                    p(5.2, 4.2),
                    Size::new(13.6 * s, 15.6 * s),
                    (2.4 * s).into(),
                );
                frame.fill(&plate, Color::from_rgb8(208, 210, 216));
                let slot = Path::rounded_rectangle(
                    p(10.3, 7.5),
                    Size::new(3.4 * s, 9.0 * s),
                    (1.2 * s).into(),
                );
                frame.fill(&slot, Color::from_rgb8(250, 250, 252));
                let led = Path::rounded_rectangle(
                    p(10.8, 8.8),
                    Size::new(2.4 * s, 2.2 * s),
                    (0.8 * s).into(),
                );
                frame.fill(&led, Color::from_rgb8(52, 199, 89));
            }
            IconKind::Doorway => {
                let frame_path = Path::new(|b| {
                    b.move_to(p(5.5, 19.5));
                    b.line_to(p(5.5, 4.8));
                    b.line_to(p(18.0, 4.8));
                    b.line_to(p(18.0, 19.5));
                });
                frame.stroke(&frame_path, stroke());
                let open_leaf = Path::new(|b| {
                    b.move_to(p(12.5, 4.8));
                    b.line_to(p(17.5, 6.8));
                    b.line_to(p(17.5, 18.2));
                    b.line_to(p(12.5, 19.8));
                    b.close();
                });
                frame.fill(&open_leaf, self.color);
            }
            IconKind::HomePod => {
                let body = Path::rounded_rectangle(
                    p(5.8, 4.2),
                    Size::new(12.4 * s, 15.8 * s),
                    (5.6 * s).into(),
                );
                frame.fill(&body, self.color);
                let top_orb = Path::rounded_rectangle(
                    p(8.4, 5.2),
                    Size::new(7.2 * s, 2.2 * s),
                    (1.1 * s).into(),
                );
                frame.fill(&top_orb, Color::from_rgba(1.0, 1.0, 1.0, 0.55));
            }
            IconKind::DeskLamp => {
                let foot = Path::line(p(6.0, 20.2), p(15.0, 20.2));
                let arm = Path::new(|b| {
                    b.move_to(p(10.5, 20.2));
                    b.line_to(p(7.2, 12.5));
                    b.line_to(p(13.5, 6.5));
                });
                let head = Path::new(|b| {
                    b.move_to(p(11.8, 5.0));
                    b.line_to(p(18.8, 8.2));
                    b.line_to(p(15.5, 11.2));
                    b.close();
                });
                frame.stroke(&foot, stroke());
                frame.stroke(&arm, stroke());
                frame.fill(&head, self.color);
            }
            IconKind::PendantLamp => {
                let cord = Path::line(p(12.0, 3.5), p(12.0, 8.5));
                let dome = Path::new(|b| {
                    b.move_to(p(5.0, 14.8));
                    b.bezier_curve_to(p(5.5, 8.5), p(18.5, 8.5), p(19.0, 14.8));
                    b.close();
                });
                frame.stroke(&cord, thin_stroke());
                frame.fill(&dome, self.color);
                frame.fill(&Path::circle(p(12.0, 16.0), 1.8 * s), self.color);
            }
            IconKind::HumidityGrid => {
                let box_bg = Path::rounded_rectangle(
                    p(3.5, 3.5),
                    Size::new(17.0 * s, 17.0 * s),
                    (4.2 * s).into(),
                );
                frame.fill(&box_bg, self.color);
                let slit_stroke = Stroke::default()
                    .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.85))
                    .with_width((1.6 * s).max(1.1))
                    .with_line_cap(LineCap::Round);
                for sx in [9.0, 12.0, 15.0] {
                    frame.stroke(&Path::line(p(sx, 7.5), p(sx, 14.5)), slit_stroke);
                }
            }
            IconKind::Home => {
                let roof = Path::new(|b| {
                    b.move_to(p(3.0, 10.5));
                    b.line_to(p(12.0, 3.2));
                    b.line_to(p(21.0, 10.5));
                });
                let body = Path::new(|b| {
                    b.move_to(p(5.5, 9.5));
                    b.line_to(p(5.5, 20.0));
                    b.line_to(p(10.0, 20.0));
                    b.line_to(p(10.0, 14.2));
                    b.line_to(p(14.0, 14.2));
                    b.line_to(p(14.0, 20.0));
                    b.line_to(p(18.5, 20.0));
                    b.line_to(p(18.5, 9.5));
                });
                frame.stroke(&roof, stroke());
                frame.stroke(&body, stroke());
            }
            IconKind::Lightbulb => {
                let bulb = Path::circle(p(12.0, 9.5), 5.6 * s);
                frame.fill(&bulb, self.color);
                let neck = Path::rounded_rectangle(
                    p(9.2, 13.5),
                    Size::new(5.6 * s, 3.6 * s),
                    (1.5 * s).into(),
                );
                frame.fill(&neck, self.color);
                let base1 = Path::line(p(9.5, 19.0), p(14.5, 19.0));
                let base2 = Path::line(p(10.5, 21.2), p(13.5, 21.2));
                frame.stroke(&base1, stroke());
                frame.stroke(&base2, stroke());
            }
            IconKind::LampFloor => {
                let shade = Path::new(|b| {
                    b.move_to(p(7.5, 4.0));
                    b.line_to(p(16.5, 4.0));
                    b.line_to(p(18.5, 10.5));
                    b.line_to(p(5.5, 10.5));
                    b.close();
                });
                frame.fill(&shade, self.color);
                let pole = Path::line(p(12.0, 10.5), p(12.0, 20.5));
                let foot = Path::line(p(8.0, 20.5), p(16.0, 20.5));
                frame.stroke(&pole, stroke());
                frame.stroke(&foot, stroke());
            }
            IconKind::LightStrip => {
                let bar = Path::rounded_rectangle(
                    p(3.0, 9.5),
                    Size::new(18.0 * s, 5.0 * s),
                    (2.5 * s).into(),
                );
                frame.stroke(&bar, stroke());
                for cx in [7.5, 12.0, 16.5] {
                    frame.fill(&Path::circle(p(cx, 12.0), 1.3 * s), self.color);
                }
                let ray1 = Path::line(p(12.0, 4.2), p(12.0, 6.5));
                let ray2 = Path::line(p(6.5, 5.2), p(7.8, 7.0));
                let ray3 = Path::line(p(17.5, 5.2), p(16.2, 7.0));
                frame.stroke(&ray1, thin_stroke());
                frame.stroke(&ray2, thin_stroke());
                frame.stroke(&ray3, thin_stroke());
            }
            IconKind::Sliders => {
                let l1 = Path::line(p(4.0, 7.0), p(20.0, 7.0));
                let l2 = Path::line(p(4.0, 12.0), p(20.0, 12.0));
                let l3 = Path::line(p(4.0, 17.0), p(20.0, 17.0));
                frame.stroke(&l1, thin_stroke());
                frame.stroke(&l2, thin_stroke());
                frame.stroke(&l3, thin_stroke());
                frame.fill(&Path::circle(p(9.0, 7.0), 2.3 * s), self.color);
                frame.fill(&Path::circle(p(15.5, 12.0), 2.3 * s), self.color);
                frame.fill(&Path::circle(p(10.5, 17.0), 2.3 * s), self.color);
            }
            IconKind::Play => {
                let tri = Path::new(|b| {
                    b.move_to(p(7.5, 5.0));
                    b.line_to(p(19.0, 12.0));
                    b.line_to(p(7.5, 19.0));
                    b.close();
                });
                frame.fill(&tri, self.color);
                frame.stroke(&tri, thin_stroke());
            }
            IconKind::Pause => {
                let b1 = Path::rounded_rectangle(
                    p(6.8, 5.2),
                    Size::new(3.6 * s, 13.6 * s),
                    (1.5 * s).into(),
                );
                let b2 = Path::rounded_rectangle(
                    p(13.6, 5.2),
                    Size::new(3.6 * s, 13.6 * s),
                    (1.5 * s).into(),
                );
                frame.fill(&b1, self.color);
                frame.fill(&b2, self.color);
            }
            IconKind::SkipBack => {
                let bar = Path::line(p(5.5, 6.2), p(5.5, 17.8));
                let tri1 = Path::new(|b| {
                    b.move_to(p(18.5, 6.2));
                    b.line_to(p(9.5, 12.0));
                    b.line_to(p(18.5, 17.8));
                    b.close();
                });
                frame.stroke(&bar, stroke());
                frame.fill(&tri1, self.color);
            }
            IconKind::SkipForward => {
                let bar = Path::line(p(18.5, 6.2), p(18.5, 17.8));
                let tri1 = Path::new(|b| {
                    b.move_to(p(5.5, 6.2));
                    b.line_to(p(14.5, 12.0));
                    b.line_to(p(5.5, 17.8));
                    b.close();
                });
                frame.stroke(&bar, stroke());
                frame.fill(&tri1, self.color);
            }
            IconKind::SpeakerWave => {
                let cone = Path::new(|b| {
                    b.move_to(p(4.0, 9.5));
                    b.line_to(p(8.0, 9.5));
                    b.line_to(p(13.0, 5.5));
                    b.line_to(p(13.0, 18.5));
                    b.line_to(p(8.0, 14.5));
                    b.line_to(p(4.0, 14.5));
                    b.close();
                });
                frame.fill(&cone, self.color);
                let w1 = Path::new(|b| {
                    b.arc(canvas::path::Arc {
                        center: p(13.5, 12.0),
                        radius: 3.8 * s,
                        start_angle: iced::Radians(-FRAC_PI_4),
                        end_angle: iced::Radians(FRAC_PI_4),
                    });
                });
                let w2 = Path::new(|b| {
                    b.arc(canvas::path::Arc {
                        center: p(13.5, 12.0),
                        radius: 6.8 * s,
                        start_angle: iced::Radians(-FRAC_PI_4),
                        end_angle: iced::Radians(FRAC_PI_4),
                    });
                });
                frame.stroke(&w1, stroke());
                frame.stroke(&w2, stroke());
            }
            IconKind::SpeakerMute => {
                let cone = Path::new(|b| {
                    b.move_to(p(4.0, 9.5));
                    b.line_to(p(8.0, 9.5));
                    b.line_to(p(13.0, 5.5));
                    b.line_to(p(13.0, 18.5));
                    b.line_to(p(8.0, 14.5));
                    b.line_to(p(4.0, 14.5));
                    b.close();
                });
                frame.fill(&cone, self.color);
                let x1 = Path::line(p(16.0, 9.2), p(21.0, 14.8));
                let x2 = Path::line(p(21.0, 9.2), p(16.0, 14.8));
                frame.stroke(&x1, stroke());
                frame.stroke(&x2, stroke());
            }
            IconKind::MusicNote => {
                let stems = Path::new(|b| {
                    b.move_to(p(9.0, 17.5));
                    b.line_to(p(9.0, 6.5));
                    b.line_to(p(19.0, 4.5));
                    b.line_to(p(19.0, 15.5));
                });
                frame.stroke(&stems, stroke());
                frame.fill(&Path::circle(p(7.0, 17.8), 2.5 * s), self.color);
                frame.fill(&Path::circle(p(17.0, 15.8), 2.5 * s), self.color);
            }
            IconKind::Bell => {
                let bell = Path::new(|b| {
                    b.move_to(p(6.2, 16.2));
                    b.line_to(p(6.2, 11.2));
                    b.bezier_curve_to(p(6.2, 6.0), p(17.8, 6.0), p(17.8, 11.2));
                    b.line_to(p(17.8, 16.2));
                    b.close();
                });
                let brim = Path::line(p(4.4, 16.4), p(19.6, 16.4));
                frame.fill(&bell, self.color);
                frame.stroke(&brim, stroke());
                frame.fill(&Path::circle(p(12.0, 5.0), 1.4 * s), self.color);
                frame.fill(&Path::circle(p(12.0, 19.5), 1.9 * s), self.color);
            }
            IconKind::Video => {
                let cam_box = Path::rounded_rectangle(
                    p(3.2, 7.0),
                    Size::new(11.8 * s, 10.0 * s),
                    (2.2 * s).into(),
                );
                let lens = Path::new(|b| {
                    b.move_to(p(15.2, 10.2));
                    b.line_to(p(20.8, 7.4));
                    b.line_to(p(20.8, 16.6));
                    b.line_to(p(15.2, 13.8));
                    b.close();
                });
                frame.fill(&cam_box, self.color);
                frame.fill(&lens, self.color);
            }
            IconKind::Expand => {
                let c1 = Path::new(|b| {
                    b.move_to(p(14.5, 4.5));
                    b.line_to(p(19.5, 4.5));
                    b.line_to(p(19.5, 9.5));
                });
                let c2 = Path::new(|b| {
                    b.move_to(p(9.5, 19.5));
                    b.line_to(p(4.5, 19.5));
                    b.line_to(p(4.5, 14.5));
                });
                let d1 = Path::line(p(19.5, 4.5), p(13.5, 10.5));
                let d2 = Path::line(p(4.5, 19.5), p(10.5, 13.5));
                frame.stroke(&c1, stroke());
                frame.stroke(&c2, stroke());
                frame.stroke(&d1, stroke());
                frame.stroke(&d2, stroke());
            }
            IconKind::Battery => {
                let shell = Path::rounded_rectangle(
                    p(3.0, 7.5),
                    Size::new(15.5 * s, 9.0 * s),
                    (2.0 * s).into(),
                );
                let fill = Path::rounded_rectangle(
                    p(5.2, 9.6),
                    Size::new(10.2 * s, 4.8 * s),
                    (1.0 * s).into(),
                );
                let tip = Path::line(p(20.5, 10.2), p(20.5, 13.8));
                frame.stroke(&shell, thin_stroke());
                frame.fill(&fill, self.color);
                frame.stroke(&tip, stroke());
            }
            IconKind::Flame => {
                let flame = Path::new(|b| {
                    b.move_to(p(12.0, 3.2));
                    b.bezier_curve_to(p(17.5, 8.0), p(19.0, 12.2), p(17.2, 16.8));
                    b.bezier_curve_to(p(15.8, 19.8), p(13.5, 20.8), p(12.0, 20.8));
                    b.bezier_curve_to(p(8.5, 20.8), p(6.2, 18.2), p(6.5, 14.2));
                    b.bezier_curve_to(p(6.8, 10.8), p(9.5, 7.5), p(12.0, 3.2));
                    b.close();
                });
                frame.fill(&flame, self.color);
            }
            IconKind::Leaf => {
                let leaf = Path::new(|b| {
                    b.move_to(p(5.5, 18.5));
                    b.bezier_curve_to(p(5.5, 9.0), p(11.5, 4.5), p(19.5, 4.5));
                    b.bezier_curve_to(p(19.5, 12.5), p(15.0, 18.5), p(5.5, 18.5));
                    b.close();
                });
                let vein = Path::line(p(5.0, 19.0), p(14.5, 10.5));
                frame.stroke(&leaf, stroke());
                frame.stroke(&vein, thin_stroke());
            }
            IconKind::Sparkles => {
                let star = Path::new(|b| {
                    b.move_to(p(12.0, 3.5));
                    b.line_to(p(14.0, 9.8));
                    b.line_to(p(20.5, 12.0));
                    b.line_to(p(14.0, 14.2));
                    b.line_to(p(12.0, 20.5));
                    b.line_to(p(10.0, 14.2));
                    b.line_to(p(3.5, 12.0));
                    b.line_to(p(10.0, 9.8));
                    b.close();
                });
                frame.fill(&star, self.color);
            }
            IconKind::Power => {
                let ring = Path::new(|b| {
                    b.arc(canvas::path::Arc {
                        center: p(12.0, 12.8),
                        radius: 6.8 * s,
                        start_angle: iced::Radians(-PI * 0.28),
                        end_angle: iced::Radians(PI * 1.28),
                    });
                });
                let stem = Path::line(p(12.0, 4.2), p(12.0, 12.0));
                frame.stroke(&ring, stroke());
                frame.stroke(&stem, stroke());
            }
            IconKind::Thermometer => {
                let tube = Path::rounded_rectangle(
                    p(9.8, 3.8),
                    Size::new(4.4 * s, 12.5 * s),
                    (2.2 * s).into(),
                );
                frame.stroke(&tube, thin_stroke());
                frame.fill(&Path::circle(p(12.0, 17.5), 3.4 * s), self.color);
                frame.stroke(&Path::line(p(12.0, 9.5), p(12.0, 16.0)), stroke());
            }
            IconKind::Droplet => {
                let drop = Path::new(|b| {
                    b.move_to(p(12.0, 4.0));
                    b.bezier_curve_to(p(17.0, 10.5), p(17.8, 14.2), p(16.8, 17.2));
                    b.bezier_curve_to(p(15.6, 19.8), p(13.8, 20.5), p(12.0, 20.5));
                    b.bezier_curve_to(p(10.2, 20.5), p(8.4, 19.8), p(7.2, 17.2));
                    b.bezier_curve_to(p(6.2, 14.2), p(7.0, 10.5), p(12.0, 4.0));
                    b.close();
                });
                frame.stroke(&drop, stroke());
            }
            IconKind::Plus => {
                frame.stroke(&Path::line(p(6.0, 12.0), p(18.0, 12.0)), stroke());
                frame.stroke(&Path::line(p(12.0, 6.0), p(12.0, 18.0)), stroke());
            }
            IconKind::Minus => {
                frame.stroke(&Path::line(p(6.0, 12.0), p(18.0, 12.0)), stroke());
            }
            IconKind::Pin => {
                let head = Path::new(|b| {
                    b.move_to(p(8.0, 4.5));
                    b.line_to(p(16.0, 4.5));
                    b.line_to(p(15.0, 11.0));
                    b.line_to(p(17.5, 13.5));
                    b.line_to(p(6.5, 13.5));
                    b.line_to(p(9.0, 11.0));
                    b.close();
                });
                let needle = Path::line(p(12.0, 13.5), p(12.0, 20.2));
                frame.fill(&head, self.color);
                frame.stroke(&needle, stroke());
            }
            IconKind::ChevronLeft => {
                let chev = Path::new(|b| {
                    b.move_to(p(15.2, 5.0));
                    b.line_to(p(8.2, 12.0));
                    b.line_to(p(15.2, 19.0));
                });
                frame.stroke(
                    &chev,
                    Stroke::default()
                        .with_color(self.color)
                        .with_width((2.5 * s).max(1.8))
                        .with_line_cap(LineCap::Round)
                        .with_line_join(LineJoin::Round),
                );
            }
            IconKind::ChevronRight => {
                let chev = Path::new(|b| {
                    b.move_to(p(9.0, 5.5));
                    b.line_to(p(15.5, 12.0));
                    b.line_to(p(9.0, 18.5));
                });
                frame.stroke(
                    &chev,
                    Stroke::default()
                        .with_color(self.color)
                        .with_width((2.3 * s).max(1.6))
                        .with_line_cap(LineCap::Round)
                        .with_line_join(LineJoin::Round),
                );
            }
            IconKind::Search => {
                frame.stroke(&Path::circle(p(10.5, 10.5), 5.8 * s), stroke());
                frame.stroke(&Path::line(p(15.0, 15.0), p(20.0, 20.0)), stroke());
            }
            IconKind::Wifi => {
                for (r, y_off) in [(9.5, 18.0), (6.3, 18.0), (3.2, 18.0)] {
                    let arc = Path::new(|b| {
                        b.arc(canvas::path::Arc {
                            center: p(12.0, y_off),
                            radius: r * s,
                            start_angle: iced::Radians(-PI * 0.78),
                            end_angle: iced::Radians(-PI * 0.22),
                        });
                    });
                    frame.stroke(&arc, stroke());
                }
                frame.fill(&Path::circle(p(12.0, 18.5), 1.6 * s), self.color);
            }
            IconKind::SunBrightness => {
                frame.fill(&Path::circle(p(12.0, 12.0), 4.2 * s), self.color);
                for i in 0..8 {
                    let ang = (i as f32) * FRAC_PI_4;
                    let x1 = 12.0 + ang.cos() * 6.5;
                    let y1 = 12.0 + ang.sin() * 6.5;
                    let x2 = 12.0 + ang.cos() * 9.4;
                    let y2 = 12.0 + ang.sin() * 9.4;
                    frame.stroke(&Path::line(p(x1, y1), p(x2, y2)), thin_stroke());
                }
            }
            IconKind::QrCode => {
                for (rx, ry) in [(4.0, 4.0), (14.0, 4.0), (4.0, 14.0)] {
                    let sq = Path::rounded_rectangle(
                        p(rx, ry),
                        Size::new(6.0 * s, 6.0 * s),
                        (1.2 * s).into(),
                    );
                    frame.stroke(&sq, thin_stroke());
                    frame.fill(&Path::circle(p(rx + 3.0, ry + 3.0), 1.3 * s), self.color);
                }
                frame.fill(&Path::circle(p(15.2, 15.2), 1.3 * s), self.color);
                frame.fill(&Path::circle(p(18.8, 15.2), 1.3 * s), self.color);
                frame.fill(&Path::circle(p(15.2, 18.8), 1.3 * s), self.color);
                frame.fill(&Path::circle(p(18.8, 18.8), 1.3 * s), self.color);
            }
            IconKind::Checkmark => {
                let chk = Path::new(|b| {
                    b.move_to(p(5.0, 12.6));
                    b.line_to(p(9.8, 17.5));
                    b.line_to(p(19.2, 6.8));
                });
                frame.stroke(
                    &chk,
                    Stroke::default()
                        .with_color(self.color)
                        .with_width((2.6 * s).max(1.8))
                        .with_line_cap(LineCap::Round)
                        .with_line_join(LineJoin::Round),
                );
            }
            IconKind::WeatherSunny => {
                let gold = Color::from_rgb8(255, 214, 10);
                frame.fill(&Path::circle(p(12.0, 12.0), 5.2 * s), gold);
                for i in 0..8 {
                    let ang = (i as f32) * FRAC_PI_4;
                    let x1 = 12.0 + ang.cos() * 7.4;
                    let y1 = 12.0 + ang.sin() * 7.4;
                    let x2 = 12.0 + ang.cos() * 10.0;
                    let y2 = 12.0 + ang.sin() * 10.0;
                    frame.stroke(
                        &Path::line(p(x1, y1), p(x2, y2)),
                        Stroke::default()
                            .with_color(gold)
                            .with_width((2.1 * s).max(1.4))
                            .with_line_cap(LineCap::Round),
                    );
                }
            }
            IconKind::WeatherClearNight => {
                let moon_col = Color::from_rgb8(224, 234, 252);
                let crescent = Path::new(|b| {
                    b.move_to(p(14.5, 4.5));
                    b.bezier_curve_to(p(8.0, 5.2), p(5.0, 12.2), p(8.8, 17.2));
                    b.bezier_curve_to(p(12.2, 20.8), p(17.8, 19.6), p(19.5, 15.5));
                    b.bezier_curve_to(p(14.2, 16.2), p(11.0, 12.0), p(14.5, 4.5));
                    b.close();
                });
                frame.fill(&crescent, moon_col);
                frame.fill(&Path::circle(p(17.8, 7.2), 1.1 * s), moon_col);
            }
            IconKind::WeatherPartlyCloudyNight => {
                let moon_col = Color::from_rgb8(216, 228, 250);
                frame.fill(&Path::circle(p(9.2, 8.8), 4.4 * s), moon_col);
                frame.fill(&Path::circle(p(11.5, 14.2), 4.2 * s), Color::WHITE);
                frame.fill(&Path::circle(p(15.8, 12.8), 5.0 * s), Color::WHITE);
                frame.fill(&Path::circle(p(18.8, 15.2), 3.4 * s), Color::WHITE);
                let base = Path::rounded_rectangle(
                    p(8.2, 13.8),
                    Size::new(13.2 * s, 5.0 * s),
                    (2.5 * s).into(),
                );
                frame.fill(&base, Color::WHITE);
            }
            IconKind::WeatherCloudy => {
                let back = Color::from_rgba(0.82, 0.88, 0.96, 0.72);
                frame.fill(&Path::circle(p(9.0, 10.5), 4.2 * s), back);
                frame.fill(&Path::circle(p(13.5, 9.5), 4.6 * s), back);
                frame.fill(&Path::circle(p(9.5, 14.2), 4.2 * s), Color::WHITE);
                frame.fill(&Path::circle(p(14.2, 12.6), 5.2 * s), Color::WHITE);
                frame.fill(&Path::circle(p(18.2, 14.8), 3.6 * s), Color::WHITE);
                let base = Path::rounded_rectangle(
                    p(6.2, 13.8),
                    Size::new(14.8 * s, 5.0 * s),
                    (2.5 * s).into(),
                );
                frame.fill(&base, Color::WHITE);
            }
            IconKind::WeatherRain => {
                frame.fill(&Path::circle(p(9.2, 11.2), 3.8 * s), Color::WHITE);
                frame.fill(&Path::circle(p(13.8, 9.8), 4.6 * s), Color::WHITE);
                frame.fill(&Path::circle(p(17.8, 11.8), 3.2 * s), Color::WHITE);
                let base = Path::rounded_rectangle(
                    p(6.2, 10.8),
                    Size::new(14.2 * s, 4.5 * s),
                    (2.2 * s).into(),
                );
                frame.fill(&base, Color::WHITE);
                let drop_stroke = Stroke::default()
                    .with_color(Color::from_rgb8(90, 200, 250))
                    .with_width((2.0 * s).max(1.4))
                    .with_line_cap(LineCap::Round);
                for dx in [8.8, 12.8, 16.8] {
                    frame.stroke(&Path::line(p(dx, 17.0), p(dx - 1.3, 20.6)), drop_stroke);
                }
            }
            IconKind::WeatherSnow => {
                frame.fill(&Path::circle(p(9.2, 11.0), 3.8 * s), Color::WHITE);
                frame.fill(&Path::circle(p(13.8, 9.6), 4.6 * s), Color::WHITE);
                frame.fill(&Path::circle(p(17.8, 11.6), 3.2 * s), Color::WHITE);
                let base = Path::rounded_rectangle(
                    p(6.2, 10.6),
                    Size::new(14.2 * s, 4.5 * s),
                    (2.2 * s).into(),
                );
                frame.fill(&base, Color::WHITE);
                let ice = Color::from_rgb8(186, 230, 253);
                for (sx, sy) in [(8.5, 18.5), (12.5, 19.6), (16.5, 18.5)] {
                    frame.fill(&Path::circle(p(sx, sy), 1.4 * s), ice);
                }
            }
            IconKind::WeatherThunder => {
                frame.fill(&Path::circle(p(9.2, 10.5), 3.8 * s), Color::WHITE);
                frame.fill(&Path::circle(p(13.8, 9.2), 4.6 * s), Color::WHITE);
                frame.fill(&Path::circle(p(17.8, 11.2), 3.2 * s), Color::WHITE);
                let base = Path::rounded_rectangle(
                    p(6.2, 10.2),
                    Size::new(14.2 * s, 4.4 * s),
                    (2.2 * s).into(),
                );
                frame.fill(&base, Color::WHITE);
                let bolt = Path::new(|b| {
                    b.move_to(p(13.2, 14.6));
                    b.line_to(p(10.0, 18.4));
                    b.line_to(p(13.0, 18.4));
                    b.line_to(p(11.4, 22.0));
                    b.line_to(p(15.6, 17.4));
                    b.line_to(p(12.6, 17.4));
                    b.close();
                });
                frame.fill(&bolt, Color::from_rgb8(255, 214, 10));
            }
            IconKind::Sunrise => {
                let gold = Color::from_rgb8(255, 214, 10);
                let semi = Path::new(|b| {
                    b.arc(canvas::path::Arc {
                        center: p(12.0, 15.5),
                        radius: 4.8 * s,
                        start_angle: iced::Radians(PI),
                        end_angle: iced::Radians(PI * 2.0),
                    });
                    b.close();
                });
                frame.fill(&semi, gold);
                frame.stroke(&Path::line(p(3.5, 16.0), p(20.5, 16.0)), stroke());
                let up = Path::new(|b| {
                    b.move_to(p(9.2, 7.6));
                    b.line_to(p(12.0, 4.6));
                    b.line_to(p(14.8, 7.6));
                });
                frame.stroke(&up, thin_stroke());
            }
            IconKind::Sunset => {
                let amber = Color::from_rgb8(255, 159, 10);
                let semi = Path::new(|b| {
                    b.arc(canvas::path::Arc {
                        center: p(12.0, 15.5),
                        radius: 4.8 * s,
                        start_angle: iced::Radians(PI),
                        end_angle: iced::Radians(PI * 2.0),
                    });
                    b.close();
                });
                frame.fill(&semi, amber);
                frame.stroke(&Path::line(p(3.5, 16.0), p(20.5, 16.0)), stroke());
                let down = Path::new(|b| {
                    b.move_to(p(9.2, 5.2));
                    b.line_to(p(12.0, 8.2));
                    b.line_to(p(14.8, 5.2));
                });
                frame.stroke(&down, thin_stroke());
            }
            IconKind::Calendar => {
                let box_rect = Path::rounded_rectangle(
                    p(3.8, 5.2),
                    Size::new(16.4 * s, 15.0 * s),
                    (2.8 * s).into(),
                );
                frame.stroke(&box_rect, thin_stroke());
                frame.stroke(&Path::line(p(3.8, 10.0), p(20.2, 10.0)), thin_stroke());
                frame.stroke(&Path::line(p(8.2, 3.4), p(8.2, 6.8)), stroke());
                frame.stroke(&Path::line(p(15.8, 3.4), p(15.8, 6.8)), stroke());
            }
            IconKind::Eye => {
                let eye = Path::new(|b| {
                    b.move_to(p(2.8, 12.0));
                    b.bezier_curve_to(p(6.8, 6.2), p(17.2, 6.2), p(21.2, 12.0));
                    b.bezier_curve_to(p(17.2, 17.8), p(6.8, 17.8), p(2.8, 12.0));
                    b.close();
                });
                frame.stroke(&eye, thin_stroke());
                frame.fill(&Path::circle(p(12.0, 12.0), 2.8 * s), self.color);
            }
            IconKind::Gauge => {
                let arc = Path::new(|b| {
                    b.arc(canvas::path::Arc {
                        center: p(12.0, 13.5),
                        radius: 7.5 * s,
                        start_angle: iced::Radians(PI * 0.80),
                        end_angle: iced::Radians(PI * 2.20),
                    });
                });
                frame.stroke(&arc, stroke());
                frame.stroke(&Path::line(p(12.0, 13.5), p(16.2, 8.8)), stroke());
                frame.fill(&Path::circle(p(12.0, 13.5), 1.8 * s), self.color);
            }
            IconKind::LocationArrow => {
                // Apple SF Symbol `location.fill` upper-right navigation arrow
                let arrow = Path::new(|b| {
                    b.move_to(p(20.2, 3.8));
                    b.line_to(p(13.0, 20.4));
                    b.line_to(p(10.8, 13.2));
                    b.line_to(p(3.6, 11.0));
                    b.close();
                });
                frame.fill(&arrow, self.color);
            }
        }

        vec![frame.into_geometry()]
    }
}
