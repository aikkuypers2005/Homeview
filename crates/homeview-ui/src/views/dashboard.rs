use chrono::Local;
use homeview_core::accounts::{SystemPreferences, TempUnit};
use homeview_core::models::{ClimateState, HvacMode, LightDevice, SonosState, TransportState};
use homeview_core::weather::{SolarEventKind, WeatherCondition, WeatherReport};
use iced::widget::{button, canvas, column, container, row, stack, text, Space};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding};

use crate::app::Message;
use crate::theme::{self, UiAccessSettings};
use crate::widgets::icon::{icon, weather_condition_icon, IconKind};
use crate::widgets::thermostat_dial::ThermostatDial;
use crate::widgets::weather_gauges::TempRangeBar;

pub fn view<'a>(
    lights: &'a [LightDevice],
    sonos: &'a SonosState,
    climate: &'a ClimateState,
    weather: &'a WeatherReport,
    prefs: &'a SystemPreferences,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let top_header = build_top_header(lights, sonos, prefs.use_24h_time, access);

    let center_split = row![
        build_apple_weather_widget_panel(weather, prefs.temp_unit, access),
        build_climate_control_panel(climate, prefs.temp_unit, access),
    ]
    .spacing(28)
    .width(Length::Fill)
    .height(Length::Fill);

    let bottom_dock = build_bottom_dock(access);

    column![top_header, center_split, bottom_dock]
        .spacing(22)
        .padding(Padding {
            top: 24.0,
            right: 48.0,
            bottom: 22.0,
            left: 48.0,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// Minimal Top Header: Apple Clock & Date on Left, Subtle Quick-Status Pills on Right.
fn build_top_header<'a>(
    lights: &'a [LightDevice],
    sonos: &'a SonosState,
    use_24h_time: bool,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let now = Local::now();
    let time_str = if use_24h_time {
        now.format("%-H:%M").to_string()
    } else {
        now.format("%-I:%M %p").to_string()
    };
    let date_str = now.format("%A %-d %B").to_string();

    let clock_col = row![
        text(time_str)
            .size(access.px(64.0))
            .font(theme::FONT_LIGHT)
            .line_height(0.95)
            .color(Color::WHITE),
        column![
            text("Home")
                .size(access.px(19.0))
                .font(theme::FONT_BOLD)
                .color(Color::WHITE),
            text(date_str)
                .size(access.px(16.0))
                .font(theme::FONT_SEMIBOLD)
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.90)),
        ]
        .spacing(2),
    ]
    .spacing(20)
    .align_y(Alignment::Center);

    let lights_on = lights.iter().filter(|l| l.on).count();
    let frosted_pill_style = move |_theme: &iced::Theme, status: button::Status| {
        let alpha = match status {
            button::Status::Hovered => 0.34,
            button::Status::Pressed => 0.42,
            _ => 0.24,
        };
        button::Style {
            background: Some(Background::Color(if access.high_contrast {
                Color::from_rgb8(28, 30, 38)
            } else {
                Color::from_rgba(0.10, 0.14, 0.22, alpha + 0.18)
            })),
            text_color: Color::WHITE,
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.26),
                width: 1.0,
                radius: 999.0.into(),
            },
            shadow: iced::Shadow::default(),
        }
    };

    let sonos_pill = button(
        row![
            icon(
                if sonos.transport == TransportState::Playing {
                    IconKind::SpeakerWave
                } else {
                    IconKind::SpeakerMute
                },
                17.0,
                Color::WHITE,
            ),
            text(if sonos.muted {
                format!("{} · Muted", sonos.track_title)
            } else {
                format!("{} · {}%", sonos.track_title, sonos.volume)
            })
            .size(access.px(14.0))
            .font(theme::FONT_SEMIBOLD),
        ]
        .spacing(9)
        .align_y(Alignment::Center),
    )
    .padding([11, 20])
    .style(frosted_pill_style)
    .on_press(Message::OpenSonosModal);

    let lights_pill = button(
        row![
            icon(
                IconKind::Lightbulb,
                18.0,
                if lights_on > 0 {
                    Color::from_rgb8(255, 214, 10)
                } else {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.75)
                },
            ),
            text(if lights_on > 0 {
                format!("{lights_on} Lights On")
            } else {
                "Lights Off".to_string()
            })
            .size(access.px(14.0))
            .font(theme::FONT_SEMIBOLD),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding([11, 20])
    .style(frosted_pill_style)
    .on_press(Message::OpenLightsOverview);

    // Device data comes from the built-in simulator in this build; say so on the Home Screen.
    let preview_chip = container(
        text("Preview data")
            .size(access.px(13.0))
            .font(theme::FONT_SEMIBOLD)
            .color(Color::from_rgba(1.0, 1.0, 1.0, 0.86)),
    )
    .padding([9, 14])
    .style(|_theme| container::Style {
        background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.30))),
        border: Border {
            radius: 999.0.into(),
            ..Border::default()
        },
        ..container::Style::default()
    });

    row![
        clock_col,
        Space::with_width(Length::Fill),
        preview_chip,
        sonos_pill,
        lights_pill,
    ]
    .spacing(14)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
}

