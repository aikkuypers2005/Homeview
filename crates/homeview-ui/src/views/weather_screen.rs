use homeview_core::accounts::TempUnit;
use homeview_core::weather::{
    compass_cardinal_label, uv_level_description, HourlyForecastItem, SavedLocation,
    SolarEventKind, WeatherCondition, WeatherReport,
};
use iced::widget::{
    button, canvas, column, container, row, shader, stack, text, text_input, Space,
};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding};

use crate::app::Message;
use crate::theme::{self, UiAccessSettings};
use crate::widgets::icon::{icon, weather_condition_icon, IconKind};
use crate::widgets::weather_gauges::{
    PressureDialGauge, SolarArcGauge, TempRangeBar, UvSpectrumBar, WindCompassGauge,
};
use crate::widgets::weather_sky::AppleWeatherSky;

pub fn view<'a>(
    report: &'a WeatherReport,
    unit: TempUnit,
    city_search_query: &'a str,
    search_results: &'a [SavedLocation],
    shader_time: f32,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let sky_backdrop: Element<'a, Message> = shader(AppleWeatherSky {
        time: shader_time,
        condition: report.condition,
        is_day: report.is_day,
        reduce_motion: access.reduce_motion,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into();

    let top_nav = build_top_nav_bar(report, unit, city_search_query, access);
    let hero = build_hero_header(report, unit, access);
    let hourly_card = build_hourly_forecast_card(report, unit, access);
    let bento_grid = build_ipad_bento_grid(report, unit, access);

    let main_layout = column![top_nav, hero, hourly_card, bento_grid]
        .spacing(16)
        .padding(Padding {
            top: 18.0,
            right: 40.0,
            bottom: 20.0,
            left: 40.0,
        })
        .width(Length::Fill)
        .height(Length::Fill);

    if !search_results.is_empty() && !city_search_query.trim().is_empty() {
        let dropdown = build_search_dropdown(search_results, access);
        stack![sky_backdrop, main_layout, dropdown]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    } else {
        stack![sky_backdrop, main_layout]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}

