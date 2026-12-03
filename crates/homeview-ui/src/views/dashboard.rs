use chrono::NaiveDateTime;
use homeview_core::accounts::{SystemPreferences, TempUnit};
use homeview_core::config::room_sensor_label;
use homeview_core::models::{
    AudioSourceKind, ClimateState, HomeStateSnapshot, HvacMode, LightDevice, SonosState,
    TransportState,
};
use homeview_core::weather::{SolarEventKind, WeatherCondition, WeatherReport};
use homeview_i18n::{date, tr, trf, trn, DatePattern};
use iced::widget::canvas::{self, Path, Stroke};
use iced::widget::{button, column, container, row, stack, text, Canvas, Space};
use iced::{mouse, Alignment, Background, Color, Element, Length, Padding, Point, Rectangle};
use iced::{Renderer, Theme};

use crate::app::Message;
use crate::compositor::material::material;
use crate::motion::source::source_named;
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::views::settings_screen::SettingsPane;
use crate::widgets::icon::{icon, weather_condition_icon, IconKind};
use crate::widgets::motion::pressable;
use crate::widgets::spinner::spinner;
use crate::widgets::thermostat_dial::ThermostatDial;
use crate::widgets::weather_gauges::TempRangeBar;

/// Below this window height the Home Screen forecast shows two days instead of three.
const ROOMY_HEIGHT: f32 = 1150.0;
/// Hours shown in the Home Screen hourly strip.
const HOME_HOURLY_SLOTS: usize = 6;
/// Names the Dock's blurred surface among the materials on screen.
const DOCK_MATERIAL: u64 = 0xD0C4;
/// Longest track title shown in the header pill before it is cut short.
const PILL_TITLE_CHARS: usize = 26;

/// Whether there is a forecast to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeatherAvailability {
    /// The first forecast has not arrived yet.
    Loading,
    /// The weather service could not be reached.
    Unavailable,
    Ready,
}

