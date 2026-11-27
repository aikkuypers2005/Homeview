use homeview_core::accounts::{AccountStore, IntegrationApp};
use homeview_core::models::{HomeStateSnapshot, LightDevice};
use homeview_core::setup::LinkStatus;
use homeview_i18n::{tr, trf};
use iced::widget::{button, column, container, row, stack, text, Space};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding};

use crate::app::Message;
use crate::motion::scroll::momentum_scroll;
use crate::motion::source::source_named;
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::views::light_modal::light_icon;
use crate::views::{empty_state, modal_sheet_frame};
use crate::widgets::icon::{icon, icon_badge, IconKind};
use crate::widgets::motion::pressable;
use crate::widgets::now_playing::tappable;

const COLUMNS: usize = 4;
const SHEET_WIDTH: f32 = 1180.0;
const TILE_HEIGHT: f32 = 148.0;
/// The room list scrolls once it is taller than this.
const LIST_MAX_HEIGHT: f32 = 700.0;
const LIGHT_YELLOW: Color = Color::from_rgb(1.0, 0.8, 0.0);

/// The lighting sheet: every light grouped by room, or what to do when there are none.
pub fn view<'a>(
    snapshot: &'a HomeStateSnapshot,
    accounts: &'a AccountStore,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let lights = &snapshot.lights[..];
    let set_up = [IntegrationApp::PhilipsHue, IntegrationApp::Wiz]
        .into_iter()
        .any(|app| accounts.is_connected(app));

    let body: Element<'a, Message> = if !set_up {
        column![
            header(None, access),
            empty_state(
                IconKind::Lightbulb,
                LIGHT_YELLOW,
                tr("No Lights Yet"),
                tr("Connect a Philips Hue Bridge or WiZ lights in Settings and they appear here, grouped by room."),
                Some((
                    tr("Set Up Lights"),
                    Message::OpenAppSettings(IntegrationApp::PhilipsHue)
                )),
                access,
            ),
        ]
        .into()
    } else if lights.is_empty() {
        column![
            header(None, access),
            problems(snapshot, accounts, access),
            empty_state(
                IconKind::Lightbulb,
                theme::TEXT_TERTIARY,
                tr("No Lights Found"),
                tr("Lighting is set up, but no lights have been reported yet. Check that the lights have power and are on the same Wi-Fi as this display."),
                Some((
                    tr("Lighting Settings"),
                    Message::OpenAppSettings(IntegrationApp::PhilipsHue)
                )),
                access,
            ),
        ]
        .spacing(space::L)
        .into()
    } else {
        column![
            header(Some(lights), access),
            problems(snapshot, accounts, access),
            container(momentum_scroll(rooms(lights, access))).max_height(LIST_MAX_HEIGHT),
        ]
        .spacing(space::L)
        .width(Length::Fill)
        .into()
    };

    modal_sheet_frame(body, SHEET_WIDTH, access)
}

fn capsule<'a>(
    label: &'a str,
    prominent: bool,
    message: Message,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    pressable(
        button(
            text(label)
                .size(access.px(type_scale::BODY))
                .font(theme::FONT_SEMIBOLD),
        )
        .padding([space::M, 22.0])
        .style(theme::action_button(prominent, theme::SYSTEM_WHITE))
        .on_press(message),
        !access.reduce_motion,
    )
}

/// Title, how many lights are on, and the whole-home switches. With `lights` absent only the
/// title and Done are shown.
fn header<'a>(lights: Option<&'a [LightDevice]>, access: UiAccessSettings) -> Element<'a, Message> {
    let mut title = column![text(tr("Lighting"))
        .size(access.px(type_scale::TITLE - 4.0))
        .font(theme::FONT_BOLD)
        .color(theme::TEXT_PRIMARY)]
    .spacing(2);
    let mut bar = row![icon_badge(
        IconKind::Lightbulb,
        48.0,
        24.0,
        Color::from_rgb(0.10, 0.08, 0.0),
        LIGHT_YELLOW,
    )]
    .spacing(space::M)
    .align_y(Alignment::Center);

    if let Some(lights) = lights {
        let on_count = lights.iter().filter(|l| l.on).count();
        title = title.push(
            text(trf!(
                "{on} of {total} on",
                on = on_count,
                total = lights.len()
            ))
            .size(access.px(type_scale::FOOTNOTE))
            .color(theme::TEXT_SECONDARY),
        );
        bar = bar
            .push(title)
            .push(Space::with_width(Length::Fill))
            .push(capsule(
                tr("All On"),
                false,
                Message::SetRoomPower("All".to_string(), true),
                access,
            ))
            .push(capsule(
                tr("All Off"),
                false,
                Message::SetRoomPower("All".to_string(), false),
                access,
            ));
    } else {
        bar = bar.push(title).push(Space::with_width(Length::Fill));
    }
    bar.push(capsule(tr("Done"), true, Message::CloseModal, access))
        .into()
}