fn build_top_nav_bar<'a>(
    report: &'a WeatherReport,
    unit: TempUnit,
    city_search_query: &'a str,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let back_btn = button(
        row![
            icon(IconKind::ChevronLeft, 18.0, Color::WHITE),
            text("Home")
                .size(access.px(15.0))
                .font(theme::FONT_SEMIBOLD),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding([9, 16])
    .style(theme::weather_pill_button(false))
    .on_press(Message::CloseWeatherApp);

    let mut city_pills = row![].spacing(8).align_y(Alignment::Center);
    for loc in report.saved_locations.iter().take(5) {
        let selected = loc.name.eq_ignore_ascii_case(&report.location.name);
        city_pills = city_pills.push(
            button(text(&loc.name).size(access.px(14.0)).font(if selected {
                theme::FONT_BOLD
            } else {
                theme::FONT_SEMIBOLD
            }))
            .padding([8, 15])
            .style(theme::weather_pill_button(selected))
            .on_press(Message::SelectWeatherCity(loc.clone())),
        );
    }

    let search_box = text_input("Search any city…", city_search_query)
        .on_input(Message::WeatherCitySearchChanged)
        .padding([9, 16])
        .size(access.px(14.0))
        .width(Length::Fixed(240.0))
        .style(theme::weather_search_input);

    let next_unit = match unit {
        TempUnit::Celsius => TempUnit::Fahrenheit,
        TempUnit::Fahrenheit => TempUnit::Celsius,
    };
    let unit_btn = button(
        text(unit.symbol())
            .size(access.px(14.0))
            .font(theme::FONT_BOLD),
    )
    .padding([9, 14])
    .style(theme::weather_pill_button(false))
    .on_press(Message::SetTempUnit(next_unit));

    let status_badge = container(
        text(if report.live_from_network {
            format!("● Live · {}", report.updated_at)
        } else {
            format!("Simulated · {}", report.updated_at)
        })
        .size(access.px(12.0))
        .font(theme::FONT_SEMIBOLD)
        .color(Color::from_rgba(1.0, 1.0, 1.0, 0.82)),
    )
    .padding([8, 12]);

    row![
        back_btn,
        city_pills,
        Space::with_width(Length::Fill),
        status_badge,
        search_box,
        unit_btn,
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
}

fn build_search_dropdown<'a>(
    results: &'a [SavedLocation],
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut rows = column![].spacing(4);
    for loc in results.iter().take(5) {
        rows = rows.push(
            button(
                row![
                    column![
                        text(&loc.name)
                            .size(access.px(15.0))
                            .font(theme::FONT_BOLD)
                            .color(Color::WHITE),
                        text(&loc.region_or_country)
                            .size(access.px(12.0))
                            .color(Color::from_rgba(1.0, 1.0, 1.0, 0.72)),
                    ]
                    .spacing(1)
                    .width(Length::Fill),
                    icon(IconKind::ChevronRight, 14.0, Color::WHITE),
                ]
                .align_y(Alignment::Center),
            )
            .padding([10, 14])
            .width(Length::Fill)
            .style(theme::settings_table_row_button)
            .on_press(Message::SelectWeatherCity(loc.clone())),
        );
    }

    let card = container(rows)
        .width(Length::Fixed(310.0))
        .padding(8)
        .style(|_theme| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.06, 0.14, 0.28, 0.96))),
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.28),
                width: 1.0,
                radius: 16.0.into(),
            },
            shadow: iced::Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.45),
                offset: iced::Vector::new(0.0, 10.0),
                blur_radius: 24.0,
            },
            ..container::Style::default()
        });

    container(
        row![
            Space::with_width(Length::Fill),
            column![Space::with_height(Length::Fixed(62.0)), card],
        ]
        .padding(Padding {
            top: 0.0,
            right: 98.0,
            bottom: 0.0,
            left: 0.0,
        }),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn build_hero_header<'a>(
    report: &'a WeatherReport,
    unit: TempUnit,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let eyebrow = if report.location.is_current_location {
        "MY LOCATION".to_string()
    } else if report.location.region_or_country.is_empty() {
        "SAVED LOCATION".to_string()
    } else {
        report.location.region_or_country.to_uppercase()
    };

    let cur_str = format!("{:.0}°", unit.convert(report.current_temp_c));
    let hi_str = format!("{:.0}°", unit.convert(report.high_c));
    let lo_str = format!("{:.0}°", unit.convert(report.low_c));

    container(
        column![
            row![
                icon(
                    IconKind::LocationArrow,
                    12.0,
                    Color::from_rgba(1.0, 1.0, 1.0, 0.88),
                ),
                text(eyebrow)
                    .size(access.px(12.0))
                    .font(theme::FONT_BOLD)
                    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.86)),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
            text(&report.location.name)
                .size(access.px(34.0))
                .font(theme::FONT_SEMIBOLD)
                .line_height(1.05)
                .color(Color::WHITE),
            text(cur_str)
                .size(access.px(84.0))
                .font(theme::FONT_LIGHT)
                .line_height(0.92)
                .color(Color::WHITE),
            row![
                text(report.condition.label(report.is_day))
                    .size(access.px(18.0))
                    .font(theme::FONT_SEMIBOLD)
                    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.95)),
                text("·")
                    .size(access.px(18.0))
                    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.65)),
                text(format!("H:{hi_str}  L:{lo_str}"))
                    .size(access.px(18.0))
                    .font(theme::FONT_SEMIBOLD)
                    .color(Color::WHITE),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(2)
        .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .center_x(Length::Fill)
    .into()
}

fn build_hourly_forecast_card<'a>(
    report: &'a WeatherReport,
    unit: TempUnit,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut slots_row = row![].spacing(6).width(Length::Fill);

    for item in report.hourly.iter().take(13) {
        slots_row = slots_row.push(build_hourly_slot(item, unit, access));
    }

    container(
        column![
            text(&report.summary_line)
                .size(access.px(14.0))
                .font(theme::FONT_SEMIBOLD)
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.92)),
            weather_hairline(),
            slots_row,
        ]
        .spacing(11),
    )
    .padding([14, 22])
    .width(Length::Fill)
    .style(theme::weather_bento_card(
        report.is_day,
        access.high_contrast,
    ))
    .into()
}