/// Left Centerpiece Card: 1:1 Apple Weather Large Widget (Tap anywhere to open Fullscreen Weather App).
fn build_apple_weather_widget_panel<'a>(
    weather: &'a WeatherReport,
    unit: TempUnit,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let is_rainy = weather.condition.precip_intensity() > 0.0
        || matches!(weather.condition, WeatherCondition::Cloudy);

    let cur_str = unit.whole(weather.current_temp_c);
    let hi_str = unit.whole(weather.high_c);
    let lo_str = unit.whole(weather.low_c);

    // Top row: Location + Big Thin Temp on left, Condition Glyph + Condition + H/L on right
    let top_hero = row![
        column![
            row![
                text(&weather.location.name)
                    .size(access.px(26.0))
                    .font(theme::FONT_BOLD)
                    .color(Color::WHITE),
                icon(
                    IconKind::LocationArrow,
                    15.0,
                    Color::from_rgba(1.0, 1.0, 1.0, 0.92),
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            text(cur_str)
                .size(access.px(74.0))
                .font(theme::FONT_LIGHT)
                .line_height(0.94)
                .color(Color::WHITE),
        ]
        .spacing(2),
        Space::with_width(Length::Fill),
        column![
            weather_condition_icon(weather.condition, weather.is_day, 42.0),
            Space::with_height(Length::Fixed(6.0)),
            text(weather.condition.label(weather.is_day))
                .size(access.px(16.0))
                .font(theme::FONT_BOLD)
                .color(Color::WHITE),
            text(format!("H:{hi_str}  L:{lo_str}"))
                .size(access.px(15.0))
                .font(theme::FONT_SEMIBOLD)
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.90)),
        ]
        .spacing(2)
        .align_x(Alignment::End),
    ]
    .align_y(Alignment::Center);

    let sky_divider = || -> Element<'a, Message> {
        container(Space::new(Length::Fill, Length::Fixed(1.0)))
            .style(|_theme| container::Style {
                background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.18))),
                ..container::Style::default()
            })
            .into()
    };

    // Middle Row: 6-Hour Apple Weather Strip
    let mut hourly_strip = row![].spacing(8).width(Length::Fill);
    for item in weather.hourly.iter().take(6) {
        let mid: Element<'a, Message> = match item.solar_event {
            Some(SolarEventKind::Sunrise) => icon(IconKind::Sunrise, 26.0, Color::WHITE),
            Some(SolarEventKind::Sunset) => icon(IconKind::Sunset, 26.0, Color::WHITE),
            None => weather_condition_icon(item.condition, item.is_day, 26.0),
        };
        let bot = match item.solar_event {
            Some(SolarEventKind::Sunrise) => "Sunrise".to_string(),
            Some(SolarEventKind::Sunset) => "Sunset".to_string(),
            None => unit.whole(item.temp_c),
        };

        hourly_strip = hourly_strip.push(
            column![
                text(&item.label)
                    .size(access.px(13.0))
                    .font(theme::FONT_BOLD)
                    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.85)),
                mid,
                text(bot)
                    .size(access.px(16.0))
                    .font(theme::FONT_BOLD)
                    .color(Color::WHITE),
            ]
            .spacing(8)
            .width(Length::FillPortion(1))
            .align_x(Alignment::Center),
        );
    }

    // Bottom Section: 5-Day Forecast with Apple Temperature Range Gradient Bars
    let (overall_min, overall_max) = weather.ten_day_bounds();
    let mut days_col = column![].spacing(10).height(Length::Fill);
    for (idx, day) in weather.daily_10.iter().take(5).enumerate() {
        let range_bar = canvas(TempRangeBar {
            day_low_c: day.low_c,
            day_high_c: day.high_c,
            overall_min_c: overall_min,
            overall_max_c: overall_max,
            current_c: if idx == 0 {
                Some(weather.current_temp_c)
            } else {
                None
            },
        })
        .width(Length::Fill)
        .height(Length::Fixed(14.0));

        let rain_or_icon: Element<'a, Message> =
            if day.precip_prob_pct >= 30 && day.condition.precip_intensity() > 0.0 {
                row![
                    weather_condition_icon(day.condition, true, 22.0),
                    text(format!("{}%", day.precip_prob_pct))
                        .size(access.px(12.0))
                        .font(theme::FONT_BOLD)
                        .color(Color::from_rgb8(118, 214, 255)),
                ]
                .spacing(5)
                .align_y(Alignment::Center)
                .width(Length::Fixed(70.0))
                .into()
            } else {
                container(weather_condition_icon(day.condition, true, 23.0))
                    .width(Length::Fixed(70.0))
                    .into()
            };

        days_col = days_col.push(
            container(
                row![
                    text(&day.day_label)
                        .size(access.px(16.0))
                        .font(theme::FONT_BOLD)
                        .color(Color::WHITE)
                        .width(Length::Fixed(64.0)),
                    rain_or_icon,
                    text(unit.whole(day.low_c))
                        .size(access.px(16.0))
                        .font(theme::FONT_SEMIBOLD)
                        .color(Color::from_rgba(1.0, 1.0, 1.0, 0.72))
                        .width(Length::Fixed(40.0))
                        .align_x(Alignment::End),
                    range_bar,
                    text(unit.whole(day.high_c))
                        .size(access.px(16.0))
                        .font(theme::FONT_BOLD)
                        .color(Color::WHITE)
                        .width(Length::Fixed(40.0)),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .height(Length::FillPortion(1))
            .center_y(Length::FillPortion(1)),
        );
    }

    let footer_hint = row![
        text(if weather.live_from_network {
            format!("Weather · Open-Meteo · {}", weather.updated_at)
        } else {
            "Weather · Offline sample".to_string()
        })
        .size(access.px(12.0))
        .font(theme::FONT_SEMIBOLD)
        .color(Color::from_rgba(1.0, 1.0, 1.0, 0.72)),
        Space::with_width(Length::Fill),
        row![
            text("Open Full Forecast")
                .size(access.px(13.0))
                .font(theme::FONT_BOLD)
                .color(Color::WHITE),
            icon(IconKind::ChevronRight, 14.0, Color::WHITE),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    ]
    .align_y(Alignment::Center);

    button(
        column![
            top_hero,
            sky_divider(),
            hourly_strip,
            sky_divider(),
            days_col,
            footer_hint,
        ]
        .spacing(16)
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .padding(28)
    .style(theme::weather_home_widget_button(
        weather.is_day,
        is_rainy,
        access.high_contrast,
    ))
    .on_press(Message::OpenWeatherApp)
    .into()
}

/// Right Centerpiece Card: Apple Home Climate Control + Indoor Room Sensors (Pi DS18B20 & Living Room).
fn build_climate_control_panel<'a>(
    climate: &'a ClimateState,
    unit: TempUnit,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let heating = climate.is_actively_heating();
    let is_off = climate.mode == HvacMode::Off;
    let dial_accent = if is_off {
        Color::from_rgb8(98, 102, 114)
    } else if heating {
        theme::SYSTEM_ORANGE
    } else {
        theme::SYSTEM_GREEN
    };

    let status_label = if is_off {
        "SYSTEM OFF".to_string()
    } else if heating {
        "HEATING TO".to_string()
    } else {
        "HOLDING AT".to_string()
    };

    let indoor_fmt = unit.format_with_unit(climate.primary_indoor_celsius());

    let header = row![
        text("Climate")
            .size(access.px(21.0))
            .color(theme::PANEL_HEADER_GRAY),
        Space::with_width(Length::Fill),
        row![
            icon(
                if is_off {
                    IconKind::Power
                } else if heating {
                    IconKind::Flame
                } else {
                    IconKind::Leaf
                },
                17.0,
                dial_accent,
            ),
            text(if is_off {
                "Off".to_string()
            } else if heating {
                format!("Heating · {indoor_fmt}")
            } else {
                format!("Comfort · {indoor_fmt}")
            })
            .size(access.px(15.0))
            .font(theme::FONT_SEMIBOLD)
            .color(theme::TEXT_SECONDARY),
        ]
        .spacing(7)
        .align_y(Alignment::Center),
    ]
    .align_y(Alignment::Center);

    // Interactive 270° Apple Home Circular Thermostat Dial
    let dial_size = 280.0_f32;
    let dial_canvas = canvas(ThermostatDial::new(
        climate.target_c_or_default(),
        climate.primary_indoor_celsius(),
        climate.min_celsius,
        climate.max_celsius,
        dial_accent,
        is_off,
        Message::SetTargetTemp,
    ))
    .width(Length::Fixed(dial_size))
    .height(Length::Fixed(dial_size));

    let center_readout = container(
        column![
            text(status_label)
                .size(access.px(12.0))
                .font(theme::FONT_BOLD)
                .color(dial_accent),
            text(if is_off {
                "Off".to_string()
            } else {
                unit.format_degree_only(climate.target_celsius)
            })
            .size(access.px(56.0))
            .font(theme::FONT_BOLD)
            .line_height(1.0)
            .color(Color::WHITE),
            text(format!("Now {indoor_fmt}"))
                .size(access.px(14.0))
                .color(theme::TEXT_SECONDARY),
        ]
        .spacing(4)
        .align_x(Alignment::Center),
    )
    .width(Length::Fixed(dial_size))
    .height(Length::Fixed(dial_size))
    .center_x(Length::Fixed(dial_size))
    .center_y(Length::Fixed(dial_size));

    let dial_stack = stack![dial_canvas, center_readout];

    let plus_fg = if heating && !is_off {
        Color::from_rgb(0.08, 0.05, 0.0)
    } else {
        theme::TEXT_PRIMARY
    };

    let dial_with_steppers = row![
        Space::with_width(Length::Fill),
        button(
            container(icon(IconKind::Minus, 22.0, theme::TEXT_PRIMARY))
                .width(Length::Fixed(30.0))
                .height(Length::Fixed(30.0))
                .center_x(Length::Fixed(30.0))
                .center_y(Length::Fixed(30.0))
        )
        .padding(15)
        .style(theme::circular_ghost_button)
        .on_press(Message::AdjustTargetTemp(-0.5)),
        dial_stack,
        button(
            container(icon(IconKind::Plus, 22.0, plus_fg))
                .width(Length::Fixed(30.0))
                .height(Length::Fixed(30.0))
                .center_x(Length::Fixed(30.0))
                .center_y(Length::Fixed(30.0))
        )
        .padding(15)
        .style(theme::action_button(
            heating && !is_off,
            if heating {
                theme::SYSTEM_ORANGE
            } else {
                theme::SYSTEM_WHITE
            },
        ))
        .on_press(Message::AdjustTargetTemp(0.5)),
        Space::with_width(Length::Fill),
    ]
    .spacing(24)
    .align_y(Alignment::Center);

    // Indoor Room Temperature Sensors (Raspberry Pi DS18B20 + Living Room External Zone)
    let pi_humidity = climate
        .pi_sensor
        .humidity_percent
        .map(|h| format!("{h:.0}% Humidity"))
        .unwrap_or_else(|| "1-Wire Sensor".to_string());

    let pi_sensor_card = container(
        row![
            column![
                row![
                    icon(IconKind::Thermometer, 15.0, Color::from_rgb8(90, 200, 250)),
                    text("Hallway · Pi Sensor")
                        .size(access.px(13.0))
                        .font(theme::FONT_SEMIBOLD)
                        .color(theme::TEXT_SECONDARY),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                text(pi_humidity)
                    .size(access.px(12.0))
                    .color(theme::TEXT_TERTIARY),
            ]
            .spacing(3)
            .width(Length::Fill),
            text(unit.format_with_unit(climate.pi_sensor.temperature_c))
                .size(access.px(24.0))
                .font(theme::FONT_BOLD)
                .color(Color::WHITE),
        ]
        .align_y(Alignment::Center),
    )
    .padding([14, 18])
    .width(Length::FillPortion(1))
    .style(theme::elevated_subcard(access.high_contrast));

    let ext_indoor = climate.external_sensors.iter().find(|s| !s.is_outdoor);
    let ext_temp_str = ext_indoor
        .map(|s| unit.format_with_unit(s.temperature_c))
        .unwrap_or_else(|| "—".to_string());
    let ext_hum_str = ext_indoor
        .and_then(|s| s.humidity_percent)
        .map(|h| format!("{h:.0}% · External API"))
        .unwrap_or_else(|| "External API".to_string());

    let ext_sensor_card = container(
        row![
            column![
                row![
                    icon(IconKind::Thermometer, 15.0, theme::SYSTEM_GREEN),
                    text("Living Room · Zone")
                        .size(access.px(13.0))
                        .font(theme::FONT_SEMIBOLD)
                        .color(theme::TEXT_SECONDARY),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                text(ext_hum_str)
                    .size(access.px(12.0))
                    .color(theme::TEXT_TERTIARY),
            ]
            .spacing(3)
            .width(Length::Fill),
            text(ext_temp_str)
                .size(access.px(24.0))
                .font(theme::FONT_BOLD)
                .color(Color::WHITE),
        ]
        .align_y(Alignment::Center),
    )
    .padding([14, 18])
    .width(Length::FillPortion(1))
    .style(theme::elevated_subcard(access.high_contrast));

    let indoor_sensors_row = row![pi_sensor_card, ext_sensor_card]
        .spacing(14)
        .width(Length::Fill);

    // Apple 4-Segment HVAC Mode Selector (`Heat | Auto | Eco | Off`)
    let mode_icon = |m: HvacMode| match m {
        HvacMode::Heat => IconKind::Flame,
        HvacMode::Auto => IconKind::Sparkles,
        HvacMode::Eco => IconKind::Leaf,
        HvacMode::Off => IconKind::Power,
    };

    let mut mode_segments = row![].spacing(6);
    for mode in HvacMode::ALL {
        let active = climate.mode == mode;
        let fg = if active {
            Color::WHITE
        } else {
            theme::TEXT_SECONDARY
        };
        mode_segments = mode_segments.push(
            button(
                container(
                    row![
                        icon(mode_icon(mode), 17.0, fg),
                        text(mode.label()).size(access.px(16.0)).font(if active {
                            theme::FONT_SEMIBOLD
                        } else {
                            iced::Font::DEFAULT
                        }),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .center_x(Length::Fill),
            )
            .width(Length::FillPortion(1))
            .padding([13, 12])
            .style(theme::segment_button(active))
            .on_press(Message::SetHvacMode(mode)),
        );
    }

    let mode_bar = container(mode_segments)
        .padding(5)
        .width(Length::Fill)
        .style(theme::segmented_track(access.high_contrast));

    container(
        column![
            header,
            Space::with_height(Length::Fill),
            dial_with_steppers,
            Space::with_height(Length::Fill),
            indoor_sensors_row,
            mode_bar,
        ]
        .spacing(16)
        .height(Length::Fill),
    )
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .padding(28)
    .style(theme::dark_matte_panel(access.high_contrast))
    .into()
}

trait TargetHelper {
    fn target_c_or_default(&self) -> f32;
}

impl TargetHelper for ClimateState {
    fn target_c_or_default(&self) -> f32 {
        self.target_celsius
            .clamp(self.min_celsius, self.max_celsius)
    }
}

/// Bottom Centered Floating Frosted Dock — Strictly the 4 Requested Buttons:
/// `Spotify`, `Sonos`, `Eufy`, and `Settings`.
fn build_bottom_dock<'a>(access: UiAccessSettings) -> Element<'a, Message> {
    let dock_item = |bg: Color,
                     icon_el: Element<'a, Message>,
                     label: &'static str,
                     text_col: Color,
                     msg: Message|
     -> Element<'a, Message> {
        button(
            container(
                row![
                    icon_el,
                    text(label)
                        .size(access.px(16.0))
                        .font(theme::FONT_BOLD)
                        .color(text_col),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
        )
        .width(Length::Fixed(152.0))
        .height(Length::Fixed(62.0))
        .padding(0)
        .style(theme::dock_app_button(bg))
        .on_press(msg)
        .into()
    };

    let dock_row = row![
        dock_item(
            Color::from_rgb8(30, 215, 96),
            icon(IconKind::SpotifyWaves, 28.0, Color::from_rgb8(10, 18, 12)),
            "Spotify",
            Color::from_rgb8(10, 18, 12),
            Message::OpenSpotifyDrawer,
        ),
        dock_item(
            Color::from_rgb8(32, 32, 36),
            icon(IconKind::HomePod, 26.0, Color::WHITE),
            "Sonos",
            Color::WHITE,
            Message::OpenSonosModal,
        ),
        dock_item(
            Color::from_rgb8(10, 132, 255),
            icon(IconKind::Video, 26.0, Color::WHITE),
            "Eufy",
            Color::WHITE,
            Message::OpenCameraFullscreen("all".to_string()),
        ),
        dock_item(
            Color::from_rgb8(118, 118, 128),
            icon(IconKind::Gear, 26.0, Color::WHITE),
            "Settings",
            Color::WHITE,
            Message::OpenSettings,
        ),
    ]
    .spacing(16)
    .align_y(Alignment::Center);

    container(
        container(dock_row)
            .padding([12, 18])
            .style(theme::dock_frosted_pill(access.high_contrast)),
    )
    .width(Length::Fill)
    .center_x(Length::Fill)
    .into()
}