/// `now` is the local time the header clock shows: the real time, or the fixed moment of a
/// scripted picture run.
#[allow(clippy::too_many_arguments)]
pub fn view<'a>(
    snapshot: &'a HomeStateSnapshot,
    prefs: &'a SystemPreferences,
    viewport: iced::Size,
    weather_state: WeatherAvailability,
    demo: bool,
    update_waiting: bool,
    now: NaiveDateTime,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let weather = &snapshot.weather;
    let climate = &snapshot.climate;
    let outside = (weather_state == WeatherAvailability::Ready).then_some(weather);

    // The left half is shared, as widgets are on an iPad: the forecast above, the lights
    // below, each half the height.
    let forecast_days = if viewport.height >= ROOMY_HEIGHT {
        3
    } else {
        2
    };
    let forecast = match weather_state {
        WeatherAvailability::Ready => weather_card(weather, prefs.temp_unit, forecast_days, access),
        other => weather_placeholder_card(other, access),
    };
    let left = column![
        forecast,
        crate::views::lights_overview_modal::home_card(&snapshot.lights, access),
    ]
    .spacing(space::XL)
    .width(Length::FillPortion(1))
    .height(Length::Fill);
    let right = if climate.thermostat_available {
        climate_card(climate, prefs.temp_unit, viewport, access)
    } else {
        room_card(climate, outside, prefs.temp_unit, access)
    };

    column![
        top_header(
            &snapshot.lights,
            &snapshot.sonos,
            prefs.use_24h_time,
            demo,
            now,
            access
        ),
        row![left, right]
            .spacing(space::XL)
            .width(Length::Fill)
            .height(Length::Fill),
        bottom_dock(update_waiting, access),
    ]
    .spacing(space::XL)
    .padding(Padding {
        top: space::XL,
        right: 48.0,
        bottom: space::XL,
        left: 48.0,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// Cuts `text` to at most `max_chars`, ending in an ellipsis when something was removed.
fn shortened(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let kept: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// What the now-playing pill says, or `None` when no player is reachable.
fn now_playing_label(sonos: &SonosState) -> Option<String> {
    if !sonos.online {
        return None;
    }
    let what = if sonos.has_track() {
        shortened(&sonos.track_title, PILL_TITLE_CHARS)
    } else if sonos.source == AudioSourceKind::TvArc && sonos.transport == TransportState::Playing {
        tr("TV").to_string()
    } else {
        return Some(tr("Not Playing").to_string());
    };
    Some(if sonos.muted {
        trf!("{what} · Muted", what = what)
    } else {
        format!("{what} · {}%", sonos.volume)
    })
}

/// Clock and date on the left, status pills on the right.
fn top_header<'a>(
    lights: &'a [LightDevice],
    sonos: &'a SonosState,
    use_24h_time: bool,
    demo: bool,
    now: NaiveDateTime,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let time_str = if use_24h_time {
        now.format("%-H:%M").to_string()
    } else {
        now.format("%-I:%M").to_string()
    };
    let meridiem = (!use_24h_time).then(|| now.format("%p").to_string());
    let date_str = date(DatePattern::WeekdayDayMonth, now);

    let mut clock = row![text(time_str)
        .size(access.px(64.0))
        .font(theme::FONT_LIGHT)
        .line_height(1.0)
        .color(Color::WHITE)]
    .spacing(space::S)
    .align_y(Alignment::End);
    if let Some(meridiem) = meridiem {
        clock = clock.push(
            container(
                text(meridiem)
                    .size(access.px(type_scale::HEADLINE))
                    .font(theme::FONT_SEMIBOLD)
                    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.90)),
            )
            .padding(Padding {
                bottom: 10.0,
                ..Padding::ZERO
            }),
        );
    }

    let heading = column![
        text(tr("Home"))
            .size(access.px(type_scale::HEADLINE))
            .font(theme::FONT_BOLD)
            .color(Color::WHITE),
        text(date_str)
            .size(access.px(type_scale::BODY))
            .font(theme::FONT_SEMIBOLD)
            .color(Color::from_rgba(1.0, 1.0, 1.0, 0.90)),
    ]
    .spacing(2);

    let mut bar = row![clock, heading, Space::with_width(Length::Fill)]
        .spacing(space::L)
        .align_y(Alignment::Center)
        .width(Length::Fill);

    if demo {
        bar = bar.push(
            container(
                text(tr("Sample Home"))
                    .size(access.px(type_scale::CAPTION))
                    .font(theme::FONT_SEMIBOLD)
                    .color(theme::TEXT_SECONDARY),
            )
            .padding([10.0, space::L])
            .style(theme::status_chip(access.high_contrast)),
        );
    }

    // Each pill opens a card, which grows out of the pill.
    let pill = |name, glyph: IconKind, tint: Color, label: String, message: Message| {
        source_named(
            name,
            pressable(
                button(
                    row![
                        icon(glyph, 18.0, tint),
                        text(label)
                            .size(access.px(type_scale::FOOTNOTE))
                            .font(theme::FONT_SEMIBOLD),
                    ]
                    .spacing(space::S)
                    .align_y(Alignment::Center),
                )
                .padding([space::M, 20.0])
                .style(theme::status_pill_button(access.high_contrast))
                .on_press(message),
                !access.reduce_motion,
            ),
        )
    };

    if let Some(label) = now_playing_label(sonos) {
        let audible = sonos.transport == TransportState::Playing && !sonos.muted;
        bar = bar.push(pill(
            "pill_sonos",
            if audible {
                IconKind::SpeakerWave
            } else {
                IconKind::SpeakerMute
            },
            Color::WHITE,
            label,
            Message::OpenSonosModal,
        ));
    }

    if !lights.is_empty() {
        let lights_on = lights.iter().filter(|l| l.on).count();
        bar = bar.push(pill(
            "pill_lights",
            IconKind::Lightbulb,
            if lights_on > 0 {
                Color::from_rgb8(255, 214, 10)
            } else {
                theme::TEXT_SECONDARY
            },
            match lights_on {
                0 => tr("Lights Off").to_string(),
                n => trn!(n, "{n} Light On", "{n} Lights On"),
            },
            Message::OpenLightsOverview,
        ));
    }

    bar.into()
}

fn sky_divider<'a>() -> Element<'a, Message> {
    container(Space::new(Length::Fill, Length::Fixed(1.0)))
        .style(|_theme| container::Style {
            background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.20))),
            ..container::Style::default()
        })
        .into()
}

fn is_wet(condition: WeatherCondition) -> bool {
    condition.precip_intensity() > 0.0
}

/// The left card while there is no forecast: waiting for the first one, or the service
/// cannot be reached.
fn weather_placeholder_card<'a>(
    state: WeatherAvailability,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let secondary = Color::from_rgba(1.0, 1.0, 1.0, 0.82);
    let content: Element<'a, Message> = if state == WeatherAvailability::Loading {
        column![
            spinner(36.0, Color::WHITE, !access.reduce_motion),
            text(tr("Getting the Forecast"))
                .size(access.px(type_scale::HEADLINE))
                .font(theme::FONT_SEMIBOLD)
                .color(Color::WHITE),
        ]
        .spacing(space::L)
        .align_x(Alignment::Center)
        .into()
    } else {
        column![
            icon(IconKind::WeatherCloudy, 64.0, secondary),
            text(tr("Weather Unavailable"))
                .size(access.px(type_scale::TITLE - 4.0))
                .font(theme::FONT_BOLD)
                .color(Color::WHITE),
            container(
                text(tr(
                    "The weather service could not be reached. Homeview tries again every half minute and shows the forecast as soon as it answers."
                ))
                .size(access.px(type_scale::BODY))
                .color(secondary)
                .width(Length::Fill)
                .align_x(Alignment::Center),
            )
            .max_width(440),
        ]
        .spacing(space::L)
        .align_x(Alignment::Center)
        .into()
    };

    container(content)
        .width(Length::FillPortion(1))
        .height(Length::Fill)
        .center_x(Length::FillPortion(1))
        .center_y(Length::Fill)
        .padding(space::XXL)
        .style(move |theme| {
            let button = theme::weather_home_widget_button(true, true, access.high_contrast)(
                theme,
                button::Status::Active,
            );
            container::Style {
                background: button.background,
                border: button.border,
                shadow: button.shadow,
                text_color: Some(Color::WHITE),
            }
        })
        .into()
}

