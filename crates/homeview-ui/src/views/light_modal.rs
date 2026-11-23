use homeview_core::models::{ColorMode, LightBackend, LightDevice};
use iced::widget::{button, canvas, column, container, row, text, Space};
use iced::{Alignment, Color, Element, Length};

use crate::app::Message;
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::views::modal_sheet_frame;
use crate::widgets::icon::{icon, icon_badge, IconKind};
use crate::widgets::motion::pressable;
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

/// Picks a glyph from what the owner called the light ("Desk lamp", "Hallway strip"...).
pub fn light_icon(light: &LightDevice) -> IconKind {
    icon_for_name(&light.name)
}

fn icon_for_name(name: &str) -> IconKind {
    let name = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    if has(&["strip", "gradient", "bar", "led"]) {
        IconKind::LightStrip
    } else if has(&["pendant", "ceiling", "island", "hanging", "chandelier"]) {
        IconKind::PendantLamp
    } else if has(&["desk", "bedside", "table", "bloom", "night"]) {
        IconKind::DeskLamp
    } else if has(&["floor", "sofa", "standing", "reading"]) {
        IconKind::LampFloor
    } else {
        IconKind::Lightbulb
    }
}

/// The sheet for one light: brightness, power, and the white and colour choices the light
/// actually supports.
pub fn view<'a>(light: &'a LightDevice, access: UiAccessSettings) -> Element<'a, Message> {
    let rgb = light.display_rgb();
    let accent = Color::from_rgb8(rgb[0], rgb[1], rgb[2]);
    let press = !access.reduce_motion;

    let (badge_fg, badge_bg) = if light.on {
        (Color::from_rgb(0.08, 0.08, 0.10), accent)
    } else {
        (theme::TEXT_SECONDARY, Color::from_rgba(1.0, 1.0, 1.0, 0.10))
    };
    let maker = match light.backend {
        LightBackend::PhilipsHue => "Philips Hue",
        LightBackend::Wiz => "WiZ",
    };
    let subtitle = if light.reachable {
        format!("{} · {maker}", light.room)
    } else {
        format!("{} · {maker} · Not responding", light.room)
    };

    let header = row![
        pressable(
            button(
                row![
                    icon(IconKind::ChevronLeft, 14.0, theme::TEXT_PRIMARY),
                    text("All Lights")
                        .size(access.px(type_scale::FOOTNOTE))
                        .font(theme::FONT_SEMIBOLD),
                ]
                .spacing(space::S)
                .align_y(Alignment::Center),
            )
            .padding([space::M, 20.0])
            .style(theme::action_button(false, theme::SYSTEM_WHITE))
            .on_press(Message::OpenLightsOverview),
            press,
        ),
        icon_badge(light_icon(light), 46.0, 22.0, badge_fg, badge_bg),
        column![
            text(&light.name)
                .size(access.px(type_scale::TITLE - 5.0))
                .font(theme::FONT_BOLD)
                .color(theme::TEXT_PRIMARY),
            text(subtitle)
                .size(access.px(type_scale::FOOTNOTE))
                .color(if light.reachable {
                    theme::TEXT_SECONDARY
                } else {
                    theme::SYSTEM_ORANGE
                }),
        ]
        .spacing(2),
        Space::with_width(Length::Fill),
        pressable(
            button(
                text("Done")
                    .size(access.px(type_scale::BODY))
                    .font(theme::FONT_SEMIBOLD)
            )
            .padding([space::M, 26.0])
            .style(theme::action_button(true, theme::SYSTEM_WHITE))
            .on_press(Message::CloseModal),
            press,
        ),
    ]
    .spacing(space::L)
    .align_y(Alignment::Center);

    let light_id = light.id.clone();
    let dimmer = canvas(
        PillSlider::vertical(
            if light.on {
                light.brightness as f32
            } else {
                0.0
            },
            1.0,
            100.0,
            accent,
            move |value| Message::SetLightBrightness(light_id.clone(), value.round() as u8),
        )
        .muted(!light.on),
    )
    .width(Length::Fixed(116.0))
    .height(Length::Fixed(300.0));

    let power_fg = if light.on {
        Color::from_rgb(0.06, 0.07, 0.10)
    } else {
        theme::TEXT_PRIMARY
    };
    let dimmer_col = column![
        dimmer,
        text(if light.on {
            format!("{}%", light.brightness)
        } else {
            "Off".to_string()
        })
        .size(access.px(type_scale::HEADLINE))
        .font(theme::FONT_SEMIBOLD)
        .color(theme::TEXT_PRIMARY),
        pressable(
            button(
                row![
                    icon(IconKind::Power, 17.0, power_fg),
                    text(if light.on { "Turn Off" } else { "Turn On" })
                        .size(access.px(type_scale::BODY))
                        .font(theme::FONT_SEMIBOLD),
                ]
                .spacing(space::S)
                .align_y(Alignment::Center)
            )
            .padding([space::M, space::XL])
            .style(theme::action_button(light.on, accent))
            .on_press(Message::ToggleLight(light.id.clone())),
            press,
        ),
    ]
    .spacing(14)
    .align_x(Alignment::Center);

    let section_label = |label: &'static str| {
        text(label)
            .size(access.px(type_scale::FOOTNOTE))
            .font(theme::FONT_SEMIBOLD)
            .color(theme::TEXT_SECONDARY)
    };

    let mut controls = column![].spacing(28).width(Length::Fill);
    if light.supports_temperature {
        let mut whites = row![].spacing(space::M);
        for (kelvin, label) in KELVIN_PRESETS {
            let selected = light.color_mode == ColorMode::Temperature
                && (light.color_temp_kelvin as i32 - kelvin as i32).abs() < 260;
            let tint = homeview_core::models::kelvin_to_rgb(kelvin);
            whites = whites.push(
                container(pressable(
                    button(
                        column![
                            text(label)
                                .size(access.px(type_scale::FOOTNOTE))
                                .font(theme::FONT_SEMIBOLD),
                            text(format!("{kelvin}K")).size(access.px(type_scale::CAPTION)),
                        ]
                        .spacing(3)
                        .width(Length::Fill)
                        .align_x(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([space::M, 6.0])
                    .style(theme::action_button(
                        selected,
                        Color::from_rgb8(tint[0], tint[1], tint[2]),
                    ))
                    .on_press(Message::SetLightKelvin(light.id.clone(), kelvin)),
                    press,
                ))
                .width(Length::FillPortion(1)),
            );
        }
        controls = controls.push(column![section_label("White"), whites].spacing(10));
    }
    if light.supports_color {
        let mut colours = row![].spacing(space::S);
        for (swatch, name) in RGB_SWATCHES {
            let selected = light.color_mode == ColorMode::Rgb && light.rgb == swatch;
            colours = colours.push(
                column![
                    pressable(
                        button(Space::new(Length::Fixed(40.0), Length::Fixed(40.0)))
                            .padding(space::S)
                            .style(theme::swatch_button(swatch, selected))
                            .on_press(Message::SetLightRgb(light.id.clone(), swatch)),
                        press,
                    ),
                    text(name)
                        .size(access.px(type_scale::CAPTION))
                        .color(if selected {
                            theme::TEXT_PRIMARY
                        } else {
                            theme::TEXT_TERTIARY
                        }),
                ]
                .spacing(space::S)
                .width(Length::FillPortion(1))
                .align_x(Alignment::Center),
            );
        }
        controls = controls.push(column![section_label("Color"), colours].spacing(12));
    }

    // A light that can only be dimmed needs no second column.
    let dims_only = !light.supports_temperature && !light.supports_color;
    let (main, width): (Element<'a, Message>, f32) = if dims_only {
        (
            container(dimmer_col)
                .width(Length::Fill)
                .center_x(Length::Fill)
                .into(),
            620.0,
        )
    } else {
        (
            row![dimmer_col, controls]
                .spacing(44)
                .align_y(Alignment::Center)
                .into(),
            880.0,
        )
    };

    modal_sheet_frame(
        column![header, main].spacing(space::XL).into(),
        width,
        access,
        Message::CloseModal,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_follow_the_name_the_owner_gave_the_light() {
        assert_eq!(icon_for_name("TV Play Gradient"), IconKind::LightStrip);
        assert_eq!(icon_for_name("Kitchen Island"), IconKind::PendantLamp);
        assert_eq!(icon_for_name("Bedside Aura"), IconKind::DeskLamp);
        assert_eq!(icon_for_name("Sofa Floor Lamp"), IconKind::LampFloor);
        assert_eq!(icon_for_name("WiZ Light A1B2"), IconKind::Lightbulb);
    }
}
