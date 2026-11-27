use homeview_core::accounts::TempUnit;
use homeview_core::weather::{
    compass_cardinal_label, uv_level_description, HourlyForecastItem, SavedLocation,
    SolarEventKind, WeatherCondition, WeatherReport,
};
use homeview_i18n::{decimal, tr, trf};
use iced::widget::{button, canvas, column, container, row, shader, stack, text, Space};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding};

use crate::app::Message;
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::widgets::icon::{icon, weather_condition_icon, IconKind};
use crate::widgets::weather_gauges::{
    FeelsLikeBar, LevelBar, PressureDialGauge, SolarArcGauge, TempRangeBar, UvSpectrumBar,
    WindCompassGauge,
};
use crate::widgets::weather_sky::AppleWeatherSky;

pub fn view<'a>(
    report: &'a WeatherReport,
    unit: TempUnit,
    city_search_query: &'a str,
    search_results: &'a [SavedLocation],
    search_pending: bool,
    editing_cities: bool,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let sky_backdrop: Element<'a, Message> = shader(AppleWeatherSky {
        condition: report.condition,
        is_day: report.is_day,
        reduce_motion: access.reduce_motion,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into();

    let top_nav = build_top_nav_bar(report, unit, city_search_query, editing_cities, access);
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

    if city_search_query.trim().chars().count() >= 2 {
        let dropdown = build_search_dropdown(search_results, search_pending, access);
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
    editing_cities: bool,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let back_btn = button(
        row![
            icon(IconKind::ChevronLeft, 18.0, Color::WHITE),
            text(tr("Home"))
                .size(access.px(type_scale::BODY))
                .font(theme::FONT_SEMIBOLD),
        ]
        .spacing(space::XS)
        .align_y(Alignment::Center),
    )
    .padding([10.0, space::L])
    .style(theme::weather_pill_button(false))
    .on_press(Message::CloseWeatherApp);

    let mut city_pills = row![].spacing(space::S).align_y(Alignment::Center);
    for loc in report.saved_locations.iter().take(6) {
        let selected = loc.name.eq_ignore_ascii_case(&report.location.name);
        let name = text(&loc.name)
            .size(access.px(type_scale::FOOTNOTE))
            .font(theme::FONT_SEMIBOLD);

        // While editing, every city except the one on screen can be removed with a tap.
        let pill = if editing_cities && !selected {
            button(
                row![
                    container(icon(IconKind::Minus, 12.0, Color::WHITE))
                        .width(Length::Fixed(20.0))
                        .height(Length::Fixed(20.0))
                        .center_x(Length::Fixed(20.0))
                        .center_y(Length::Fixed(20.0))
                        .style(|_theme| container::Style {
                            background: Some(Background::Color(theme::SYSTEM_RED)),
                            border: Border {
                                radius: 999.0.into(),
                                ..Border::default()
                            },
                            ..container::Style::default()
                        }),
                    name,
                ]
                .spacing(space::S)
                .align_y(Alignment::Center),
            )
            .padding([10.0, space::L])
            .style(theme::weather_pill_button(false))
            .on_press(Message::RemoveWeatherCity(loc.name.clone()))
        } else {
            button(name)
                .padding([10.0, space::L])
                .style(theme::weather_pill_button(selected))
                .on_press(Message::SelectWeatherCity(loc.clone()))
        };
        city_pills = city_pills.push(pill);
    }

    if report.saved_locations.len() > 1 {
        city_pills = city_pills.push(
            button(
                text(if editing_cities {
                    tr("Done")
                } else {
                    tr("Edit")
                })
                .size(access.px(type_scale::FOOTNOTE))
                .font(theme::FONT_SEMIBOLD),
            )
            .padding([10.0, space::L])
            .style(theme::weather_pill_button(editing_cities))
            .on_press(Message::ToggleWeatherCityEdit),
        );
    }

    let search_box = crate::views::search_field(
        tr("Search for a city"),
        city_search_query,
        crate::views::keyboard::KeyboardTarget::WeatherCity,
        access.keyboard,
        Message::WeatherCitySearchChanged,
        access.px(type_scale::FOOTNOTE),
        [10.0, space::L],
        Length::Fixed(250.0),
        theme::weather_search_input,
    );

    // Two-segment unit control: the selected unit is the filled segment.
    let mut unit_segments = row![].spacing(2);
    for candidate in [TempUnit::Celsius, TempUnit::Fahrenheit] {
        unit_segments = unit_segments.push(
            button(
                text(candidate.symbol())
                    .size(access.px(type_scale::FOOTNOTE))
                    .font(theme::FONT_SEMIBOLD),
            )
            .padding([8.0, space::M])
            .style(theme::weather_pill_button(candidate == unit))
            .on_press(Message::SetTempUnit(candidate)),
        );
    }
    let unit_control = container(unit_segments)
        .padding(3)
        .style(|_theme| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.03, 0.10, 0.22, 0.55))),
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.18),
                width: 1.0,
                radius: 999.0.into(),
            },
            ..container::Style::default()
        });

    let source = text(if report.live_from_network {
        trf!("Open-Meteo · Updated {time}", time = report.updated_at)
    } else {
        tr("Sample forecast").to_string()
    })
    .size(access.px(type_scale::CAPTION))
    .font(theme::FONT_SEMIBOLD)
    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.86));

    row![
        back_btn,
        city_pills,
        Space::with_width(Length::Fill),
        source,
        search_box,
        unit_control,
    ]
    .spacing(space::M)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
}

