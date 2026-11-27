//! The full-screen Settings view: a sidebar of panes and the selected pane's detail.

pub(crate) mod app_pane;
mod connected;
mod countdown_ring;
mod phone_card;
pub(crate) mod rows;
mod setup_flow;
mod sidebar;
mod status;
mod system_panes;
mod update_pane;
pub(crate) mod wifi_pane;

use std::collections::HashMap;

use homeview_core::accounts::{AccountStore, IntegrationApp, PairingSession, SystemPreferences};
use homeview_core::models::HomeStateSnapshot;
use homeview_i18n::tr;
use iced::widget::{button, column, container, image, keyed_column, row, text, Space};
use iced::{Alignment, Background, Color, Element, Length, Padding};

use crate::app::Message;
use crate::motion::scroll::momentum_scroll;
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::widgets::icon::{icon, IconKind};
use crate::widgets::motion::pressable;

/// The widest the detail column gets; on a wide screen it is centred.
const DETAIL_MAX_WIDTH: f32 = 940.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPane {
    General,
    WifiNetwork,
    DisplayBrightness,
    SoundsChime,
    ClimateSensors,
    /// Reached from General, as on an iPad.
    SoftwareUpdate,
    /// The languages, reached from General.
    Language,
    App(IntegrationApp),
}

impl SettingsPane {
    /// The pane's name, as shown in the sidebar and above its content.
    pub fn title(self) -> &'static str {
        match self {
            Self::General => tr("General"),
            Self::WifiNetwork => tr("Wi-Fi"),
            Self::SoftwareUpdate => tr("Software Update"),
            Self::Language => tr("Language"),
            Self::DisplayBrightness => tr("Display & Brightness"),
            Self::SoundsChime => tr("Sounds & Chime"),
            Self::ClimateSensors => tr("Climate & Sensors"),
            Self::App(app) => app.title(),
        }
    }

    /// A number that is different for every pane, used to give each pane its own scroll
    /// position and control state.
    fn key(self) -> u8 {
        match self {
            Self::General => 0,
            Self::WifiNetwork => 1,
            Self::DisplayBrightness => 2,
            Self::SoundsChime => 3,
            Self::ClimateSensors => 4,
            Self::SoftwareUpdate => 20,
            Self::Language => 21,
            Self::App(IntegrationApp::Spotify) => 5,
            Self::App(IntegrationApp::Sonos) => 6,
            Self::App(IntegrationApp::Eufy) => 7,
            Self::App(IntegrationApp::PhilipsHue) => 8,
            Self::App(IntegrationApp::Wiz) => 9,
        }
    }
}

/// The icon, icon colour and background colour that stand for an integration.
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
    /// Wi-Fi, software updates and what the display runs on.
    pub system: &'a crate::app::SystemUi,
    /// Shown inside the Setup Assistant, where nothing else can be opened.
    pub in_setup: bool,

    pub access: UiAccessSettings,
}

/// Draws Settings: the sidebar on the left, a divider, and the chosen pane on the right.
pub fn view<'a>(ctx: Context<'a>) -> Element<'a, Message> {
    let divider =
        container(Space::new(Length::Fixed(1.0), Length::Fill)).style(|_theme| container::Style {
            background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.10))),
            ..container::Style::default()
        });

    row![sidebar::view(ctx), divider, detail(ctx)]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// Draws the right-hand side: the pane's title and Done, fixed, above its scrolling content.
fn detail<'a>(ctx: Context<'a>) -> Element<'a, Message> {
    let access = ctx.access;

    // Software Update is reached from General and goes back to it.
    let back: Element<'a, Message> = if matches!(
        ctx.pane,
        SettingsPane::SoftwareUpdate | SettingsPane::Language
    ) {
        pressable(
            button(
                row![
                    icon(IconKind::ChevronLeft, 15.0, theme::SYSTEM_BLUE),
                    text(tr("General"))
                        .size(access.px(type_scale::BODY))
                        .color(theme::SYSTEM_BLUE),
                ]
                .spacing(space::XS)
                .align_y(Alignment::Center),
            )
            .padding([space::M, space::M])
            .style(theme::settings_nav_back_button)
            .on_press(Message::SelectSettingsPane(SettingsPane::General)),
            !access.reduce_motion,
        )
    } else {
        Space::with_width(Length::Shrink).into()
    };
    let top_bar = row![
        back,
        text(ctx.pane.title())
            .size(access.px(type_scale::TITLE))
            .font(theme::FONT_BOLD)
            .color(theme::TEXT_PRIMARY)
            .width(Length::Fill),
        pressable(
            button(
                text(tr("Done"))
                    .size(access.px(type_scale::BODY))
                    .font(theme::FONT_SEMIBOLD)
                    .color(theme::SYSTEM_BLUE),
            )
            .padding([space::M, space::L])
            .style(theme::settings_nav_back_button)
            .on_press(Message::CloseSettings),
            !access.reduce_motion,
        ),
    ]
    .spacing(space::L)
    .align_y(Alignment::Center);

    let body: Element<'a, Message> = match ctx.pane {
        SettingsPane::General => system_panes::general(ctx),
        SettingsPane::WifiNetwork => wifi_pane::view(ctx),
        SettingsPane::SoftwareUpdate => update_pane::view(ctx),
        SettingsPane::Language => system_panes::language(ctx),
        SettingsPane::DisplayBrightness => system_panes::display(ctx),
        SettingsPane::SoundsChime => system_panes::sounds(ctx),
        SettingsPane::ClimateSensors => system_panes::climate(ctx),
        SettingsPane::App(app) => app_pane::view(app, ctx),
    };

    let content = momentum_scroll(
        container(
            container(body)
                .max_width(DETAIL_MAX_WIDTH)
                .width(Length::Fill),
        )
        .padding(Padding {
            top: space::S,
            right: 56.0,
            bottom: 44.0,
            left: 56.0,
        })
        .width(Length::Fill)
        .center_x(Length::Fill),
    )
    .height(Length::Fill);

    // Keyed by pane, so each pane starts scrolled to its top with fresh control state rather
    // than inheriting whatever the previous pane left behind.
    let keyed = keyed_column([(ctx.pane.key(), Element::from(content))])
        .width(Length::Fill)
        .height(Length::Fill);

    container(
        column![
            container(
                container(top_bar)
                    .max_width(DETAIL_MAX_WIDTH)
                    .width(Length::Fill)
            )
            .padding(Padding {
                top: space::XL,
                right: 56.0,
                bottom: space::M,
                left: 56.0,
            })
            .width(Length::Fill)
            .center_x(Length::Fill),
            keyed,
        ]
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(theme::settings_detail_surface)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pane_has_its_own_key() {
        let mut panes = vec![
            SettingsPane::General,
            SettingsPane::WifiNetwork,
            SettingsPane::DisplayBrightness,
            SettingsPane::SoundsChime,
            SettingsPane::ClimateSensors,
            SettingsPane::SoftwareUpdate,
            SettingsPane::Language,
        ];
        panes.extend(IntegrationApp::ALL.map(SettingsPane::App));
        for (idx, pane) in panes.iter().enumerate() {
            for other in &panes[idx + 1..] {
                assert_ne!(pane.key(), other.key(), "{pane:?} and {other:?}");
            }
        }
    }
}
