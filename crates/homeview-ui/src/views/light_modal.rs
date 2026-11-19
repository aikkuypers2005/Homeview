use homeview_core::models::{ColorMode, LightBackend, LightDevice};
use iced::widget::{button, canvas, column, row, text, Space};
use iced::{Alignment, Color, Element, Length};

use crate::app::Message;
use crate::theme::{self, UiAccessSettings};
use crate::views::modal_sheet_frame;
use crate::widgets::icon::{icon, icon_badge, IconKind};
use crate::widgets::pill_slider::PillSlider;

const KELVIN_PRESETS: [(u16, &str); 5] = [
    (2200, "Candle"),
    (2700, "Warm"),
    (3500, "Neutral"),
    (4800, "Daylight"),
    (6200, "Cool"),
];

const RGB_SWATCHES: [([u8; 3], &str); 6] = [
    ([255, 149, 10], "Amber"),
    ([255, 92, 138], "Rose"),
    ([175, 82, 222], "Violet"),
    ([50, 173, 230], "Sky"),
    ([48, 209, 88], "Mint"),
    ([255, 214, 10], "Gold"),
];

pub fn light_icon_for(id: &str) -> IconKind {
    if id.contains("gradient") || id.contains("desk") || id.contains("bloom") {
        IconKind::LightStrip
    } else if id.contains("sofa") || id.contains("floor") {
        IconKind::LampFloor
    } else {
        IconKind::Lightbulb
    }
}

pub fn view<'a>(light: &'a LightDevice, access: UiAccessSettings) -> Element<'a, Message> {
    let rgb = light.display_rgb();
    let accent = Color::from_rgb8(rgb[0], rgb[1], rgb[2]);
    let icon_kind = light_icon_for(&light.id);

    let badge_fg = if light.on {
        Color::from_rgb(0.08, 0.08, 0.10)
    } else {
        theme::TEXT_SECONDARY
    };
    let badge_bg = if light.on {
        accent
    } else {
        Color::from_rgba(1.0, 1.0, 1.0, 0.10)
    };

    let header = row![
        button(
            text("All Lights")
                .size(access.px(14.0))
                .font(theme::FONT_SEMIBOLD)
        )
        .padding([12, 20])
        .style(theme::action_button(false, theme::SYSTEM_WHITE))
        .on_press(Message::OpenLightsOverview),
        icon_badge(icon_kind, 46.0, 22.0, badge_fg, badge_bg),
        column![
            text(&light.name)
                .size(access.px(23.0))
                .font(theme::FONT_BOLD)
                .color(theme::TEXT_PRIMARY),
            text(format!(
                "{} · {}",
                light.room,
                match light.backend {
                    LightBackend::PhilipsHue => "Philips Hue",
                    LightBackend::Wiz => "WiZ",
                }
            ))
            .size(access.px(14.0))
            .color(theme::TEXT_SECONDARY),
        ]
        .spacing(2),
        Space::with_width(Length::Fill),
        button(
            text("Done")
                .size(access.px(15.0))
                .font(theme::FONT_SEMIBOLD)
        )
        .padding([12, 26])
        .style(theme::action_button(true, theme::SYSTEM_WHITE))
        .on_press(Message::CloseModal),
    ]
    .spacing(16)
    .align_y(Alignment::Center);

    let light_id_slider = light.id.clone();
    let dimmer_slider = canvas(
        PillSlider::vertical(
            if light.on {
                light.brightness as f32
            } else {
                0.0
            },
            1.0,
            100.0,
            accent,
            move |val| Message::SetLightBrightness(light_id_slider.clone(), val.round() as u8),
        )
        .muted(!light.on),
    )
    .width(Length::Fixed(108.0))
    .height(Length::Fixed(280.0));

    let state_summary = if light.on {
        format!("{}% Brightness", light.brightness)
    } else {
        "Off".to_string()
    };

    let power_fg = if light.on {
        Color::from_rgb(0.06, 0.07, 0.10)
    } else {
        theme::TEXT_PRIMARY
    };

    let dimmer_col = column![
        dimmer_slider,
        text(state_summary)
            .size(access.px(17.0))
            .font(theme::FONT_SEMIBOLD)
            .color(theme::TEXT_PRIMARY),
        button(
            row![
                icon(IconKind::Power, 17.0, power_fg),
                text(if light.on { "Turn Off" } else { "Turn On" })
                    .size(access.px(15.0))
                    .font(theme::FONT_SEMIBOLD),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
        )
        .padding([12, 24])
        .style(theme::action_button(light.on, accent))
        .on_press(Message::ToggleLight(light.id.clone())),
    ]
    .spacing(14)
    .align_x(Alignment::Center);

    let mut kelvin_row = row![].spacing(12);
    for (kelvin, label) in KELVIN_PRESETS {
        let is_selected = light.color_mode == ColorMode::Temperature
            && (light.color_temp_kelvin as i32 - kelvin as i32).abs() < 260;
        let k_rgb = homeview_core::models::kelvin_to_rgb(kelvin);
        let k_color = Color::from_rgb8(k_rgb[0], k_rgb[1], k_rgb[2]);
        kelvin_row = kelvin_row.push(
            button(
                column![
                    text(label).size(access.px(14.0)).font(theme::FONT_SEMIBOLD),
                    text(format!("{kelvin}K")).size(access.px(13.0)),
                ]
                .spacing(3)
                .width(Length::Fill)
                .align_x(Alignment::Center),
            )
            .width(Length::FillPortion(1))
            .padding([12, 6])
            .style(theme::action_button(is_selected, k_color))
            .on_press(Message::SetLightKelvin(light.id.clone(), kelvin)),
        );
    }

    let mut rgb_row = row![].spacing(8);
    for (swatch, name) in RGB_SWATCHES {
        let selected = light.color_mode == ColorMode::Rgb && light.rgb == swatch;
        rgb_row = rgb_row.push(
            column![
                button(Space::new(Length::Fixed(34.0), Length::Fixed(34.0)))
                    .padding(8)
                    .style(theme::swatch_button(swatch, selected))
                    .on_press(Message::SetLightRgb(light.id.clone(), swatch)),
                text(name).size(access.px(13.0)).color(if selected {
                    theme::TEXT_PRIMARY
                } else {
                    theme::TEXT_TERTIARY
                }),
            ]
            .spacing(8)
            .width(Length::FillPortion(1))
            .align_x(Alignment::Center),
        );
    }

    let controls_col = column![
        column![
            text("White")
                .size(access.px(15.0))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::TEXT_SECONDARY),
            kelvin_row,
        ]
        .spacing(10),
        column![
            text("Color")
                .size(access.px(15.0))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::TEXT_SECONDARY),
            rgb_row,
        ]
        .spacing(12),
    ]
    .spacing(28)
    .width(Length::Fill);

    let body = column![
        header,
        row![dimmer_col, controls_col]
            .spacing(44)
            .align_y(Alignment::Center),
    ]
    .spacing(26);

    modal_sheet_frame(body.into(), 840.0, access, Message::CloseModal)
}