fn build_hourly_slot<'a>(
    item: &'a HourlyForecastItem,
    unit: TempUnit,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let top_lbl = text(&item.label)
        .size(access.px(14.0))
        .font(if item.label == "Now" || item.solar_event.is_some() {
            theme::FONT_BOLD
        } else {
            theme::FONT_SEMIBOLD
        })
        .color(Color::WHITE);

    let mid_glyph: Element<'a, Message> = match item.solar_event {
        Some(SolarEventKind::Sunrise) => column![icon(IconKind::Sunrise, 28.0, Color::WHITE)]
            .height(Length::Fixed(42.0))
            .align_x(Alignment::Center)
            .into(),
        Some(SolarEventKind::Sunset) => column![icon(IconKind::Sunset, 28.0, Color::WHITE)]
            .height(Length::Fixed(42.0))
            .align_x(Alignment::Center)
            .into(),
        None => {
            if item.precip_prob_pct >= 20
                && matches!(
                    item.condition,
                    WeatherCondition::Drizzle
                        | WeatherCondition::Rain
                        | WeatherCondition::HeavyRain
                        | WeatherCondition::Thunderstorm
                )
            {
                column![
                    weather_condition_icon(item.condition, item.is_day, 25.0),
                    text(format!("{}%", item.precip_prob_pct))
                        .size(access.px(11.0))
                        .font(theme::FONT_BOLD)
                        .color(Color::from_rgb8(90, 200, 250)),
                ]
                .spacing(1)
                .height(Length::Fixed(42.0))
                .align_x(Alignment::Center)
                .into()
            } else {
                container(weather_condition_icon(item.condition, item.is_day, 28.0))
                    .height(Length::Fixed(42.0))
                    .center_y(Length::Fixed(42.0))
                    .into()
            }
        }
    };

    let bottom_lbl_str = match item.solar_event {
        Some(SolarEventKind::Sunrise) => "Sunrise".to_string(),
        Some(SolarEventKind::Sunset) => "Sunset".to_string(),
        None => format!("{:.0}°", unit.convert(item.temp_c)),
    };

    column![
        top_lbl,
        mid_glyph,
        text(bottom_lbl_str)
            .size(access.px(16.0))
            .font(theme::FONT_SEMIBOLD)
            .color(Color::WHITE),
    ]
    .spacing(5)
    .width(Length::FillPortion(1))
    .align_x(Alignment::Center)
    .into()
}

