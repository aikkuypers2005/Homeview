use homeview_core::models::LightDevice;
use iced::widget::{button, column, container, row, text, Space};
use iced::{Alignment, Background, Border, Color, Element, Length};

use crate::app::Message;
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::views::modal_sheet_frame;
use crate::widgets::icon::{icon, icon_badge, IconKind};

const COLUMNS: usize = 3;

pub fn view<'a>(
    snapshot: &'a homeview_core::models::HomeStateSnapshot,
    _accounts: &'a homeview_core::accounts::AccountStore,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let lights = &snapshot.lights[..];
    let on_count = lights.iter().filter(|l| l.on).count();

    let header_button = |label: &'static str, prominent: bool, message: Message| {
        button(
            text(label)
                .size(access.px(type_scale::BODY))
                .font(theme::FONT_SEMIBOLD),
        )
        .padding([space::M, 22.0])
        .style(theme::action_button(prominent, theme::SYSTEM_WHITE))
        .on_press(message)
    };

    let header = row![
        icon_badge(
            IconKind::Lightbulb,
            48.0,
            24.0,
            Color::from_rgb(0.10, 0.08, 0.0),
            Color::from_rgb8(255, 204, 0),
        ),
        column![
            text("Lighting")
                .size(access.px(24.0))
                .font(theme::FONT_BOLD)
                .color(theme::TEXT_PRIMARY),
            text(format!("{on_count} of {} on", lights.len()))
                .size(access.px(type_scale::FOOTNOTE))
                .color(theme::TEXT_SECONDARY),
        ]
        .spacing(2),
        Space::with_width(Length::Fill),
        header_button(
            "All On",
            false,
            Message::SetRoomPower("All".to_string(), true)
        ),
        header_button(
            "All Off",
            false,
            Message::SetRoomPower("All".to_string(), false)
        ),
        header_button("Done", true, Message::CloseModal),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center);

    let mut grid = column![].spacing(space::L);
    for chunk in lights.chunks(COLUMNS) {
        let mut tiles = row![]
            .spacing(space::L)
            .height(Length::Fixed(access.px(168.0)));
        for light in chunk {
            tiles = tiles.push(light_tile(light, access));
        }
        for _ in chunk.len()..COLUMNS {
            tiles = tiles.push(Space::with_width(Length::FillPortion(1)));
        }
        grid = grid.push(tiles);
    }

    let body = column![header, grid].spacing(space::XL).width(Length::Fill);
    modal_sheet_frame(body.into(), 920.0, access, Message::CloseModal)
}

fn light_icon(light: &LightDevice) -> IconKind {
    if light.id.contains("desk") || light.id.contains("bloom") {
        IconKind::DeskLamp
    } else if light.id.contains("pendant") {
        IconKind::PendantLamp
    } else if light.id.contains("sofa") {
        IconKind::LampFloor
    } else {
        IconKind::Lightbulb
    }
}

/// One light: tap the tile to switch it, tap the corner button to adjust it.
fn light_tile<'a>(light: &'a LightDevice, access: UiAccessSettings) -> Element<'a, Message> {
    let rgb = light.display_rgb();
    let glow = Color::from_rgb8(rgb[0], rgb[1], rgb[2]);
    let (icon_fg, badge_bg) = if light.on {
        (glow, Color { a: 0.20, ..glow })
    } else {
        (theme::TEXT_TERTIARY, Color::from_rgba(1.0, 1.0, 1.0, 0.06))
    };

    let badge = container(icon(light_icon(light), 26.0, icon_fg))
        .width(Length::Fixed(48.0))
        .height(Length::Fixed(48.0))
        .center_x(Length::Fixed(48.0))
        .center_y(Length::Fixed(48.0))
        .style(move |_theme| container::Style {
            background: Some(Background::Color(badge_bg)),
            border: Border {
                radius: 999.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        });

    let adjust = button(
        container(icon(IconKind::Sliders, 18.0, theme::TEXT_SECONDARY))
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(44.0))
    .height(Length::Fixed(44.0))
    .padding(0)
    .style(theme::circular_ghost_button)
    .on_press(Message::OpenLightModal(light.id.clone()));

    let state = if !light.reachable {
        "No response".to_string()
    } else if light.on {
        format!("{} · {}%", light.room, light.brightness)
    } else {
        format!("{} · Off", light.room)
    };

    let content = column![
        row![badge, Space::with_width(Length::Fill), adjust].align_y(Alignment::Start),
        Space::with_height(Length::Fill),
        text(&light.name)
            .size(access.px(type_scale::BODY))
            .font(theme::FONT_SEMIBOLD)
            .color(if light.on {
                theme::TEXT_PRIMARY
            } else {
                theme::TEXT_SECONDARY
            }),
        text(state)
            .size(access.px(type_scale::FOOTNOTE))
            .color(theme::TEXT_SECONDARY),
    ]
    .spacing(space::XS)
    .height(Length::Fill);

    button(content)
        .width(Length::FillPortion(1))
        .height(Length::Fill)
        .padding(space::L)
        .style(theme::light_tile_button(
            light.on,
            rgb,
            access.high_contrast,
        ))
        .on_press(Message::ToggleLight(light.id.clone()))
        .into()
}