/// Left card: current conditions, the next hours and the week ahead. Tapping it anywhere opens
/// the full Weather screen.
fn weather_card<'a>(
    weather: &'a WeatherReport,
    unit: TempUnit,
    forecast_days: usize,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let overcast = is_wet(weather.condition)
        || matches!(
            weather.condition,
            WeatherCondition::Cloudy | WeatherCondition::Fog
        );
    let secondary = Color::from_rgba(1.0, 1.0, 1.0, 0.82);

    let hero = row![
        column![
            row![
                text(&weather.location.name)
                    .size(access.px(type_scale::TITLE))
                    .font(theme::FONT_SEMIBOLD)
                    .color(Color::WHITE),
                icon(IconKind::LocationArrow, 16.0, secondary),
            ]
            .spacing(space::S)
            .align_y(Alignment::Center),
            text(unit.whole(weather.current_temp_c))
                .size(access.px(96.0))
                .font(theme::FONT_LIGHT)
                .line_height(1.0)
                .color(Color::WHITE),
        ]
        .spacing(space::XS),
        Space::with_width(Length::Fill),
        column![
            weather_condition_icon(weather.condition, weather.is_day, 52.0),
            text(weather.condition.label(weather.is_day))
                .size(access.px(type_scale::HEADLINE))
                .font(theme::FONT_SEMIBOLD)
                .color(Color::WHITE),
            text(trf!(
                "H:{high}  L:{low}",
                high = unit.whole(weather.high_c),
                low = unit.whole(weather.low_c)
            ))
            .size(access.px(type_scale::BODY))
            .font(theme::FONT_SEMIBOLD)
            .color(secondary),
        ]
        .spacing(space::XS)
        .align_x(Alignment::End),
    ]
    .align_y(Alignment::Center);

    let mut hourly = row![].width(Length::Fill);
    for item in weather.hourly.iter().take(HOME_HOURLY_SLOTS) {
        let glyph: Element<'a, Message> = match item.solar_event {
            Some(SolarEventKind::Sunrise) => icon(IconKind::Sunrise, 32.0, Color::WHITE),
            Some(SolarEventKind::Sunset) => icon(IconKind::Sunset, 32.0, Color::WHITE),
            None => weather_condition_icon(item.condition, item.is_day, 32.0),
        };
        let value = match item.solar_event {
            Some(SolarEventKind::Sunrise) => tr("Sunrise").to_string(),
            Some(SolarEventKind::Sunset) => tr("Sunset").to_string(),
            None => unit.whole(item.temp_c),
        };
        let value_size = if item.solar_event.is_some() {
            access.px(14.0).min(17.5)
        } else {
            access.px(18.0)
        };
        hourly = hourly.push(
            column![
                text(&item.label)
                    .size(access.px(type_scale::FOOTNOTE))
                    .font(theme::FONT_SEMIBOLD)
                    .color(secondary),
                glyph,
                text(value)
                    .size(value_size)
                    .font(theme::FONT_SEMIBOLD)
                    .color(Color::WHITE),
            ]
            .spacing(space::S)
            .width(Length::FillPortion(1))
            .align_x(Alignment::Center),
        );
    }

    let (range_min, range_max) = weather.ten_day_bounds();
    let mut days = column![].height(Length::Fill);
    for (idx, day) in weather.daily_10.iter().take(forecast_days).enumerate() {
        let chance: Element<'a, Message> = if day.precip_prob_pct >= 30 && is_wet(day.condition) {
            text(format!("{}%", day.precip_prob_pct))
                .size(access.px(type_scale::CAPTION))
                .font(theme::FONT_SEMIBOLD)
                .color(Color::from_rgb8(130, 220, 255))
                .into()
        } else {
            Space::new(Length::Shrink, Length::Shrink).into()
        };

        if idx > 0 {
            days = days.push(sky_divider());
        }
        days = days.push(
            container(
                row![
                    text(&day.day_label)
                        .size(access.px(18.0))
                        .font(theme::FONT_SEMIBOLD)
                        .color(Color::WHITE)
                        .width(Length::Fixed(access.px(94.0))),
                    row![weather_condition_icon(day.condition, true, 28.0), chance]
                        .spacing(space::S)
                        .align_y(Alignment::Center)
                        .width(Length::Fixed(access.px(88.0))),
                    text(unit.whole(day.low_c))
                        .size(access.px(18.0))
                        .font(theme::FONT_SEMIBOLD)
                        .color(secondary)
                        .width(Length::Fixed(access.px(52.0)))
                        .align_x(Alignment::End),
                    Canvas::new(TempRangeBar {
                        day_low_c: day.low_c,
                        day_high_c: day.high_c,
                        overall_min_c: range_min,
                        overall_max_c: range_max,
                        current_c: (idx == 0).then_some(weather.current_temp_c),
                    })
                    .width(Length::Fill)
                    .height(Length::Fixed(16.0)),
                    text(unit.whole(day.high_c))
                        .size(access.px(18.0))
                        .font(theme::FONT_SEMIBOLD)
                        .color(Color::WHITE)
                        .width(Length::Fixed(access.px(52.0)))
                        .align_x(Alignment::End),
                ]
                .spacing(space::L)
                .align_y(Alignment::Center),
            )
            .height(Length::FillPortion(1))
            .center_y(Length::FillPortion(1)),
        );
    }

    // The whole card opens the Weather app, where the full forecast and its source are.
    let card = button(
        column![hero, sky_divider(), hourly, sky_divider(), days]
            .spacing(space::M)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding([space::XL, space::XXL])
    .style(theme::weather_home_widget_button(
        weather.is_day,
        overcast,
        access.high_contrast,
    ))
    .on_press(Message::OpenWeatherApp);

    // The Weather app grows out of this card.
    container(source_named(
        "weather_card",
        pressable(card, !access.reduce_motion),
    ))
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .into()
}