/// One line per lighting system that is set up but cannot be reached, with the reason.
fn problems<'a>(
    snapshot: &'a HomeStateSnapshot,
    accounts: &'a AccountStore,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut lines = column![].spacing(space::S);
    for app in [IntegrationApp::PhilipsHue, IntegrationApp::Wiz] {
        if !accounts.is_connected(app) {
            continue;
        }
        if let LinkStatus::Offline(reason) = snapshot.link(app) {
            lines = lines.push(
                container(
                    row![
                        icon(IconKind::Wifi, 18.0, theme::SYSTEM_ORANGE),
                        text(format!("{}: {reason}", app.title()))
                            .size(access.px(type_scale::FOOTNOTE))
                            .color(theme::TEXT_PRIMARY),
                    ]
                    .spacing(space::M)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([space::M, space::L])
                .style(|_theme| container::Style {
                    background: Some(Background::Color(Color {
                        a: 0.14,
                        ..theme::SYSTEM_ORANGE
                    })),
                    border: Border {
                        radius: theme::radius::CONTROL.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }),
            );
        }
    }
    lines.into()
}

/// Every room as a heading with its own switch, followed by its lights.
fn rooms<'a>(lights: &'a [LightDevice], access: UiAccessSettings) -> Element<'a, Message> {
    // The list arrives sorted by room, so each room's lights are next to each other.
    let mut sections = column![].spacing(space::XL).padding(Padding {
        right: space::M,
        ..Padding::ZERO
    });
    for group in lights.chunk_by(|a, b| a.room == b.room) {
        let room = group[0].room.as_str();
        let on_count = group.iter().filter(|l| l.on).count();
        let any_on = on_count > 0;

        let heading = row![
            text(room)
                .size(access.px(type_scale::HEADLINE))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::TEXT_PRIMARY),
            text(match on_count {
                0 => tr("All off").to_string(),
                n if n == group.len() => tr("All on").to_string(),
                n => trf!("{count} on", count = n),
            })
            .size(access.px(type_scale::FOOTNOTE))
            .color(theme::TEXT_SECONDARY),
            Space::with_width(Length::Fill),
            button(
                text(if any_on {
                    tr("Turn Off")
                } else {
                    tr("Turn On")
                })
                .size(access.px(type_scale::FOOTNOTE))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::SYSTEM_BLUE),
            )
            .padding([space::S, space::M])
            .style(theme::settings_nav_back_button)
            .on_press(Message::SetRoomPower(room.to_string(), !any_on)),
        ]
        .spacing(space::M)
        .align_y(Alignment::Center);

        let mut grid = column![].spacing(space::L);
        for chunk in group.chunks(COLUMNS) {
            let mut tiles = row![]
                .spacing(space::L)
                .height(Length::Fixed(access.px(TILE_HEIGHT)));
            for light in chunk {
                tiles = tiles.push(light_tile(light, access));
            }
            for _ in chunk.len()..COLUMNS {
                tiles = tiles.push(Space::with_width(Length::FillPortion(1)));
            }
            grid = grid.push(tiles);
        }
        sections = sections.push(column![heading, grid].spacing(space::M));
    }
    sections.into()
}

