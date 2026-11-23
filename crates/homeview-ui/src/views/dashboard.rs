use chrono::Local;
use homeview_core::accounts::{SystemPreferences, TempUnit};
use homeview_core::models::{ClimateState, HvacMode, LightDevice, SonosState, TransportState};
use homeview_core::weather::{SolarEventKind, WeatherCondition, WeatherReport};
use iced::widget::{button, canvas, column, container, row, stack, text, Space};
use iced::{Alignment, Background, Color, Element, Length, Padding};

use crate::app::Message;
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::widgets::icon::{icon, weather_condition_icon, IconKind};
use crate::widgets::thermostat_dial::ThermostatDial;
use crate::widgets::weather_gauges::TempRangeBar;

/// Days shown in the Home Screen forecast list.
const HOME_FORECAST_DAYS: usize = 7;
/// Hours shown in the Home Screen hourly strip.
const HOME_HOURLY_SLOTS: usize = 6;

pub fn view<'a>(
    snapshot: &'a homeview_core::models::HomeStateSnapshot,
    prefs: &'a SystemPreferences,
    viewport: iced::Size,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let (lights, sonos, climate, weather) = (
        &snapshot.lights[..],
        &snapshot.sonos,
        &snapshot.climate,
        &snapshot.weather,
    );
    let center_split = row![
        weather_card(weather, prefs.temp_unit, access),
        climate_card(climate, prefs.temp_unit, viewport, access),
    ]
    .spacing(space::XL)
    .width(Length::Fill)
    .height(Length::Fill);

    column![
        top_header(lights, sonos, prefs.use_24h_time, access),
        center_split,
        bottom_dock(access),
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

/// Clock and date on the left, status pills on the right.
fn top_header<'a>(
    lights: &'a [LightDevice],
    sonos: &'a SonosState,
    use_24h_time: bool,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let now = Local::now();
    let time_str = if use_24h_time {
        now.format("%-H:%M").to_string()
    } else {
        now.format("%-I:%M").to_string()
    };
    let meridiem = (!use_24h_time).then(|| now.format("%p").to_string());
    let date_str = now.format("%A %-d %B").to_string();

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
                top: 0.0,
                right: 0.0,
                bottom: 10.0,
                left: 0.0,
            }),
        );
    }

    let heading = column![
        text("Home")
            .size(access.px(type_scale::HEADLINE))
            .font(theme::FONT_BOLD)
            .color(Color::WHITE),
        text(date_str)
            .size(access.px(type_scale::BODY))
            .font(theme::FONT_SEMIBOLD)
            .color(Color::from_rgba(1.0, 1.0, 1.0, 0.90)),
    ]
    .spacing(2);

    // Device data comes from the built-in simulator in this build; say so on the Home Screen.
    let preview_chip = container(
        text("Preview data")
            .size(access.px(type_scale::CAPTION))
            .font(theme::FONT_SEMIBOLD)
            .color(theme::TEXT_SECONDARY),
    )
    .padding([10.0, space::L])
    .style(theme::status_chip(access.high_contrast));

    let lights_on = lights.iter().filter(|l| l.on).count();

    let sonos_pill = button(
        row![
            icon(
                if sonos.transport == TransportState::Playing && !sonos.muted {
                    IconKind::SpeakerWave
                } else {
                    IconKind::SpeakerMute
                },
                18.0,
                Color::WHITE,
            ),
            text(if sonos.muted {
                format!("{} · Muted", sonos.track_title)
            } else {
                format!("{} · {}%", sonos.track_title, sonos.volume)
            })
            .size(access.px(type_scale::FOOTNOTE))
            .font(theme::FONT_SEMIBOLD),
        ]
        .spacing(space::S)
        .align_y(Alignment::Center),
    )
    .padding([space::M, 20.0])
    .style(theme::status_pill_button(access.high_contrast))
    .on_press(Message::OpenSonosModal);

    let lights_pill = button(
        row![
            icon(
                IconKind::Lightbulb,
                18.0,
                if lights_on > 0 {
                    Color::from_rgb8(255, 214, 10)
                } else {
                    theme::TEXT_SECONDARY
                },
            ),
            text(match lights_on {
                0 => "Lights Off".to_string(),
                1 => "1 Light On".to_string(),
                n => format!("{n} Lights On"),
            })
            .size(access.px(type_scale::FOOTNOTE))
            .font(theme::FONT_SEMIBOLD),
        ]
        .spacing(space::S)
        .align_y(Alignment::Center),
    )
    .padding([space::M, 20.0])
    .style(theme::status_pill_button(access.high_contrast))
    .on_press(Message::OpenLightsOverview);

    row![
        clock,
        heading,
        Space::with_width(Length::Fill),
        preview_chip,
        sonos_pill,
        lights_pill,
    ]
    .spacing(space::L)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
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

