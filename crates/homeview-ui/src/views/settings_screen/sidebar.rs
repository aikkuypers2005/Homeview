//! The left-hand column of Settings: the way back, search, and the list of panes.

use homeview_core::accounts::IntegrationApp;
use homeview_i18n::tr;
use iced::widget::{button, column, container, row, text, Space};
use iced::{Alignment, Color, Element, Length, Padding};

use super::rows::{activity, card, dot, hairline, section};
use super::status::{set_up_summary, AppStatus};
use super::{app_visuals, Context, SettingsPane};
use crate::app::Message;
use crate::motion::scroll::momentum_scroll;
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::widgets::icon::{app_squircle_badge, icon, IconKind};
use crate::widgets::motion::pressable;

const SIDEBAR_WIDTH: f32 = 428.0;
/// Side of the coloured icon square at the start of each row.
const BADGE: f32 = 32.0;
/// Where the hairline between two rows starts, so it lines up with the row titles.
const HAIRLINE_INSET: f32 = 4.0 + space::M + BADGE + space::M;

/// The system panes in the order they are listed, each with its icon, icon colour and the
/// extra words that search should find it by.
fn system_panes() -> [(SettingsPane, IconKind, Color, &'static str); 5] {
    [
        (
            SettingsPane::General,
            IconKind::Gear,
            Color::from_rgb(0.557, 0.557, 0.576),
            tr("about name version clock time 24-hour accessibility motion contrast text"),
        ),
        (
            SettingsPane::WifiNetwork,
            IconKind::Wifi,
            Color::from_rgb(0.039, 0.518, 1.0),
            tr("wi-fi wifi ip address phone setup page port"),
        ),
        (
            SettingsPane::DisplayBrightness,
            IconKind::SunBrightness,
            Color::from_rgb(0.039, 0.518, 1.0),
            tr("backlight dim idle screen"),
        ),
        (
            SettingsPane::SoundsChime,
            IconKind::SpeakerWave,
            Color::from_rgb(1.0, 0.176, 0.333),
            tr("doorbell ring volume test"),
        ),
        (
            SettingsPane::ClimateSensors,
            IconKind::Thermometer,
            Color::from_rgb(1.0, 0.624, 0.039),
            tr("temperature thermostat celsius fahrenheit unit"),
        ),
    ]
}

/// True when a row should stay in the list for what has been typed into search.
fn matches_search(query: &str, title: &str, keywords: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || title.to_lowercase().contains(&query)
        || keywords.to_lowercase().contains(&query)
}

/// Draws the sidebar: Home button, title, search, the device card and the pane lists.
pub(super) fn view<'a>(ctx: Context<'a>) -> Element<'a, Message> {
    let access = ctx.access;

    let back = pressable(
        button(
            row![
                icon(IconKind::ChevronLeft, 20.0, theme::SYSTEM_BLUE),
                text(tr("Home"))
                    .size(access.px(type_scale::BODY))
                    .font(theme::FONT_SEMIBOLD)
                    .color(theme::SYSTEM_BLUE),
            ]
            .spacing(space::XS)
            .align_y(Alignment::Center),
        )
        .padding([space::M, space::M])
        .style(theme::settings_nav_back_button)
        .on_press(Message::CloseSettings),
        !access.reduce_motion,
    );

    let title = text(tr("Settings"))
        .size(access.px(type_scale::LARGE_TITLE))
        .font(theme::FONT_BOLD)
        .color(theme::TEXT_PRIMARY);

    let search = crate::views::search_field(
        tr("Search"),
        ctx.search,
        crate::views::keyboard::KeyboardTarget::SettingsSearch,
        access.keyboard,
        Message::SettingsSearchChanged,
        access.px(type_scale::BODY),
        [space::M, 14.0],
        Length::Fill,
        theme::settings_search_input,
    );

    let system_rows: Vec<Element<'a, Message>> = system_panes()
        .into_iter()
        .filter(|(pane, _, _, keywords)| matches_search(ctx.search, pane.title(), keywords))
        .map(|(pane, glyph, tint, _)| {
            // Software Update lives inside General.
            let selected = ctx.pane == pane
                || (pane == SettingsPane::General
                    && matches!(
                        ctx.pane,
                        SettingsPane::SoftwareUpdate | SettingsPane::Language
                    ));
            let trailing: Option<Element<'a, Message>> = match pane {
                // A waiting update shows as a red badge, as on an iPad.
                SettingsPane::General if ctx.system.badge() => Some(update_badge(access)),
                SettingsPane::WifiNetwork => ctx.system.wifi.connected().map(|network| {
                    text(network.name.clone())
                        .size(access.px(type_scale::FOOTNOTE))
                        .color(if selected {
                            Color::WHITE
                        } else {
                            theme::IOS_GRAY
                        })
                        .into()
                }),
                _ => None,
            };
            pane_row(
                pane,
                app_squircle_badge(glyph, BADGE, 18.0, Color::WHITE, tint),
                trailing,
                selected,
                access,
            )
        })
        .collect();

    let app_rows: Vec<Element<'a, Message>> = IntegrationApp::ALL
        .into_iter()
        .filter(|app| matches_search(ctx.search, app.title(), app.subtitle()))
        .map(|app| {
            let pane = SettingsPane::App(app);
            let selected = ctx.pane == pane;
            let (glyph, foreground, background) = app_visuals(app);
            let status = AppStatus::of(&ctx.snapshot.link(app), ctx.accounts.is_connected(app));
            pane_row(
                pane,
                app_squircle_badge(glyph, BADGE, 18.0, foreground, background),
                Some(status_mark(status, selected, access)),
                selected,
                access,
            )
        })
        .collect();

    let mut list = column![].spacing(space::XL).width(Length::Fill);
    if ctx.search.trim().is_empty() {
        list = list.push(device_card(ctx));
    }
    if system_rows.is_empty() && app_rows.is_empty() {
        list = list.push(
            container(
                text(tr("No Results"))
                    .size(access.px(type_scale::BODY))
                    .color(theme::IOS_GRAY),
            )
            .width(Length::Fill)
            .center_x(Length::Fill)
            .padding(space::XL),
        );
    }
    if !system_rows.is_empty() {
        list = list.push(row_list(system_rows, access));
    }
    if !app_rows.is_empty() {
        list = list.push(section(
            Some(tr("Integrations")),
            row_list(app_rows, access),
            None,
            access,
        ));
    }

    container(
        column![
            row![back, Space::with_width(Length::Fill)],
            title,
            search,
            momentum_scroll(list).height(Length::Fill),
        ]
        .spacing(space::L)
        .padding(Padding {
            top: space::L,
            right: 20.0,
            bottom: space::XL,
            left: 20.0,
        })
        .height(Length::Fill),
    )
    .width(Length::Fixed(SIDEBAR_WIDTH))
    .height(Length::Fill)
    .style(theme::settings_sidebar_surface(access.high_contrast))
    .into()
}

