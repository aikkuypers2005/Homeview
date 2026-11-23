//! The full-screen Settings view: a sidebar of panes and the selected pane's detail.

mod app_pane;
mod rows;
mod system_panes;

use app_pane::build_app_detail_pane;
use rows::indented_hairline;
use system_panes::{
    build_climate_pane, build_display_pane, build_general_pane, build_sounds_pane, build_wifi_pane,
};

use std::collections::HashMap;

use homeview_core::accounts::{AccountStore, IntegrationApp, PairingSession, SystemPreferences};
use homeview_core::models::HomeStateSnapshot;
use iced::widget::{button, column, container, image, row, scrollable, text, Space};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding};

use crate::app::Message;
use crate::theme::{self, UiAccessSettings};
use crate::widgets::icon::{app_squircle_badge, icon, IconKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPane {
    General,
    WifiNetwork,
    DisplayBrightness,
    SoundsChime,
    ClimateSensors,
    App(IntegrationApp),
}

impl SettingsPane {
    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::WifiNetwork => "Network & Setup",
            Self::DisplayBrightness => "Display & Brightness",
            Self::SoundsChime => "Sounds & Chime",
            Self::ClimateSensors => "Climate & Sensors",
            Self::App(app) => app.title(),
        }
    }
}

pub fn app_visuals(app: IntegrationApp) -> (IconKind, Color, Color) {
    match app {
        IntegrationApp::Spotify => (
            IconKind::SpotifyWaves,
            Color::from_rgb8(8, 18, 10),
            Color::from_rgb8(30, 215, 96),
        ),
        IntegrationApp::Sonos => (
            IconKind::HomePod,
            Color::WHITE,
            Color::from_rgb8(44, 44, 48),
        ),
        IntegrationApp::Eufy => (
            IconKind::Video,
            Color::WHITE,
            Color::from_rgb8(10, 132, 255),
        ),
        IntegrationApp::PhilipsHue => (
            IconKind::Lightbulb,
            Color::from_rgb8(26, 18, 0),
            Color::from_rgb8(255, 204, 0),
        ),
        IntegrationApp::Wiz => (
            IconKind::Sparkles,
            Color::WHITE,
            Color::from_rgb8(50, 173, 230),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
/// Everything the Settings screen draws from.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub pane: SettingsPane,
    pub search: &'a str,
    pub accounts: &'a AccountStore,
    pub qr_sessions: &'a HashMap<IntegrationApp, (PairingSession, image::Handle)>,
    /// Where each integration's search or connection attempt has got to.
    pub setup: &'a HashMap<IntegrationApp, homeview_core::setup::SetupState>,
    pub confirm_sign_out: Option<IntegrationApp>,
    pub prefs: &'a SystemPreferences,
    pub snapshot: &'a HomeStateSnapshot,
    /// The sample home is showing (--demo); nothing here is a real device.
    pub demo: bool,
    /// 0.0 to 1.0 as a newly chosen pane settles into place; 1.0 when nothing is moving.
    pub pane_progress: f32,
    pub access: UiAccessSettings,
}

pub fn view<'a>(ctx: Context<'a>) -> Element<'a, Message> {
    let Context {
        pane: selected_pane,
        search: search_query,
        accounts,
        qr_sessions,
        confirm_sign_out,
        prefs,
        snapshot,
        access,
        ..
    } = ctx;
    let hub_qr: Option<&'a (String, image::Handle)> = None;
    let dev_mode = false;
    let sidebar = build_sidebar(selected_pane, search_query, accounts, prefs, access);
    let divider =
        container(Space::new(Length::Fixed(1.0), Length::Fill)).style(|_theme| container::Style {
            background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.10))),
            ..container::Style::default()
        });
    let detail = build_detail_pane(
        selected_pane,
        accounts,
        qr_sessions,
        hub_qr,
        dev_mode,
        confirm_sign_out,
        prefs,
        snapshot,
        access,
    );

    row![sidebar, divider, detail]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn build_sidebar<'a>(
    selected_pane: SettingsPane,
    search_query: &'a str,
    accounts: &'a AccountStore,
    prefs: &'a SystemPreferences,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let nav_back = button(
        row![
            icon(IconKind::ChevronLeft, 20.0, theme::SYSTEM_BLUE),
            text("Home")
                .size(access.px(17.0))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::SYSTEM_BLUE),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .padding([8, 10])
    .style(theme::settings_nav_back_button)
    .on_press(Message::CloseSettings);

    let title = text("Settings")
        .size(access.px(theme::type_scale::LARGE_TITLE))
        .font(theme::FONT_BOLD)
        .color(Color::WHITE);

    let search_box = crate::views::search_field(
        "Search",
        search_query,
        crate::views::keyboard::KeyboardTarget::SettingsSearch,
        access.keyboard,
        Message::SettingsSearchChanged,
        access.px(15.0),
        [11, 14],
        Length::Fill,
        theme::settings_search_input,
    );

    let connected_total = accounts.connected_count();
    let hub_selected = selected_pane == SettingsPane::General && search_query.trim().is_empty();
    let hub_card = container(
        button(
            row![
                app_squircle_badge(
                    IconKind::HouseAmber,
                    48.0,
                    28.0,
                    Color::WHITE,
                    Color::from_rgb8(42, 42, 46),
                ),
                column![
                    text(&prefs.device_name)
                        .size(access.px(17.0))
                        .font(theme::FONT_SEMIBOLD)
                        .color(Color::WHITE),
                    text(format!("{connected_total} of 5 Integrations Set Up"))
                        .size(access.px(13.0))
                        .color(if hub_selected {
                            Color::from_rgba(1.0, 1.0, 1.0, 0.85)
                        } else {
                            theme::IOS_GRAY
                        }),
                ]
                .spacing(2)
                .width(Length::Fill),
                icon(
                    IconKind::ChevronRight,
                    16.0,
                    if hub_selected {
                        Color::WHITE
                    } else {
                        theme::IOS_GRAY
                    },
                ),
            ]
            .spacing(14)
            .align_y(Alignment::Center),
        )
        .padding([12, 14])
        .width(Length::Fill)
        .style(theme::settings_sidebar_row(false))
        .on_press(Message::SelectSettingsPane(SettingsPane::General)),
    )
    .padding(4)
    .width(Length::Fill)
    .style(theme::settings_inset_group(access.high_contrast));

    let q = search_query.trim().to_ascii_lowercase();
    let matches_q = |label: &str, extra: &str| -> bool {
        q.is_empty()
            || label.to_ascii_lowercase().contains(&q)
            || extra.to_ascii_lowercase().contains(&q)
    };

    let system_defs: [(SettingsPane, IconKind, Color, &str); 5] = [
        (
            SettingsPane::General,
            IconKind::Gear,
            Color::from_rgb8(142, 142, 147),
            "about time version pi",
        ),
        (
            SettingsPane::WifiNetwork,
            IconKind::Wifi,
            Color::from_rgb8(10, 132, 255),
            "lan ip qr portal network",
        ),
        (
            SettingsPane::DisplayBrightness,
            IconKind::SunBrightness,
            Color::from_rgb8(10, 132, 255),
            "backlight contrast text motion",
        ),
        (
            SettingsPane::SoundsChime,
            IconKind::SpeakerWave,
            Color::from_rgb8(255, 45, 85),
            "speaker doorbell ring volume audio",
        ),
        (
            SettingsPane::ClimateSensors,
            IconKind::Thermometer,
            Color::from_rgb8(255, 159, 10),
            "temperature celsius fahrenheit ds18b20",
        ),
    ];

    let mut sys_rows: Vec<Element<'a, Message>> = Vec::new();
    for (pane, ic, badge_bg, keywords) in system_defs {
        if !matches_q(pane.title(), keywords) {
            continue;
        }
        let selected = selected_pane == pane;
        if !sys_rows.is_empty() {
            sys_rows.push(indented_hairline(56.0));
        }
        sys_rows.push(
            button(
                row![
                    app_squircle_badge(ic, 32.0, 18.0, Color::WHITE, badge_bg),
                    text(pane.title())
                        .size(access.px(16.0))
                        .font(if selected {
                            theme::FONT_SEMIBOLD
                        } else {
                            theme::FONT_REGULAR
                        })
                        .color(Color::WHITE)
                        .width(Length::Fill),
                    icon(
                        IconKind::ChevronRight,
                        15.0,
                        if selected {
                            Color::WHITE
                        } else {
                            theme::IOS_GRAY
                        },
                    ),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .padding([10, 12])
            .width(Length::Fill)
            .style(theme::settings_sidebar_row(selected))
            .on_press(Message::SelectSettingsPane(pane))
            .into(),
        );
    }

    let mut app_rows: Vec<Element<'a, Message>> = Vec::new();
    for app in IntegrationApp::ALL {
        if !matches_q(app.title(), app.subtitle()) {
            continue;
        }
        let pane = SettingsPane::App(app);
        let selected = selected_pane == pane;
        let connected = accounts.is_connected(app);
        let (ic, fg, bg) = app_visuals(app);

        if !app_rows.is_empty() {
            app_rows.push(indented_hairline(56.0));
        }

        let status_indicator: Element<'a, Message> = if connected {
            container(Space::new(Length::Fixed(9.0), Length::Fixed(9.0)))
                .style(move |_theme| container::Style {
                    background: Some(Background::Color(if selected {
                        Color::WHITE
                    } else {
                        theme::SYSTEM_GREEN
                    })),
                    border: Border {
                        radius: 999.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                })
                .into()
        } else {
            text("QR")
                .size(access.px(12.0))
                .font(theme::FONT_SEMIBOLD)
                .color(if selected {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.85)
                } else {
                    theme::IOS_GRAY
                })
                .into()
        };

        app_rows.push(
            button(
                row![
                    app_squircle_badge(ic, 32.0, 18.0, fg, bg),
                    text(app.title())
                        .size(access.px(16.0))
                        .font(if selected {
                            theme::FONT_SEMIBOLD
                        } else {
                            theme::FONT_REGULAR
                        })
                        .color(Color::WHITE)
                        .width(Length::Fill),
                    status_indicator,
                    icon(
                        IconKind::ChevronRight,
                        15.0,
                        if selected {
                            Color::WHITE
                        } else {
                            theme::IOS_GRAY
                        },
                    ),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .padding([10, 12])
            .width(Length::Fill)
            .style(theme::settings_sidebar_row(selected))
            .on_press(Message::SelectSettingsPane(pane))
            .into(),
        );
    }

    let mut scroll_col = column![hub_card].spacing(18).width(Length::Fill);

    if !sys_rows.is_empty() {
        scroll_col = scroll_col.push(
            container(column(sys_rows).spacing(2))
                .padding(5)
                .width(Length::Fill)
                .style(theme::settings_inset_group(access.high_contrast)),
        );
    }

    if !app_rows.is_empty() {
        scroll_col = scroll_col.push(
            column![
                container(
                    text("APPS")
                        .size(access.px(13.0))
                        .font(theme::FONT_SEMIBOLD)
                        .color(theme::IOS_GRAY),
                )
                .padding(Padding {
                    top: 2.0,
                    right: 0.0,
                    bottom: 0.0,
                    left: 14.0,
                }),
                container(column(app_rows).spacing(2))
                    .padding(5)
                    .width(Length::Fill)
                    .style(theme::settings_inset_group(access.high_contrast)),
            ]
            .spacing(7),
        );
    }

    container(
        column![
            row![nav_back, Space::with_width(Length::Fill)],
            title,
            search_box,
            scrollable(scroll_col).height(Length::Fill),
        ]
        .spacing(14)
        .padding(Padding {
            top: 20.0,
            right: 20.0,
            bottom: 22.0,
            left: 22.0,
        })
        .height(Length::Fill),
    )
    .width(Length::Fixed(428.0))
    .height(Length::Fill)
    .style(theme::settings_sidebar_surface(access.high_contrast))
    .into()
}

#[allow(clippy::too_many_arguments)]
fn build_detail_pane<'a>(
    selected_pane: SettingsPane,
    accounts: &'a AccountStore,
    qr_sessions: &'a HashMap<IntegrationApp, (PairingSession, image::Handle)>,
    hub_qr: Option<&'a (String, image::Handle)>,
    dev_mode: bool,
    confirm_sign_out: Option<IntegrationApp>,
    prefs: &'a SystemPreferences,
    snapshot: &'a HomeStateSnapshot,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let top_bar = row![
        text(selected_pane.title())
            .size(access.px(30.0))
            .font(theme::FONT_BOLD)
            .color(Color::WHITE),
        Space::with_width(Length::Fill),
        button(
            text("Done")
                .size(access.px(16.0))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::SYSTEM_BLUE),
        )
        .padding([8, 14])
        .style(theme::settings_nav_back_button)
        .on_press(Message::CloseSettings),
    ]
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let body: Element<'a, Message> = match selected_pane {
        SettingsPane::General => build_general_pane(accounts, prefs, snapshot, access),
        SettingsPane::WifiNetwork => build_wifi_pane(prefs, hub_qr, access),
        SettingsPane::DisplayBrightness => build_display_pane(prefs, access),
        SettingsPane::SoundsChime => build_sounds_pane(prefs, access),
        SettingsPane::ClimateSensors => build_climate_pane(prefs, snapshot, access),
        SettingsPane::App(app) => build_app_detail_pane(
            app,
            accounts.get(app),
            qr_sessions.get(&app),
            confirm_sign_out == Some(app),
            dev_mode,
            snapshot,
            access,
        ),
    };

    let centered_column = container(
        column![top_bar, body]
            .spacing(24)
            .max_width(940)
            .width(Length::Fill),
    )
    .padding(Padding {
        top: 28.0,
        right: 56.0,
        bottom: 44.0,
        left: 56.0,
    })
    .width(Length::Fill)
    .center_x(Length::Fill);

    container(
        scrollable(centered_column)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(theme::settings_detail_surface)
    .into()
}