/// The lowest and highest reading in `history`, widened so a flat line still has a band.
fn history_bounds(history: &[f32]) -> Option<(f32, f32)> {
    let low = history.iter().copied().fold(f32::INFINITY, f32::min);
    let high = history.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if !low.is_finite() || !high.is_finite() {
        return None;
    }
    if high - low < 1.0 {
        let middle = (high + low) / 2.0;
        Some((middle - 0.5, middle + 0.5))
    } else {
        Some((low, high))
    }
}

/// How the room compares with outside, in the owner's unit: "3° warmer than outside".
fn outside_comparison(room_c: f32, outside_c: f32, unit: TempUnit) -> String {
    // Compared with the outside temperature as it is shown (in whole degrees), so the sum on
    // screen adds up.
    let difference = (unit.convert(room_c) - unit.convert(outside_c).round()).round() as i32;
    match difference {
        0 => tr("The same as outside").to_string(),
        d if d > 0 => trf!("{degrees}° warmer than outside", degrees = d),
        d => trf!("{degrees}° cooler than outside", degrees = -d),
    }
}

/// The room temperature over the last day as a line with a soft fill under it.
#[derive(Clone, PartialEq)]
struct HistoryChart {
    points: Vec<f32>,
    low: f32,
    high: f32,
    color: Color,
}

impl<Message> canvas::Program<Message> for HistoryChart {
    type State = crate::widgets::cached::Cached<HistoryChart>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        vec![state.draw_by(
            renderer,
            bounds.size(),
            |stored| stored == self,
            || self.clone(),
            |frame| {
                if self.points.len() < 2 {
                    return;
                }
                let inset = 4.0;
                let width = bounds.width;
                let height = bounds.height - inset * 2.0;
                let span = (self.high - self.low).max(f32::EPSILON);
                let at = |index: usize, value: f32| {
                    let x = index as f32 / (self.points.len() - 1) as f32 * width;
                    let y = inset + (1.0 - (value - self.low) / span) * height;
                    Point::new(x, y)
                };

                let line = Path::new(|path| {
                    path.move_to(at(0, self.points[0]));
                    for (index, value) in self.points.iter().enumerate().skip(1) {
                        path.line_to(at(index, *value));
                    }
                });
                let area = Path::new(|path| {
                    path.move_to(Point::new(0.0, bounds.height));
                    for (index, value) in self.points.iter().enumerate() {
                        path.line_to(at(index, *value));
                    }
                    path.line_to(Point::new(width, bounds.height));
                    path.close();
                });
                frame.fill(
                    &area,
                    Color {
                        a: 0.14,
                        ..self.color
                    },
                );
                frame.stroke(
                    &line,
                    Stroke::default()
                        .with_width(3.0)
                        .with_line_cap(canvas::LineCap::Round)
                        .with_line_join(canvas::LineJoin::Round)
                        .with_color(self.color),
                );
                // The newest reading is marked with a dot.
                let last = at(self.points.len() - 1, self.points[self.points.len() - 1]);
                frame.fill(
                    &Path::circle(Point::new(last.x - 5.0, last.y), 5.0),
                    Color::WHITE,
                );
            },
        )]
    }
}