/// The red "1" that says an update is waiting.
fn update_badge<'a>(access: UiAccessSettings) -> Element<'a, Message> {
    container(
        text("1")
            .size(access.px(type_scale::CAPTION))
            .font(theme::FONT_BOLD)
            .color(Color::WHITE),
    )
    .center(Length::Fixed(22.0))
    .style(|_theme| container::Style {
        background: Some(iced::Background::Color(theme::SYSTEM_RED)),
        border: iced::Border {
            radius: 11.0.into(),
            ..iced::Border::default()
        },
        ..container::Style::default()
    })
    .into()
}

/// The card at the top: this display's name and how many integrations are set up.
/// Tapping it opens General.
fn device_card<'a>(ctx: Context<'a>) -> Element<'a, Message> {
    let access = ctx.access;
    card(
        button(
            row![
                crate::widgets::logo::logo(52.0),
                column![
                    text(&ctx.prefs.device_name)
                        .size(access.px(type_scale::HEADLINE))
                        .font(theme::FONT_SEMIBOLD)
                        .color(theme::TEXT_PRIMARY),
                    text(set_up_summary(ctx.accounts.connected_count()))
                        .size(access.px(type_scale::FOOTNOTE))
                        .color(theme::IOS_GRAY),
                ]
                .spacing(2)
                .width(Length::Fill),
            ]
            .spacing(14)
            .align_y(Alignment::Center),
        )
        .padding([space::M, space::M])
        .width(Length::Fill)
        .style(theme::settings_sidebar_row(false))
        .on_press(Message::SelectSettingsPane(SettingsPane::General)),
        space::XS,
        access,
    )
}