/// Search results hanging under the search field. Shows progress and an empty state so the
/// field never appears to do nothing.
fn build_search_dropdown<'a>(
    results: &'a [SavedLocation],
    pending: bool,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut rows = column![].spacing(space::XS);
    if results.is_empty() {
        rows = rows.push(
            container(
                text(if pending {
                    tr("Searching…")
                } else {
                    tr("No matching cities")
                })
                .size(access.px(type_scale::FOOTNOTE))
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.86)),
            )
            .padding([space::M, space::L]),
        );
    }
    for loc in results.iter().take(5) {
        rows = rows.push(
            button(
                row![
                    column![
                        text(&loc.name)
                            .size(access.px(type_scale::BODY))
                            .font(theme::FONT_SEMIBOLD)
                            .color(Color::WHITE),
                        text(&loc.region_or_country)
                            .size(access.px(type_scale::CAPTION))
                            .color(Color::from_rgba(1.0, 1.0, 1.0, 0.80)),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    icon(IconKind::ChevronRight, 14.0, Color::WHITE),
                ]
                .align_y(Alignment::Center),
            )
            .padding([space::M, space::L])
            .width(Length::Fill)
            .style(theme::settings_table_row_button)
            .on_press(Message::SelectWeatherCity(loc.clone())),
        );
    }

    let card = container(rows)
        .width(Length::Fixed(320.0))
        .padding(space::S)
        .style(|_theme| container::Style {
            background: Some(Background::Color(theme::SURFACE_ELEVATED)),
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.16),
                width: 1.0,
                radius: theme::radius::CARD.into(),
            },
            shadow: iced::Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.45),
                offset: iced::Vector::new(0.0, 10.0),
                blur_radius: 24.0,
            },
            ..container::Style::default()
        });

    // Right edge lines up with the search field: screen padding plus the unit control.
    container(
        row![
            Space::with_width(Length::Fill),
            column![Space::with_height(Length::Fixed(68.0)), card],
        ]
        .padding(Padding {
            top: 0.0,
            right: 156.0,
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
        tr("MY LOCATION").to_string()
    } else if report.location.region_or_country.is_empty() {
        tr("SAVED LOCATION").to_string()
    } else {
        report.location.region_or_country.to_uppercase()
    };

    let cur_str = unit.whole(report.current_temp_c);
    let hi_str = unit.whole(report.high_c);
    let lo_str = unit.whole(report.low_c);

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
                text(trf!("H:{high}  L:{low}", high = hi_str, low = lo_str))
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
        .font(
            if !item.label.starts_with(|c: char| c.is_ascii_digit()) || item.solar_event.is_some() {
                theme::FONT_BOLD
            } else {
                theme::FONT_SEMIBOLD
            },
        )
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
        Some(SolarEventKind::Sunrise) => tr("Sunrise").to_string(),
        Some(SolarEventKind::Sunset) => tr("Sunset").to_string(),
        None => unit.whole(item.temp_c),
    };

    let bottom_size = if item.solar_event.is_some() {
        access.px(13.0)
    } else {
        access.px(16.0)
    };

    column![
        top_lbl,
        mid_glyph,
        text(bottom_lbl_str)
            .size(bottom_size)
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
    let header = bento_header(IconKind::Calendar, tr("10-DAY FORECAST"), access);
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
                    .width(Length::Fixed(access.px(88.0))),
                glyph_cell,
                text(unit.whole(day.low_c))
                    .size(access.px(16.0))
                    .font(theme::FONT_SEMIBOLD)
                    .color(Color::from_rgba(1.0, 1.0, 1.0, 0.68))
                    .width(Length::Fixed(42.0))
                    .align_x(Alignment::End),
                range_bar,
                text(unit.whole(day.high_c))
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

/// Shared shell for the small bento cards: title row, then `body` filling the rest.
fn bento_card<'a>(
    report: &'a WeatherReport,
    icon_kind: IconKind,
    title: &'static str,
    body: Element<'a, Message>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    container(
        column![bento_header(icon_kind, title, access), body]
            .spacing(space::S)
            .height(Length::Fill),
    )
    .padding([space::L, 20.0])
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .style(theme::weather_bento_card(
        report.is_day,
        access.high_contrast,
    ))
    .into()
}