/// One fact in the strip along the bottom of the room card.
fn fact_tile<'a>(
    label: &'static str,
    value: String,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    container(
        column![
            text(label)
                .size(access.px(type_scale::CAPTION))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::TEXT_SECONDARY),
            text(value)
                .size(access.px(type_scale::TITLE - 4.0))
                .font(theme::FONT_SEMIBOLD)
                .color(Color::WHITE),
        ]
        .spacing(space::XS),
    )
    .padding([space::L, 20.0])
    .width(Length::FillPortion(1))
    .style(theme::elevated_subcard(access.high_contrast))
    .into()
}

/// Right card when there is no thermostat: the room temperature from the sensor on this
/// display, how it has moved over the day, and how it compares with outside.
fn room_card<'a>(
    climate: &'a ClimateState,
    outside: Option<&'a WeatherReport>,
    unit: TempUnit,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let sensor = &climate.pi_sensor;
    let cool_blue = Color::from_rgb8(100, 210, 255);

    let has_indoor_humidity = sensor.online && sensor.humidity_percent.is_some();
    let outside_humidity_label = if has_indoor_humidity {
        tr("OUTSIDE HUMIDITY")
    } else {
        tr("HUMIDITY")
    };
    let outside_tiles = outside.map(|weather| {
        row![
            fact_tile(tr("OUTSIDE"), unit.whole(weather.current_temp_c), access),
            fact_tile(tr("FEELS LIKE"), unit.whole(weather.feels_like_c), access),
            fact_tile(
                outside_humidity_label,
                format!("{}%", weather.humidity_pct),
                access,
            ),
        ]
        .spacing(space::L)
        .width(Length::Fill)
    });

    let mut content = column![].spacing(space::L).height(Length::Fill);

    if sensor.online {
        let header = row![
            text(room_sensor_label(&sensor.label))
                .size(access.px(type_scale::HEADLINE))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::TEXT_PRIMARY),
            Space::with_width(Length::Fill),
            icon(IconKind::Thermometer, 18.0, cool_blue),
            text(trf!("Updated {time}", time = sensor.updated_at))
                .size(access.px(type_scale::BODY))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::TEXT_SECONDARY),
        ]
        .spacing(space::S)
        .align_y(Alignment::Center);

        let mut reading = column![text(unit.format_with_unit(sensor.temperature_c))
            .size(access.px(132.0))
            .font(theme::FONT_LIGHT)
            .line_height(1.0)
            .color(Color::WHITE)]
        .spacing(space::S)
        .align_x(Alignment::Center);
        if let Some(humidity) = sensor.humidity_percent {
            reading = reading.push(
                row![
                    icon(IconKind::Droplet, 22.0, cool_blue),
                    text(trf!(
                        "{percent}% humidity",
                        percent = humidity.round() as i32
                    ))
                    .size(access.px(type_scale::TITLE))
                    .font(theme::FONT_SEMIBOLD)
                    .color(theme::TEXT_PRIMARY),
                ]
                .spacing(space::S)
                .align_y(Alignment::Center),
            );
        }
        if let Some(weather) = outside {
            reading = reading.push(
                text(outside_comparison(
                    sensor.temperature_c,
                    weather.current_temp_c,
                    unit,
                ))
                .size(access.px(type_scale::HEADLINE))
                .color(theme::TEXT_SECONDARY),
            );
        }

        let history: Element<'a, Message> = match history_bounds(&climate.history_24h) {
            Some((low, high)) if climate.history_24h.len() >= 3 => column![
                row![
                    text(tr("LAST 24 HOURS"))
                        .size(access.px(type_scale::CAPTION))
                        .font(theme::FONT_SEMIBOLD)
                        .color(theme::TEXT_SECONDARY),
                    Space::with_width(Length::Fill),
                    text(trf!(
                        "Low {low}  ·  High {high}",
                        low = unit.format_degree_only(
                            climate
                                .history_24h
                                .iter()
                                .copied()
                                .fold(f32::INFINITY, f32::min)
                        ),
                        high = unit.format_degree_only(
                            climate
                                .history_24h
                                .iter()
                                .copied()
                                .fold(f32::NEG_INFINITY, f32::max)
                        ),
                    ))
                    .size(access.px(type_scale::CAPTION))
                    .font(theme::FONT_SEMIBOLD)
                    .color(theme::TEXT_SECONDARY),
                ],
                Canvas::new(HistoryChart {
                    points: climate.history_24h.clone(),
                    low,
                    high,
                    color: cool_blue,
                })
                .width(Length::Fill)
                .height(Length::Fixed(120.0)),
            ]
            .spacing(space::M)
            .into(),
            _ => text(tr(
                "The temperature over the day is drawn here once a few readings are in.",
            ))
            .size(access.px(type_scale::FOOTNOTE))
            .color(theme::TEXT_TERTIARY)
            .into(),
        };

        content = content
            .push(header)
            .push(
                container(reading)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            )
            .push(history);
    } else {
        let header = text(tr("Room"))
            .size(access.px(type_scale::HEADLINE))
            .font(theme::FONT_SEMIBOLD)
            .color(theme::TEXT_PRIMARY);
        let missing = column![
            container(icon(IconKind::Thermometer, 40.0, cool_blue))
                .width(Length::Fixed(88.0))
                .height(Length::Fixed(88.0))
                .center_x(Length::Fixed(88.0))
                .center_y(Length::Fixed(88.0))
                .style(move |_theme| container::Style {
                    background: Some(Background::Color(Color {
                        a: 0.16,
                        ..cool_blue
                    })),
                    border: iced::Border {
                        radius: 44.0.into(),
                        ..iced::Border::default()
                    },
                    ..container::Style::default()
                }),
            text(tr("No Room Sensor"))
                .size(access.px(type_scale::TITLE - 4.0))
                .font(theme::FONT_BOLD)
                .color(theme::TEXT_PRIMARY),
            text(tr(
                "Connect a temperature sensor to this display\nand the room temperature appears here."
            ))
            .size(access.px(type_scale::BODY))
            .color(theme::TEXT_SECONDARY)
            .align_x(Alignment::Center),
            pressable(
                button(
                    text(tr("Climate Settings"))
                        .size(access.px(type_scale::BODY))
                        .font(theme::FONT_SEMIBOLD),
                )
                .padding([14.0, 28.0])
                .style(theme::action_button(false, theme::SYSTEM_WHITE))
                .on_press(Message::OpenSettingsPane(SettingsPane::ClimateSensors)),
                !access.reduce_motion,
            ),
        ]
        .spacing(space::L)
        .align_x(Alignment::Center);

        content = content.push(header).push(
            container(missing)
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill),
        );
    }

    if let Some(tiles) = outside_tiles {
        content = content.push(tiles);
    }

    container(content)
        .width(Length::FillPortion(1))
        .height(Length::Fill)
        .padding(space::XXL)
        .style(theme::dark_matte_panel(access.high_contrast))
        .into()
}

