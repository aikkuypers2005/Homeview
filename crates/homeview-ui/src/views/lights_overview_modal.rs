use homeview_core::models::LightDevice;
use iced::widget::{button, column, row, text, Space};
use iced::{Alignment, Color, Element, Length};

use crate::app::Message;
use crate::theme::{self, UiAccessSettings};
use crate::views::modal_sheet_frame;
use crate::widgets::icon::{icon, icon_badge, IconKind};

pub fn view<'a>(lights: &'a [LightDevice], access: UiAccessSettings) -> Element<'a, Message> {
    let on_count = lights.iter().filter(|l| l.on).count();

    let header = row![
        icon_badge(
            IconKind::Lightbulb,
            46.0,
            22.0,
            Color::from_rgb(0.10, 0.08, 0.0),
            Color::from_rgb8(255, 204, 0),
        ),
        column![
            text("Lighting")
                .size(access.px(24.0))
                .font(theme::FONT_BOLD)
                .color(theme::TEXT_PRIMARY),
            text(format!(
                "{} of {} Philips Hue & WiZ lights active",
                on_count,
                lights.len()
            ))
            .size(access.px(14.0))
            .color(theme::TEXT_SECONDARY),
        ]
        .spacing(2),
        Space::with_width(Length::Fill),
        button(
            text("All On")
                .size(access.px(14.0))
                .font(theme::FONT_SEMIBOLD)
        )
        .padding([12, 20])
        .style(theme::action_button(false, theme::SYSTEM_WHITE))
        .on_press(Message::SetRoomPower("All".to_string(), true)),
        button(
            text("All Off")
                .size(access.px(14.0))
                .font(theme::FONT_SEMIBOLD)
        )
        .padding([12, 20])
        .style(theme::action_button(false, theme::SYSTEM_WHITE))
        .on_press(Message::SetRoomPower("All".to_string(), false)),
        button(
            text("Done")
                .size(access.px(15.0))
                .font(theme::FONT_SEMIBOLD)
        )
        .padding([12, 26])
        .style(theme::action_button(true, theme::SYSTEM_WHITE))
        .on_press(Message::CloseModal),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let mut grid = column![].spacing(14);
    for chunk in lights.chunks(3) {
        let mut r = row![].spacing(14).height(Length::Fixed(164.0));
        for light in chunk {
            r = r.push(build_tile(light, access));
        }
        for _ in chunk.len()..3 {
            r = r.push(Space::with_width(Length::FillPortion(1)));
        }
        grid = grid.push(r);
    }

    let body = column![header, grid].spacing(22).width(Length::Fill);
    modal_sheet_frame(body.into(), 880.0, access, Message::CloseModal)
}

fn build_tile<'a>(light: &'a LightDevice, access: UiAccessSettings) -> Element<'a, Message> {
    let icon_kind = if light.id.contains("desk") || light.id.contains("bloom") {
        IconKind::DeskLamp
    } else if light.id.contains("pendant") {
        IconKind::PendantLamp
    } else if light.id.contains("sofa") {
        IconKind::LampFloor
    } else {
        IconKind::Lightbulb
    };

    let icon_color = if light.on {
        let rgb = light.display_rgb();
        Color::from_rgb8(rgb[0], rgb[1].min(210), rgb[2])
    } else {
        Color::from_rgb8(92, 122, 138)
    };

    let title_col = if light.on {
        theme::FAV_ACTIVE_TITLE
    } else {
        theme::FAV_INACTIVE_TITLE
    };
    let sub_col = if light.on {
        theme::FAV_ACTIVE_SUB
    } else {
        theme::FAV_INACTIVE_SUB
    };

    let short_name = light
        .name
        .strip_prefix(&format!("{} ", light.room))
        .unwrap_or(&light.name);

    let content = column![
        row![
            icon(icon_kind, 28.0, icon_color),
            Space::with_width(Length::Fill),
            button(icon(IconKind::Sliders, 15.0, sub_col))
                .padding(8)
                .style(theme::tile_corner_tune_button(light.on))
                .on_press(Message::OpenLightModal(light.id.clone())),
        ]
        .align_y(Alignment::Center),
        Space::with_height(Length::Fill),
        text(format!("{} · {}", light.room, light.backend.badge_label()))
            .size(access.px(13.0))
            .color(sub_col),
        text(short_name)
            .size(access.px(16.0))
            .font(theme::FONT_BOLD)
            .color(title_col),
        text(if light.on {
            format!("{}%", light.brightness)
        } else {
            "Off".to_string()
        })
        .size(access.px(14.0))
        .font(theme::FONT_SEMIBOLD)
        .color(sub_col),
    ]
    .spacing(2)
    .height(Length::Fill);

    button(content)
        .width(Length::FillPortion(1))
        .height(Length::Fill)
        .padding([14, 16])
        .style(theme::homekit_favourite_tile(
            light.on,
            access.high_contrast,
        ))
        .on_press(Message::ToggleLight(light.id.clone()))
        .into()
}