/// A card of sidebar rows with hairlines between them.
fn row_list<'a>(rows: Vec<Element<'a, Message>>, access: UiAccessSettings) -> Element<'a, Message> {
    let mut stacked = column![].width(Length::Fill);
    for (idx, pane_row) in rows.into_iter().enumerate() {
        if idx > 0 {
            stacked = stacked.push(hairline(HAIRLINE_INSET));
        }
        stacked = stacked.push(pane_row);
    }
    card(stacked, space::XS, access)
}

/// One row of the sidebar: icon, pane title, an optional status mark and a chevron. The
/// selected row is filled blue.
fn pane_row<'a>(
    pane: SettingsPane,
    badge: Element<'a, Message>,
    mark: Option<Element<'a, Message>>,
    selected: bool,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut content = row![
        badge,
        text(pane.title())
            .size(access.px(type_scale::BODY))
            .font(if selected {
                theme::FONT_SEMIBOLD
            } else {
                theme::FONT_REGULAR
            })
            .color(Color::WHITE)
            .width(Length::Fill),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center);
    if let Some(mark) = mark {
        content = content.push(mark);
    }
    content = content.push(icon(
        IconKind::ChevronRight,
        15.0,
        on_row(theme::IOS_GRAY, selected),
    ));

    button(content)
        .padding([space::M, space::M])
        .width(Length::Fill)
        .style(theme::settings_sidebar_row(selected))
        .on_press(Message::SelectSettingsPane(pane))
        .into()
}

/// A colour for small things on a sidebar row: grey normally, near-white on the blue of the
/// selected row.
fn on_row(color: Color, selected: bool) -> Color {
    if selected {
        Color::from_rgba(1.0, 1.0, 1.0, 0.85)
    } else {
        color
    }
}

/// What an integration's row shows about its state: a green dot when connected, an orange
/// dot when it cannot be reached, a spinner while connecting, and "Set Up" when there is
/// nothing saved yet.
fn status_mark<'a>(
    status: AppStatus,
    selected: bool,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    // On the blue of the selected row a white ring keeps the dot's colour readable.
    let ring = selected.then_some(Color::WHITE);
    match status {
        AppStatus::NotSetUp => text(tr("Set Up"))
            .size(access.px(type_scale::FOOTNOTE))
            .color(on_row(theme::IOS_GRAY, selected))
            .into(),
        AppStatus::Connecting => activity(16.0, on_row(theme::IOS_GRAY, selected), access),
        AppStatus::Connected | AppStatus::NotReachable => dot(10.0, status.tint(), ring),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_search_keeps_every_row() {
        assert!(matches_search("", "General", "about"));
        assert!(matches_search("   ", "General", "about"));
    }

    #[test]
    fn search_looks_in_titles_and_keywords_whatever_the_case() {
        assert!(matches_search("gen", "General", ""));
        assert!(matches_search("LIGHT", "Philips Hue", "Lighting"));
        assert!(matches_search(
            " doorbell ",
            "Sounds & Chime",
            "doorbell ring"
        ));
        assert!(!matches_search("spotify", "Sonos", "Soundbar"));
    }

    #[test]
    fn every_system_pane_can_be_found_by_its_own_title() {
        for (pane, _, _, keywords) in system_panes() {
            assert!(matches_search(pane.title(), pane.title(), keywords));
        }
    }
}