/// Right card when a thermostat is connected: the dial, the sensors and the heating mode.
fn climate_card<'a>(
    climate: &'a ClimateState,
    unit: TempUnit,
    viewport: iced::Size,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let heating = climate.is_actively_heating();
    let is_off = climate.mode == HvacMode::Off;
    let accent = if is_off {
        Color::from_rgb8(142, 142, 147)
    } else if heating {
        theme::SYSTEM_ORANGE
    } else {
        theme::SYSTEM_GREEN
    };
    let indoor = unit.format_with_unit(climate.primary_indoor_celsius());

    let header = row![
        text(tr("Climate"))
            .size(access.px(type_scale::HEADLINE))
            .font(theme::FONT_SEMIBOLD)
            .color(theme::TEXT_PRIMARY),
        Space::with_width(Length::Fill),
        icon(
            if is_off {
                IconKind::Power
            } else if heating {
                IconKind::Flame
            } else {
                IconKind::Leaf
            },
            18.0,
            accent,
        ),
        text(if is_off {
            tr("Off").to_string()
        } else if climate.api_pending_sync {
            tr("Sending…").to_string()
        } else if heating {
            trf!("Heating · {temp}", temp = indoor)
        } else {
            trf!("At temperature · {temp}", temp = indoor)
        })
        .size(access.px(type_scale::BODY))
        .font(theme::FONT_SEMIBOLD)
        .color(theme::TEXT_SECONDARY),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);

    let target = climate
        .target_celsius
        .clamp(climate.min_celsius, climate.max_celsius);
    let current = climate.primary_indoor_celsius();
    let (min_c, max_c) = (climate.min_celsius, climate.max_celsius);
    let status_label = if is_off {
        tr("SYSTEM OFF")
    } else if heating {
        tr("HEATING TO")
    } else {
        tr("HOLDING AT")
    };
    let target_text = if is_off {
        tr("Off").to_string()
    } else {
        unit.format_degree_only(target)
    };
    let now_text = trf!("Now {temp}", temp = indoor);

    // Sensors that are reporting: the one on this display first, then the thermostat's own.
    let mut readings: Vec<(String, String)> = Vec::new();
    if climate.pi_sensor.online {
        readings.push((
            room_sensor_label(&climate.pi_sensor.label).to_string(),
            unit.format_with_unit(climate.pi_sensor.temperature_c),
        ));
    }
    for sensor in climate
        .external_sensors
        .iter()
        .filter(|s| s.online && !s.is_outdoor)
    {
        readings.push((
            sensor.label.clone(),
            unit.format_with_unit(sensor.temperature_c),
        ));
    }
    readings.truncate(2);
    let sensor_row_height = if readings.is_empty() { 0.0 } else { 86.0 };

    // The dial is sized from the window so it stays large at 1200p and still fits a shorter
    // one. 470 is everything else stacked in this column apart from the sensor row: screen
    // padding, header, dock, card padding, the card title and the mode bar.
    let dial_area: Element<'a, Message> = {
        let stepper = 64.0;
        let gap = space::XL;
        let room_wide = viewport.width * 0.5 - 124.0 - 2.0 * (stepper + gap);
        let room_tall = viewport.height - 470.0 - sensor_row_height;
        let dial = room_wide.min(room_tall).clamp(160.0, 540.0);

        let readout = container(
            column![
                text(status_label)
                    .size(access.px(type_scale::FOOTNOTE))
                    .font(theme::FONT_BOLD)
                    .color(accent),
                text(target_text)
                    .size((dial * 0.20).max(40.0))
                    .font(theme::FONT_SEMIBOLD)
                    .line_height(1.05)
                    .color(Color::WHITE),
                text(now_text)
                    .size(access.px(type_scale::BODY))
                    .color(theme::TEXT_SECONDARY),
            ]
            .spacing(space::XS)
            .align_x(Alignment::Center),
        )
        .width(Length::Fixed(dial))
        .height(Length::Fixed(dial))
        .center_x(Length::Fixed(dial))
        .center_y(Length::Fixed(dial));

        let dial_canvas = Canvas::new(ThermostatDial::new(
            target,
            current,
            min_c,
            max_c,
            accent,
            is_off,
            Message::SetTargetTemp,
        ))
        .width(Length::Fixed(dial))
        .height(Length::Fixed(dial));

        let step_button = |kind: IconKind, delta: f32| {
            pressable(
                button(
                    container(icon(kind, 26.0, theme::TEXT_PRIMARY))
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .center_x(Length::Fill)
                        .center_y(Length::Fill),
                )
                .width(Length::Fixed(stepper))
                .height(Length::Fixed(stepper))
                .padding(0)
                .style(theme::circular_ghost_button)
                .on_press(Message::AdjustTargetTemp(delta)),
                !access.reduce_motion,
            )
        };

        container(
            row![
                step_button(IconKind::Minus, -0.5),
                stack![dial_canvas, readout],
                step_button(IconKind::Plus, 0.5),
            ]
            .spacing(gap)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into()
    };

    let mode_icon = |mode: HvacMode| match mode {
        HvacMode::Heat => IconKind::Flame,
        HvacMode::Auto => IconKind::Sparkles,
        HvacMode::Eco => IconKind::Leaf,
        HvacMode::Off => IconKind::Power,
    };
    let mut segments = row![].spacing(space::XS);
    for mode in HvacMode::ALL {
        let active = climate.mode == mode;
        let fg = if active {
            Color::WHITE
        } else {
            theme::TEXT_SECONDARY
        };
        segments = segments.push(
            button(
                container(
                    row![
                        icon(mode_icon(mode), 18.0, fg),
                        text(mode.label())
                            .size(access.px(type_scale::BODY))
                            .font(if active {
                                theme::FONT_SEMIBOLD
                            } else {
                                theme::FONT_REGULAR
                            }),
                    ]
                    .spacing(space::S)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .center_x(Length::Fill),
            )
            .width(Length::FillPortion(1))
            .padding([14.0, space::M])
            .style(theme::segment_button(active))
            .on_press(Message::SetHvacMode(mode)),
        );
    }
    let mode_bar = container(segments)
        .padding(space::XS)
        .width(Length::Fill)
        .style(theme::segmented_track(access.high_contrast));

    let mut content = column![header, dial_area]
        .spacing(space::L)
        .height(Length::Fill);
    if !readings.is_empty() {
        let mut sensors = row![].spacing(space::L).width(Length::Fill);
        for (label, value) in readings {
            sensors = sensors.push(
                container(
                    row![
                        icon(IconKind::Thermometer, 16.0, Color::from_rgb8(100, 210, 255)),
                        text(label)
                            .size(access.px(type_scale::FOOTNOTE))
                            .font(theme::FONT_SEMIBOLD)
                            .color(theme::TEXT_PRIMARY)
                            .width(Length::Fill),
                        text(value)
                            .size(access.px(24.0))
                            .font(theme::FONT_SEMIBOLD)
                            .color(Color::WHITE),
                    ]
                    .spacing(space::S)
                    .align_y(Alignment::Center),
                )
                .padding([space::L, 20.0])
                .width(Length::FillPortion(1))
                .style(theme::elevated_subcard(access.high_contrast)),
            );
        }
        content = content.push(sensors);
    }

    container(content.push(mode_bar))
        .width(Length::FillPortion(1))
        .height(Length::Fill)
        .padding(space::XXL)
        .style(theme::dark_matte_panel(access.high_contrast))
        .into()
}