/// Left card: current conditions, the next hours and the week ahead. Tapping it anywhere opens
/// the full Weather screen.
fn weather_card<'a>(
    weather: &'a WeatherReport,
    unit: TempUnit,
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
            text(format!(
                "H:{}  L:{}",
                unit.whole(weather.high_c),
                unit.whole(weather.low_c)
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
            Some(SolarEventKind::Sunrise) => "Sunrise".to_string(),
            Some(SolarEventKind::Sunset) => "Sunset".to_string(),
            None => unit.whole(item.temp_c),
        };
        hourly = hourly.push(
            column![
                text(&item.label)
                    .size(access.px(type_scale::FOOTNOTE))
                    .font(theme::FONT_SEMIBOLD)
                    .color(secondary),
                glyph,
                text(value)
                    .size(access.px(18.0))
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
    for (idx, day) in weather.daily_10.iter().take(HOME_FORECAST_DAYS).enumerate() {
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
                        .width(Length::Fixed(access.px(76.0))),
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
                    canvas(TempRangeBar {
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

    let footer = row![
        text(if weather.live_from_network {
            format!("Weather · Open-Meteo · Updated {}", weather.updated_at)
        } else {
            "Weather · Offline sample".to_string()
        })
        .size(access.px(type_scale::CAPTION))
        .color(secondary),
        Space::with_width(Length::Fill),
        text("Full Forecast")
            .size(access.px(type_scale::FOOTNOTE))
            .font(theme::FONT_SEMIBOLD)
            .color(Color::WHITE),
        icon(IconKind::ChevronRight, 14.0, Color::WHITE),
    ]
    .spacing(space::XS)
    .align_y(Alignment::Center);

    button(
        column![hero, sky_divider(), hourly, sky_divider(), days, footer]
            .spacing(space::L)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .padding(space::XXL)
    .style(theme::weather_home_widget_button(
        weather.is_day,
        overcast,
        access.high_contrast,
    ))
    .on_press(Message::OpenWeatherApp)
    .into()
}

/// Right card: thermostat dial, indoor sensors and the heating mode.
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
        text("Climate")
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
            "Off".to_string()
        } else if heating {
            format!("Heating · {indoor}")
        } else {
            format!("At temperature · {indoor}")
        })
        .size(access.px(type_scale::BODY))
        .font(theme::FONT_SEMIBOLD)
        .color(theme::TEXT_SECONDARY),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);

    // The dial is sized from the window so it stays large at 1200p and still fits a shorter
    // one. 556 is everything else stacked in this column: screen padding, header, dock, card
    // padding, the card title, the sensor row and the mode bar.
    let target = climate
        .target_celsius
        .clamp(climate.min_celsius, climate.max_celsius);
    let current = climate.primary_indoor_celsius();
    let (min_c, max_c) = (climate.min_celsius, climate.max_celsius);
    let status_label = if is_off {
        "SYSTEM OFF"
    } else if heating {
        "HEATING TO"
    } else {
        "HOLDING AT"
    };
    let target_text = if is_off {
        "Off".to_string()
    } else {
        unit.format_degree_only(target)
    };
    let now_text = format!("Now {indoor}");

    let dial_area: Element<'a, Message> = {
        let stepper = 64.0;
        let gap = space::XL;
        let room_wide = viewport.width * 0.5 - 124.0 - 2.0 * (stepper + gap);
        let room_tall = viewport.height - 556.0;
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

        let dial_canvas = canvas(ThermostatDial::new(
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
            .on_press(Message::AdjustTargetTemp(delta))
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

    let sensor_card = |tint: Color, name: &'static str, detail: String, value: String| {
        container(
            row![
                column![
                    row![
                        icon(IconKind::Thermometer, 16.0, tint),
                        text(name)
                            .size(access.px(type_scale::FOOTNOTE))
                            .font(theme::FONT_SEMIBOLD)
                            .color(theme::TEXT_PRIMARY),
                    ]
                    .spacing(space::S)
                    .align_y(Alignment::Center),
                    text(detail)
                        .size(access.px(type_scale::CAPTION))
                        .color(theme::TEXT_SECONDARY),
                ]
                .spacing(space::XS)
                .width(Length::Fill),
                text(value)
                    .size(access.px(24.0))
                    .font(theme::FONT_SEMIBOLD)
                    .color(Color::WHITE),
            ]
            .align_y(Alignment::Center),
        )
        .padding([space::L, 20.0])
        .width(Length::FillPortion(1))
        .style(theme::elevated_subcard(access.high_contrast))
    };

    let humidity = |percent: Option<f32>| {
        percent
            .map(|h| format!("{h:.0}% humidity"))
            .unwrap_or_else(|| "Humidity unavailable".to_string())
    };
    let living_room = climate.external_sensors.iter().find(|s| !s.is_outdoor);

    let sensors = row![
        sensor_card(
            Color::from_rgb8(100, 210, 255),
            "Hallway",
            humidity(climate.pi_sensor.humidity_percent),
            unit.format_with_unit(climate.pi_sensor.temperature_c),
        ),
        sensor_card(
            theme::SYSTEM_GREEN,
            "Living Room",
            humidity(living_room.and_then(|s| s.humidity_percent)),
            living_room
                .map(|s| unit.format_with_unit(s.temperature_c))
                .unwrap_or_else(|| "—".to_string()),
        ),
    ]
    .spacing(space::L)
    .width(Length::Fill);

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

    container(
        column![header, dial_area, sensors, mode_bar]
            .spacing(space::L)
            .height(Length::Fill),
    )
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .padding(space::XXL)
    .style(theme::dark_matte_panel(access.high_contrast))
    .into()
}

/// The four app buttons: Spotify, Sonos, Eufy and Settings.
fn bottom_dock<'a>(access: UiAccessSettings) -> Element<'a, Message> {
    let dock_item = |bg: Color,
                     icon_kind: IconKind,
                     label: &'static str,
                     fg: Color,
                     msg: Message|
     -> Element<'a, Message> {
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
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
        )
        .width(Length::Fixed(access.px(156.0)))
        .height(Length::Fixed(64.0))
        .padding(0)
        .style(theme::dock_app_button(bg))
        .on_press(msg)
        .into()
    };

    let dock_row = row![
        dock_item(
            Color::from_rgb8(30, 215, 96),
            IconKind::SpotifyWaves,
            "Spotify",
            Color::from_rgb8(10, 18, 12),
            Message::OpenSpotifyDrawer,
        ),
        dock_item(
            Color::from_rgb8(58, 58, 62),
            IconKind::HomePod,
            "Sonos",
            Color::WHITE,
            Message::OpenSonosModal,
        ),
        dock_item(
            Color::from_rgb8(10, 132, 255),
            IconKind::Video,
            "Eufy",
            Color::WHITE,
            Message::OpenCameraFullscreen("all".to_string()),
        ),
        dock_item(
            Color::from_rgb8(99, 99, 102),
            IconKind::Gear,
            "Settings",
            Color::WHITE,
            Message::OpenSettings,
        ),
    ]
    .spacing(space::L)
    .align_y(Alignment::Center);

    container(
        container(dock_row)
            .padding([space::M, space::L])
            .style(theme::dock_frosted_pill(access.high_contrast)),
    )
    .width(Length::Fill)
    .center_x(Length::Fill)
    .into()
}