fn bento_value<'a>(value: String, access: UiAccessSettings) -> Element<'a, Message> {
    text(value)
        .size(access.px(40.0))
        .font(theme::FONT_REGULAR)
        .line_height(1.05)
        .color(Color::WHITE)
        .into()
}

fn bento_note<'a>(note: String, access: UiAccessSettings) -> Element<'a, Message> {
    text(note)
        .size(access.px(type_scale::FOOTNOTE))
        .color(Color::from_rgba(1.0, 1.0, 1.0, 0.88))
        .into()
}

fn build_uv_card<'a>(report: &'a WeatherReport, access: UiAccessSettings) -> Element<'a, Message> {
    let (level, note) = uv_level_description(report.uv_index);
    let body = column![
        bento_value(format!("{:.0}", report.uv_index.round()), access),
        text(level)
            .size(access.px(type_scale::HEADLINE))
            .font(theme::FONT_SEMIBOLD)
            .color(Color::WHITE),
        Space::with_height(Length::Fill),
        canvas(UvSpectrumBar {
            uv_index: report.uv_index,
        })
        .width(Length::Fill)
        .height(Length::Fixed(20.0)),
        bento_note(note.to_string(), access),
    ]
    .spacing(space::S)
    .height(Length::Fill);
    bento_card(
        report,
        IconKind::SunBrightness,
        tr("UV INDEX"),
        body.into(),
        access,
    )
}

fn build_solar_card<'a>(
    report: &'a WeatherReport,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let (icon_kind, title, main_time, other) = if report.next_solar_is_sunset {
        (
            IconKind::Sunset,
            tr("SUNSET"),
            report.sunset_hhmm.clone(),
            trf!("Sunrise: {time}", time = report.sunrise_hhmm),
        )
    } else {
        (
            IconKind::Sunrise,
            tr("SUNRISE"),
            report.sunrise_hhmm.clone(),
            trf!("Sunset: {time}", time = report.sunset_hhmm),
        )
    };

    let body = column![
        bento_value(main_time, access),
        canvas(SolarArcGauge {
            solar_progress: report.solar_progress,
        })
        .width(Length::Fill)
        .height(Length::Fill),
        bento_note(other, access),
    ]
    .spacing(space::S)
    .height(Length::Fill);
    bento_card(report, icon_kind, title, body.into(), access)
}

fn build_wind_card<'a>(
    report: &'a WeatherReport,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let metric = |name: &'static str, value: String| {
        column![
            text(name)
                .size(access.px(type_scale::CAPTION))
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.80)),
            text(value)
                .size(access.px(type_scale::HEADLINE))
                .font(theme::FONT_SEMIBOLD)
                .color(Color::WHITE),
        ]
        .spacing(2)
    };

    let metrics = column![
        metric(
            tr("Wind"),
            trf!("{speed} km/h", speed = format!("{:.0}", report.wind_kph))
        ),
        weather_hairline(),
        metric(
            tr("Gusts"),
            trf!(
                "{speed} km/h",
                speed = format!("{:.0}", report.wind_gusts_kph)
            )
        ),
        weather_hairline(),
        metric(
            tr("Direction"),
            format!(
                "{}° {}",
                report.wind_direction_deg,
                compass_cardinal_label(report.wind_direction_deg)
            ),
        ),
    ]
    .spacing(space::S)
    .width(Length::FillPortion(5));

    let compass = canvas(WindCompassGauge {
        wind_kph: report.wind_kph,
        direction_deg: report.wind_direction_deg,
        text_scale: access.px(100.0) / 100.0,
    })
    .width(Length::FillPortion(6))
    .height(Length::Fill);

    let body = row![metrics, compass]
        .spacing(space::M)
        .align_y(Alignment::Center)
        .height(Length::Fill);
    bento_card(report, IconKind::WindHaze, tr("WIND"), body.into(), access)
}