/// One light: tap the tile to switch it, tap the corner button to adjust it.
fn light_tile<'a>(light: &'a LightDevice, access: UiAccessSettings) -> Element<'a, Message> {
    let rgb = light.display_rgb();
    let glow = Color::from_rgb8(rgb[0], rgb[1], rgb[2]);
    let lit = light.on && light.reachable;
    let (icon_fg, badge_bg) = if lit {
        (glow, Color { a: 0.20, ..glow })
    } else {
        (theme::TEXT_TERTIARY, Color::from_rgba(1.0, 1.0, 1.0, 0.06))
    };

    let badge = container(icon(light_icon(light), 24.0, icon_fg))
        .width(Length::Fixed(44.0))
        .height(Length::Fixed(44.0))
        .center_x(Length::Fixed(44.0))
        .center_y(Length::Fixed(44.0))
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
        tr("Not responding").to_string()
    } else if light.on {
        trf!("On · {percent}%", percent = light.brightness)
    } else {
        tr("Off").to_string()
    };

    let content = column![
        badge,
        Space::with_height(Length::Fill),
        text(&light.name)
            .size(access.px(type_scale::BODY))
            .font(theme::FONT_SEMIBOLD)
            .color(if light.reachable {
                theme::TEXT_PRIMARY
            } else {
                theme::TEXT_SECONDARY
            })
            .wrapping(text::Wrapping::None),
        text(state)
            .size(access.px(type_scale::FOOTNOTE))
            .color(if light.reachable {
                theme::TEXT_SECONDARY
            } else {
                theme::SYSTEM_ORANGE
            }),
    ]
    .spacing(2);

    let tile_style = theme::light_tile_button(lit, rgb, access.high_contrast);
    let body = container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(space::L)
        .clip(true)
        .style(move |theme| {
            let look = tile_style(theme, button::Status::Active);
            container::Style {
                background: look.background,
                border: look.border,
                shadow: look.shadow,
                text_color: Some(look.text_color),
            }
        });
    // Not a button: a finger that lands on a tile and drags must scroll the list.
    let tile = tappable(
        body,
        Message::ToggleLight(light.id.clone()),
        20.0,
        !access.reduce_motion,
    );

    // The adjust button sits on top, so pressing it does not also switch the light. The
    // light's own card grows out of the whole tile.
    source_named(
        "light_tile",
        container(stack![
            tile,
            container(adjust)
                .width(Length::Fill)
                .padding(space::L)
                .align_x(Alignment::End),
        ])
        .width(Length::FillPortion(1))
        .height(Length::Fill),
    )
}

// ---- The lights card on the Home Screen ------------------------------------------------------

/// Tiles across the Home Screen card. Two rows show without scrolling.
const HOME_COLUMNS: usize = 4;
const HOME_TILE_HEIGHT: f32 = 156.0;

/// The lights on the Home Screen: every light of every make on one card, in the same order as
/// the full list (by room, then by name). Tap a tile to switch a light, its corner button to
/// adjust it, and By Room for the full list. More lights than fit are reached by scrolling.
pub fn home_card<'a>(lights: &'a [LightDevice], access: UiAccessSettings) -> Element<'a, Message> {
    let on_count = lights.iter().filter(|light| light.on).count();
    let summary = match (lights.len(), on_count) {
        (0, _) => tr("None set up").to_string(),
        (_, 0) => tr("All off").to_string(),
        (total, on) => trf!("{on} of {total} on", on = on, total = total),
    };
    let mut header = row![
        icon_badge(
            IconKind::Lightbulb,
            44.0,
            22.0,
            Color::from_rgb(0.10, 0.08, 0.0),
            LIGHT_YELLOW,
        ),
        column![
            text(tr("Lights"))
                .size(access.px(type_scale::HEADLINE + 2.0))
                .font(theme::FONT_BOLD)
                .color(theme::TEXT_PRIMARY),
            text(summary)
                .size(access.px(type_scale::FOOTNOTE))
                .color(theme::TEXT_SECONDARY),
        ]
        .spacing(2),
        Space::with_width(Length::Fill),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center);

    let body: Element<'a, Message> = if lights.is_empty() {
        container(
            column![
                text(tr(
                    "Connect a Philips Hue Bridge or WiZ lights in Settings and they appear here."
                ))
                .size(access.px(type_scale::BODY))
                .color(theme::TEXT_SECONDARY),
                capsule(
                    tr("Set Up Lights"),
                    true,
                    Message::OpenAppSettings(IntegrationApp::PhilipsHue),
                    access,
                ),
            ]
            .spacing(space::L)
            .align_x(Alignment::Center),
        )
        .center(Length::Fill)
        .into()
    } else {
        if on_count > 0 {
            header = header.push(capsule(
                tr("All Off"),
                false,
                Message::SetRoomPower("All".to_string(), false),
                access,
            ));
        }
        // The full list grows out of this button.
        header = header.push(source_named(
            "home_lights_by_room",
            capsule(tr("By Room"), false, Message::OpenLightsOverview, access),
        ));

        let mut grid = column![].spacing(space::M);
        for chunk in lights.chunks(HOME_COLUMNS) {
            let mut tiles = row![]
                .spacing(space::M)
                .height(Length::Fixed(access.px(HOME_TILE_HEIGHT)));
            for light in chunk {
                tiles = tiles.push(light_tile(light, access));
            }
            for _ in chunk.len()..HOME_COLUMNS {
                tiles = tiles.push(Space::with_width(Length::FillPortion(1)));
            }
            grid = grid.push(tiles);
        }
        momentum_scroll(grid).height(Length::Fill).into()
    };

    container(column![header, body].spacing(space::L))
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(space::XL)
        .style(theme::dark_matte_panel(access.high_contrast))
        .into()
}