fn build_ipad_bento_grid<'a>(
    report: &'a WeatherReport,
    unit: TempUnit,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let ten_day_card = build_ten_day_card(report, unit, access);

    // Right Bento Grid: 3x2 Core Cards + Bottom 2 Wide Cards
    let uv_card = build_uv_card(report, access);
    let solar_card = build_solar_card(report, access);
    let wind_card = build_wind_card(report, access);

    let feels_card = build_feels_like_card(report, unit, access);
    let humidity_card = build_humidity_card(report, unit, access);
    let pressure_card = build_pressure_card(report, access);

    let precip_card = build_precipitation_card(report, access);
    let visibility_card = build_visibility_card(report, access);

    let right_matrix = column![
        row![uv_card, solar_card, wind_card]
            .spacing(16)
            .height(Length::FillPortion(5)),
        row![feels_card, humidity_card, pressure_card]
            .spacing(16)
            .height(Length::FillPortion(5)),
        row![precip_card, visibility_card]
            .spacing(16)
            .height(Length::FillPortion(3)),
    ]
    .spacing(16)
    .width(Length::FillPortion(7))
    .height(Length::Fill);

    row![ten_day_card, right_matrix]
        .spacing(16)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn build_ten_day_card<'a>(
    report: &'a WeatherReport,
    unit: TempUnit,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let header = bento_header(IconKind::Calendar, "10-DAY FORECAST", access);
    let (overall_min, overall_max) = report.ten_day_bounds();

    let mut rows_col = column![].spacing(0).height(Length::Fill);
    for (idx, day) in report.daily_10.iter().take(10).enumerate() {
        rows_col = rows_col.push(weather_hairline());

        let glyph_cell: Element<'a, Message> = if day.precip_prob_pct >= 25
            && matches!(
                day.condition,
                WeatherCondition::Drizzle
                    | WeatherCondition::Rain
                    | WeatherCondition::HeavyRain
                    | WeatherCondition::Thunderstorm
            ) {
            row![
                weather_condition_icon(day.condition, true, 24.0),
                text(format!("{}%", day.precip_prob_pct))
                    .size(access.px(12.0))
                    .font(theme::FONT_BOLD)
                    .color(Color::from_rgb8(90, 200, 250)),
            ]
            .spacing(5)
            .align_y(Alignment::Center)
            .width(Length::Fixed(74.0))
            .into()
        } else {
            container(weather_condition_icon(day.condition, true, 25.0))
                .width(Length::Fixed(74.0))
                .into()
        };

        let range_bar = canvas(TempRangeBar {
            day_low_c: day.low_c,
            day_high_c: day.high_c,
            overall_min_c: overall_min,
            overall_max_c: overall_max,
            current_c: if idx == 0 {
                Some(report.current_temp_c)
            } else {
                None
            },
        })
        .width(Length::Fill)
        .height(Length::Fixed(16.0));

        let day_row = container(
            row![
                text(&day.day_label)
                    .size(access.px(16.0))
                    .font(theme::FONT_BOLD)
                    .color(Color::WHITE)
                    .width(Length::Fixed(68.0)),
                glyph_cell,
                text(format!("{:.0}°", unit.convert(day.low_c)))
                    .size(access.px(16.0))
                    .font(theme::FONT_SEMIBOLD)
                    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.68))
                    .width(Length::Fixed(42.0))
                    .align_x(Alignment::End),
                range_bar,
                text(format!("{:.0}°", unit.convert(day.high_c)))
                    .size(access.px(16.0))
                    .font(theme::FONT_SEMIBOLD)
                    .color(Color::WHITE)
                    .width(Length::Fixed(42.0)),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
        .height(Length::FillPortion(1))
        .center_y(Length::FillPortion(1));

        rows_col = rows_col.push(day_row);
    }

    container(column![header, rows_col].spacing(8).height(Length::Fill))
        .padding([16, 20])
        .width(Length::FillPortion(5))
        .height(Length::Fill)
        .style(theme::weather_bento_card(
            report.is_day,
            access.high_contrast,
        ))
        .into()
}

fn build_uv_card<'a>(report: &'a WeatherReport, access: UiAccessSettings) -> Element<'a, Message> {
    let (level, note) = uv_level_description(report.uv_index);
    container(
        column![
            bento_header(IconKind::SunBrightness, "UV INDEX", access),
            column![
                text(format!("{:.0}", report.uv_index.round()))
                    .size(access.px(34.0))
                    .font(theme::FONT_SEMIBOLD)
                    .line_height(1.0)
                    .color(Color::WHITE),
                text(level)
                    .size(access.px(18.0))
                    .font(theme::FONT_SEMIBOLD)
                    .color(Color::WHITE),
            ]
            .spacing(2),
            Space::with_height(Length::Fill),
            canvas(UvSpectrumBar {
                uv_index: report.uv_index,
            })
            .width(Length::Fill)
            .height(Length::Fixed(18.0)),
            text(note)
                .size(access.px(13.0))
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.85)),
        ]
        .spacing(8)
        .height(Length::Fill),
    )
    .padding([15, 18])
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .style(theme::weather_bento_card(
        report.is_day,
        access.high_contrast,
    ))
    .into()
}