/// The four app buttons: Spotify, Sonos, Eufy and Settings.
/// The red dot on the Settings button that says an update is waiting.
fn badge_dot<'a>() -> Element<'a, Message> {
    container(Space::new(Length::Fixed(10.0), Length::Fixed(10.0)))
        .style(|_theme| container::Style {
            background: Some(Background::Color(theme::SYSTEM_RED)),
            border: iced::Border {
                radius: 5.0.into(),
                ..iced::Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

fn bottom_dock<'a>(update_waiting: bool, access: UiAccessSettings) -> Element<'a, Message> {
    let dock_item = |name: &'static str,
                     bg: Color,
                     icon_kind: IconKind,
                     label: &'static str,
                     fg: Color,
                     has_badge: bool,
                     msg: Message|
     -> Element<'a, Message> {
        // What each button opens grows out of the button.
        source_named(
            name,
            pressable(
                button(
                    container(
                        row![
                            icon(icon_kind, 26.0, fg),
                            text(label)
                                .size(access.px(type_scale::BODY))
                                .font(theme::FONT_SEMIBOLD)
                                .color(fg),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center)
                        .push_maybe(has_badge.then(badge_dot)),
                    )
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
                )
                .width(Length::Fixed(access.px(176.0)))
                .height(Length::Fixed(64.0))
                .padding(0)
                .style(theme::dock_app_button(bg))
                .on_press(msg),
                !access.reduce_motion,
            ),
        )
    };

    let dock_row = row![
        dock_item(
            "dock_spotify",
            Color::from_rgb8(30, 215, 96),
            IconKind::SpotifyWaves,
            "Spotify",
            Color::from_rgb8(10, 18, 12),
            false,
            Message::OpenSpotifyDrawer,
        ),
        dock_item(
            "dock_sonos",
            Color::from_rgb8(58, 58, 62),
            IconKind::HomePod,
            "Sonos",
            Color::WHITE,
            false,
            Message::OpenSonosModal,
        ),
        dock_item(
            "dock_eufy",
            Color::from_rgb8(10, 132, 255),
            IconKind::Video,
            "Eufy",
            Color::WHITE,
            false,
            Message::OpenCameras,
        ),
        dock_item(
            "dock_settings",
            Color::from_rgb8(99, 99, 102),
            IconKind::Gear,
            tr("Settings"),
            Color::WHITE,
            update_waiting,
            Message::OpenSettings,
        ),
    ]
    .spacing(space::L)
    .align_y(Alignment::Center);

    container(material(
        DOCK_MATERIAL,
        theme::radius::PANEL,
        theme::SURFACE_ELEVATED,
        container(dock_row).padding([space::M, space::L]),
    ))
    .width(Length::Fill)
    .center_x(Length::Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_playing_pill_tells_the_truth_in_each_state() {
        let mut player = SonosState::idle();
        assert_eq!(now_playing_label(&player), None, "no speaker, no pill");

        player.online = true;
        player.volume = 40;
        assert_eq!(now_playing_label(&player).as_deref(), Some("Not Playing"));

        player.source = AudioSourceKind::TvArc;
        player.transport = TransportState::Playing;
        assert_eq!(now_playing_label(&player).as_deref(), Some("TV · 40%"));

        player.track_title = "A Very Long Song Title That Would Not Fit The Pill".into();
        let label = now_playing_label(&player).unwrap();
        assert!(label.ends_with("… · 40%"), "{label}");
        assert!(label.chars().count() <= PILL_TITLE_CHARS + 6, "{label}");

        player.track_title = "Breathe".into();
        player.muted = true;
        assert_eq!(
            now_playing_label(&player).as_deref(),
            Some("Breathe · Muted")
        );
    }

    #[test]
    fn room_is_compared_with_outside_in_the_chosen_unit() {
        assert_eq!(
            outside_comparison(20.4, 12.6, TempUnit::Celsius),
            "7° warmer than outside"
        );
        assert_eq!(
            outside_comparison(20.0, 25.0, TempUnit::Fahrenheit),
            "9° cooler than outside"
        );
        assert_eq!(
            outside_comparison(18.2, 18.4, TempUnit::Celsius),
            "The same as outside"
        );
    }

    #[test]
    fn history_band_is_never_flat() {
        assert_eq!(history_bounds(&[]), None);
        let (low, high) = history_bounds(&[20.0, 20.2]).unwrap();
        assert!((low - 19.6).abs() < 0.001 && (high - 20.6).abs() < 0.001);
        assert_eq!(history_bounds(&[18.0, 21.5, 19.0]), Some((18.0, 21.5)));
    }
}