fn build_feels_like_card<'a>(
    report: &'a WeatherReport,
    unit: TempUnit,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let diff = report.feels_like_c - report.current_temp_c;
    let reason = if diff <= -1.2 {
        tr("Wind is making it feel cooler.")
    } else if diff >= 1.2 {
        tr("Humidity is making it feel warmer.")
    } else {
        tr("Similar to the actual temperature.")
    };

    let body = column![
        bento_value(unit.whole(report.feels_like_c), access),
        text(trf!(
            "Actual: {temp}",
            temp = unit.whole(report.current_temp_c)
        ))
        .size(access.px(type_scale::BODY))
        .font(theme::FONT_SEMIBOLD)
        .color(Color::from_rgba(1.0, 1.0, 1.0, 0.88)),
        Space::with_height(Length::Fill),
        canvas(FeelsLikeBar {
            actual_c: report.current_temp_c,
            feels_c: report.feels_like_c,
        })
        .width(Length::Fill)
        .height(Length::Fixed(20.0)),
        bento_note(reason.to_string(), access),
    ]
    .spacing(space::S)
    .height(Length::Fill);
    bento_card(
        report,
        IconKind::Thermometer,
        tr("FEELS LIKE"),
        body.into(),
        access,
    )
}

fn build_humidity_card<'a>(
    report: &'a WeatherReport,
    unit: TempUnit,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let body = column![
        bento_value(format!("{}%", report.humidity_pct), access),
        Space::with_height(Length::Fill),
        canvas(LevelBar {
            fraction: report.humidity_pct as f32 / 100.0,
            from: Color::from_rgb8(186, 230, 253),
            to: Color::from_rgb8(10, 132, 255),
        })
        .width(Length::Fill)
        .height(Length::Fixed(20.0)),
        bento_note(
            trf!(
                "The dew point is {temp} right now.",
                temp = unit.whole(report.dew_point_c)
            ),
            access,
        ),
    ]
    .spacing(space::S)
    .height(Length::Fill);
    bento_card(
        report,
        IconKind::Droplet,
        tr("HUMIDITY"),
        body.into(),
        access,
    )
}

fn build_pressure_card<'a>(
    report: &'a WeatherReport,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let body = canvas(PressureDialGauge {
        pressure_hpa: report.pressure_hpa,
        trend: report.pressure_trend,
        text_scale: access.px(100.0) / 100.0,
    })
    .width(Length::Fill)
    .height(Length::Fill);
    bento_card(report, IconKind::Gauge, tr("PRESSURE"), body.into(), access)
}

fn build_precipitation_card<'a>(
    report: &'a WeatherReport,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let outlook = report
        .daily_10
        .iter()
        .skip(1)
        .find(|d| d.precip_prob_pct >= 40)
        .map(|d| {
            trf!(
                "Next rain likely {day} ({chance}%).",
                day = d.day_label,
                chance = d.precip_prob_pct
            )
        })
        .unwrap_or_else(|| tr("No rain expected in the coming days.").to_string());

    let body = row![
        column![
            bento_value(
                trf!(
                    "{amount} mm",
                    amount = decimal(report.precip_last_24h_mm as f64, 1)
                ),
                access
            ),
            text(tr("Today"))
                .size(access.px(type_scale::FOOTNOTE))
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.82)),
        ]
        .spacing(2),
        Space::with_width(Length::Fill),
        bento_note(outlook, access),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center)
    .height(Length::Fill);
    bento_card(
        report,
        IconKind::Droplet,
        tr("PRECIPITATION"),
        body.into(),
        access,
    )
}

fn build_visibility_card<'a>(
    report: &'a WeatherReport,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let note = if report.visibility_km >= 14.0 {
        tr("Perfectly clear view.")
    } else if report.visibility_km >= 8.0 {
        tr("Light haze is reducing the view.")
    } else {
        tr("Mist or rain is reducing visibility.")
    };

    let body = row![
        bento_value(
            trf!(
                "{distance} km",
                distance = format!("{:.0}", report.visibility_km)
            ),
            access
        ),
        Space::with_width(Length::Fill),
        bento_note(note.to_string(), access),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center)
    .height(Length::Fill);
    bento_card(report, IconKind::Eye, tr("VISIBILITY"), body.into(), access)
}

fn bento_header<'a>(
    ic: IconKind,
    label: &'static str,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let tint = Color::from_rgba(1.0, 1.0, 1.0, 0.82);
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