fn build_solar_card<'a>(
    report: &'a WeatherReport,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let (hdr_icon, hdr_title, main_time, footer_str) = if report.next_solar_is_sunset {
        (
            IconKind::Sunset,
            "SUNSET",
            &report.sunset_hhmm,
            format!("Sunrise: {}", report.sunrise_hhmm),
        )
    } else {
        (
            IconKind::Sunrise,
            "SUNRISE",
            &report.sunrise_hhmm,
            format!("Sunset: {}", report.sunset_hhmm),
        )
    };

    container(
        column![
            bento_header(hdr_icon, hdr_title, access),
            text(main_time)
                .size(access.px(32.0))
                .font(theme::FONT_SEMIBOLD)
                .line_height(1.0)
                .color(Color::WHITE),
            canvas(SolarArcGauge {
                solar_progress: report.solar_progress,
            })
            .width(Length::Fill)
            .height(Length::Fill),
            text(footer_str)
                .size(access.px(13.0))
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.85)),
        ]
        .spacing(6)
        .height(Length::Fill),
    )
    .padding([15, 18])
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .style(theme::weather_bento_card(
        report.is_day,
        access.high_contrast,
    ))
    .into()
}

fn build_wind_card<'a>(
    report: &'a WeatherReport,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let dir_lbl = compass_cardinal_label(report.wind_direction_deg);

    let metrics_col = column![
        column![
            text("Wind")
                .size(access.px(12.0))
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.68)),
            text(format!("{:.0} km/h", report.wind_kph))
                .size(access.px(17.0))
                .font(theme::FONT_BOLD)
                .color(Color::WHITE),
        ]
        .spacing(1),
        weather_hairline(),
        column![
            text("Gusts")
                .size(access.px(12.0))
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.68)),
            text(format!("{:.0} km/h", report.wind_gusts_kph))
                .size(access.px(17.0))
                .font(theme::FONT_BOLD)
                .color(Color::WHITE),
        ]
        .spacing(1),
        weather_hairline(),
        text(format!("{}° {dir_lbl}", report.wind_direction_deg))
            .size(access.px(13.0))
            .font(theme::FONT_SEMIBOLD)
            .color(Color::from_rgba(1.0, 1.0, 1.0, 0.86)),
    ]
    .spacing(6)
    .width(Length::Fill);

    let compass = canvas(WindCompassGauge {
        wind_kph: report.wind_kph,
        direction_deg: report.wind_direction_deg,
    })
    .width(Length::Fixed(128.0))
    .height(Length::Fixed(128.0));

    container(
        column![
            bento_header(IconKind::WindHaze, "WIND", access),
            row![metrics_col, compass]
                .spacing(10)
                .align_y(Alignment::Center)
                .height(Length::Fill),
        ]
        .spacing(8)
        .height(Length::Fill),
    )
    .padding([15, 18])
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .style(theme::weather_bento_card(
        report.is_day,
        access.high_contrast,
    ))
    .into()
}

fn build_feels_like_card<'a>(
    report: &'a WeatherReport,
    unit: TempUnit,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let diff = report.feels_like_c - report.current_temp_c;
    let note = if diff <= -1.2 {
        "Wind is making it feel cooler."
    } else if diff >= 1.2 {
        "Humidity is making it feel warmer."
    } else {
        "Similar to the actual temperature."
    };

    container(
        column![
            bento_header(IconKind::Thermometer, "FEELS LIKE", access),
            text(format!("{:.0}°", unit.convert(report.feels_like_c)))
                .size(access.px(38.0))
                .font(theme::FONT_SEMIBOLD)
                .line_height(1.0)
                .color(Color::WHITE),
            Space::with_height(Length::Fill),
            text(note)
                .size(access.px(13.0))
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.85)),
        ]
        .spacing(8)
        .height(Length::Fill),
    )
    .padding([15, 18])
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .style(theme::weather_bento_card(
        report.is_day,
        access.high_contrast,
    ))
    .into()
}

fn build_humidity_card<'a>(
    report: &'a WeatherReport,
    unit: TempUnit,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let dew_str = format!("{:.0}°", unit.convert(report.dew_point_c));
    container(
        column![
            bento_header(IconKind::Droplet, "HUMIDITY", access),
            text(format!("{}%", report.humidity_pct))
                .size(access.px(38.0))
                .font(theme::FONT_SEMIBOLD)
                .line_height(1.0)
                .color(Color::WHITE),
            Space::with_height(Length::Fill),
            text(format!("The dew point is {dew_str} right now."))
                .size(access.px(13.0))
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.85)),
        ]
        .spacing(8)
        .height(Length::Fill),
    )
    .padding([15, 18])
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .style(theme::weather_bento_card(
        report.is_day,
        access.high_contrast,
    ))
    .into()
}

fn build_pressure_card<'a>(
    report: &'a WeatherReport,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    container(
        column![
            bento_header(IconKind::Gauge, "PRESSURE", access),
            container(
                canvas(PressureDialGauge {
                    pressure_hpa: report.pressure_hpa,
                    rising: report.pressure_rising,
                })
                .width(Length::Fixed(122.0))
                .height(Length::Fixed(104.0)),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
            row![
                text("Low")
                    .size(access.px(12.0))
                    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.72)),
                Space::with_width(Length::Fill),
                text("High")
                    .size(access.px(12.0))
                    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.72)),
            ],
        ]
        .spacing(4)
        .height(Length::Fill),
    )
    .padding([15, 18])
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .style(theme::weather_bento_card(
        report.is_day,
        access.high_contrast,
    ))
    .into()
}

fn build_precipitation_card<'a>(
    report: &'a WeatherReport,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let next_rain = report
        .daily_10
        .iter()
        .skip(1)
        .find(|d| d.precip_prob_pct >= 40)
        .map(|d| {
            format!(
                "Next rain likely on {} ({}%).",
                d.day_label, d.precip_prob_pct
            )
        })
        .unwrap_or_else(|| "Dry conditions expected over the coming days.".to_string());

    container(
        column![
            bento_header(IconKind::Droplet, "PRECIPITATION", access),
            row![
                column![
                    text(format!("{:.1} mm", report.precip_last_24h_mm))
                        .size(access.px(26.0))
                        .font(theme::FONT_SEMIBOLD)
                        .line_height(1.0)
                        .color(Color::WHITE),
                    text("Today")
                        .size(access.px(13.0))
                        .color(Color::from_rgba(1.0, 1.0, 1.0, 0.75)),
                ]
                .spacing(2),
                Space::with_width(Length::Fill),
                text(next_rain)
                    .size(access.px(13.0))
                    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.86)),
            ]
            .align_y(Alignment::Center)
            .height(Length::Fill),
        ]
        .spacing(6)
        .height(Length::Fill),
    )
    .padding([12, 18])
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .style(theme::weather_bento_card(
        report.is_day,
        access.high_contrast,
    ))
    .into()
}

fn build_visibility_card<'a>(
    report: &'a WeatherReport,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let vis_note = if report.visibility_km >= 14.0 {
        "Perfectly clear view right now."
    } else if report.visibility_km >= 8.0 {
        "Light haze slightly reducing distance view."
    } else {
        "Reduced visibility due to mist or rain."
    };

    container(
        column![
            bento_header(IconKind::Eye, "VISIBILITY", access),
            row![
                text(format!("{:.0} km", report.visibility_km))
                    .size(access.px(26.0))
                    .font(theme::FONT_SEMIBOLD)
                    .line_height(1.0)
                    .color(Color::WHITE),
                Space::with_width(Length::Fill),
                text(vis_note)
                    .size(access.px(13.0))
                    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.86)),
            ]
            .align_y(Alignment::Center)
            .height(Length::Fill),
        ]
        .spacing(6)
        .height(Length::Fill),
    )
    .padding([12, 18])
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .style(theme::weather_bento_card(
        report.is_day,
        access.high_contrast,
    ))
    .into()
}

fn bento_header<'a>(
    ic: IconKind,
    label: &'static str,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let tint = Color::from_rgba(1.0, 1.0, 1.0, 0.68);
    row![
        icon(ic, 14.0, tint),
        text(label)
            .size(access.px(12.0))
            .font(theme::FONT_BOLD)
            .color(tint),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .into()
}

fn weather_hairline<'a>() -> Element<'a, Message> {
    container(Space::new(Length::Fill, Length::Fixed(1.0)))
        .style(|_theme| container::Style {
            background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.14))),
            ..container::Style::default()
        })
        .into()
}
