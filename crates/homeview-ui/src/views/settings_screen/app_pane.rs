//! The pane for one integration: phone setup when it is not set up, saved details when it is.

use homeview_core::accounts::{ConnectedAccount, IntegrationApp, PairingSession};
use homeview_core::models::{HomeStateSnapshot, LightBackend};
use iced::widget::{button, column, container, image, row, text, Space};
use iced::{Alignment, Background, Border, Color, Element, Length};

use super::app_visuals;
use super::rows::{action_nav_row, inset_group_card, kv_row, kv_row_colored, labeled_section};
use crate::app::Message;
use crate::theme::{self, UiAccessSettings};
use crate::widgets::icon::{app_squircle_badge, icon, IconKind};
pub(super) fn build_app_detail_pane<'a>(
    app: IntegrationApp,
    account: Option<&'a ConnectedAccount>,
    qr_entry: Option<&'a (PairingSession, image::Handle)>,
    confirming_sign_out: bool,
    dev_mode: bool,
    snapshot: &'a HomeStateSnapshot,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let (ic, ic_fg, ic_bg) = app_visuals(app);
    let is_connected = account.is_some();

    let status_pill = container(
        row![
            container(Space::new(Length::Fixed(8.0), Length::Fixed(8.0))).style(move |_theme| {
                container::Style {
                    background: Some(Background::Color(if is_connected {
                        theme::SYSTEM_GREEN
                    } else {
                        theme::IOS_GRAY
                    })),
                    border: Border {
                        radius: 999.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }
            }),
            text(if is_connected { "Set Up" } else { "Not Set Up" })
                .size(access.px(14.0))
                .font(theme::FONT_SEMIBOLD)
                .color(if is_connected {
                    theme::SYSTEM_GREEN
                } else {
                    theme::IOS_GRAY
                }),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding([8, 16])
    .style(move |_theme| container::Style {
        background: Some(Background::Color(if is_connected {
            Color::from_rgba(0.19, 0.82, 0.35, 0.14)
        } else {
            Color::from_rgba(1.0, 1.0, 1.0, 0.06)
        })),
        border: Border {
            radius: 999.0.into(),
            ..Border::default()
        },
        ..container::Style::default()
    });

    let hero_header = container(
        row![
            app_squircle_badge(ic, 64.0, 34.0, ic_fg, ic_bg),
            column![
                text(app.title())
                    .size(access.px(24.0))
                    .font(theme::FONT_BOLD)
                    .color(Color::WHITE),
                text(app.subtitle())
                    .size(access.px(15.0))
                    .color(theme::IOS_GRAY),
            ]
            .spacing(4)
            .width(Length::Fill),
            status_pill,
        ]
        .spacing(18)
        .align_y(Alignment::Center),
    )
    .padding([22, 24])
    .width(Length::Fill)
    .style(theme::settings_inset_group(access.high_contrast));

    if let Some(acct) = account {
        let acct_group = inset_group_card(
            vec![
                kv_row_colored("Name", acct.display_name.clone(), Color::WHITE, access),
                kv_row(app.account_field_label(), acct.account_id.clone(), access),
                kv_row(
                    app.detail_field_label(),
                    acct.plan_or_detail.clone(),
                    access,
                ),
                kv_row("Saved", acct.connected_at.clone(), access),
            ],
            access,
        );

        let app_specific_rows = build_connected_app_settings_rows(app, snapshot, access);
        let app_settings_group = inset_group_card(app_specific_rows, access);

        let sign_out_section: Element<'a, Message> = if confirming_sign_out {
            container(
                column![
                    text(format!("Remove {} setup?", app.title()))
                        .size(access.px(18.0))
                        .font(theme::FONT_BOLD)
                        .color(Color::WHITE),
                    text(format!(
                        "This removes {} ({}) from this display. You can set it up again at any time.",
                        acct.display_name, acct.account_id
                    ))
                    .size(access.px(14.0))
                    .color(theme::TEXT_SECONDARY),
                    row![
                        button(
                            container(
                                text("Cancel")
                                    .size(access.px(16.0))
                                    .font(theme::FONT_SEMIBOLD),
                            )
                            .width(Length::Fill)
                            .center_x(Length::Fill),
                        )
                        .width(Length::FillPortion(1))
                        .padding([12, 18])
                        .style(theme::action_button(false, theme::SYSTEM_WHITE))
                        .on_press(Message::CancelSignOut),
                        button(
                            container(
                                text("Remove")
                                    .size(access.px(16.0))
                                    .font(theme::FONT_BOLD),
                            )
                            .width(Length::Fill)
                            .center_x(Length::Fill),
                        )
                        .width(Length::FillPortion(1))
                        .padding([12, 18])
                        .style(theme::action_button(true, theme::SYSTEM_RED))
                        .on_press(Message::ConfirmSignOut(app)),
                    ]
                    .spacing(14),
                ]
                .spacing(14),
            )
            .padding(22)
            .width(Length::Fill)
            .style(theme::settings_inset_group(true))
            .into()
        } else {
            container(
                button(
                    container(
                        text(format!("Remove {} Setup", app.title()))
                            .size(access.px(17.0))
                            .font(theme::FONT_SEMIBOLD)
                            .color(theme::SYSTEM_RED),
                    )
                    .width(Length::Fill)
                    .center_x(Length::Fill),
                )
                .padding([14, 18])
                .width(Length::Fill)
                .style(theme::settings_table_row_button)
                .on_press(Message::RequestSignOut(app)),
            )
            .padding(4)
            .width(Length::Fill)
            .style(theme::settings_inset_group(access.high_contrast))
            .into()
        };

        column![
            hero_header,
            labeled_section("SETUP DETAILS", acct_group, None, access),
            labeled_section(
                "PREVIEW",
                app_settings_group,
                Some("This integration is a simulated preview in this build. The details above are saved, but Homeview does not connect to the service yet."),
                access,
            ),
            labeled_section(
                "REMOVE",
                sign_out_section,
                Some("Removing deletes these details from config/accounts.json on this display."),
                access,
            ),
        ]
        .spacing(24)
        .width(Length::Fill)
        .into()
    } else {
        // Not set up yet: show the QR code for phone setup.
        let (code_str, pair_url) = qr_entry
            .map(|(s, _)| (s.code.as_str(), s.pair_url.clone()))
            .unwrap_or(("······", "Preparing code…".to_string()));

        let qr_box: Element<'a, Message> = if let Some((_, handle)) = qr_entry {
            container(
                image(handle.clone())
                    .width(Length::Fixed(216.0))
                    .height(Length::Fixed(216.0)),
            )
            .padding(12)
            .style(|_theme| container::Style {
                background: Some(Background::Color(Color::WHITE)),
                border: Border {
                    radius: 18.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            })
            .into()
        } else {
            container(icon(IconKind::QrCode, 96.0, theme::IOS_GRAY))
                .width(Length::Fixed(240.0))
                .height(Length::Fixed(240.0))
                .center_x(Length::Fixed(240.0))
                .center_y(Length::Fixed(240.0))
                .into()
        };

        let steps = app.scan_steps();
        let mut steps_col = column![].spacing(12);
        for (idx, step_text) in steps.iter().enumerate() {
            steps_col = steps_col.push(
                row![
                    container(
                        text(format!("{}", idx + 1))
                            .size(access.px(13.0))
                            .font(theme::FONT_BOLD)
                            .color(Color::WHITE),
                    )
                    .width(Length::Fixed(26.0))
                    .height(Length::Fixed(26.0))
                    .center_x(Length::Fixed(26.0))
                    .center_y(Length::Fixed(26.0))
                    .style(|_theme| container::Style {
                        background: Some(Background::Color(theme::SYSTEM_BLUE)),
                        border: Border {
                            radius: 999.0.into(),
                            ..Border::default()
                        },
                        ..container::Style::default()
                    }),
                    text(*step_text)
                        .size(access.px(15.0))
                        .color(theme::TEXT_SECONDARY)
                        .width(Length::Fill),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            );
        }

        let mut actions = row![button(
            text("New QR Code")
                .size(access.px(15.0))
                .font(theme::FONT_SEMIBOLD),
        )
        .padding([11, 20])
        .style(theme::action_button(false, theme::SYSTEM_WHITE))
        .on_press(Message::RefreshPairingQr(app))]
        .spacing(12);
        if dev_mode {
            // Developer shortcut (`--dev`): skip the phone and save sample details.
            actions = actions.push(
                button(
                    text("Simulate Phone Setup")
                        .size(access.px(15.0))
                        .font(theme::FONT_SEMIBOLD),
                )
                .padding([11, 22])
                .style(theme::action_button(false, theme::SYSTEM_WHITE))
                .on_press(Message::SimulateAppLogin(app)),
            );
        }

        let qr_login_card = container(
            row![
                column![
                    qr_box,
                    container(
                        text(format!("CODE  {code_str}"))
                            .size(access.px(13.0))
                            .font(theme::FONT_BOLD)
                            .color(Color::WHITE),
                    )
                    .padding([6, 14])
                    .style(|_theme| container::Style {
                        background: Some(Background::Color(Color::from_rgb8(44, 44, 48))),
                        border: Border {
                            radius: 999.0.into(),
                            ..Border::default()
                        },
                        ..container::Style::default()
                    }),
                ]
                .spacing(12)
                .align_x(Alignment::Center),
                column![
                    text(app.scan_headline())
                        .size(access.px(22.0))
                        .font(theme::FONT_BOLD)
                        .color(Color::WHITE),
                    steps_col,
                    container(
                        text(pair_url)
                            .size(access.px(13.0))
                            .font(theme::FONT_SEMIBOLD)
                            .color(theme::SYSTEM_BLUE),
                    )
                    .padding([8, 12])
                    .style(|_theme| container::Style {
                        background: Some(Background::Color(Color::from_rgba(
                            0.04, 0.52, 1.0, 0.14
                        ))),
                        border: Border {
                            radius: 10.0.into(),
                            ..Border::default()
                        },
                        ..container::Style::default()
                    }),
                    Space::with_height(Length::Fixed(4.0)),
                    actions,
                ]
                .spacing(14)
                .width(Length::Fill),
            ]
            .spacing(30)
            .align_y(Alignment::Center),
        )
        .padding(28)
        .width(Length::Fill)
        .style(theme::settings_inset_group(access.high_contrast));

        column![
            hero_header,
            labeled_section(
                "SET UP",
                qr_login_card.into(),
                Some("The code opens a setup page served by this display, so you can type on your phone instead of the wall panel. It works for 10 minutes. No password is requested or stored."),
                access,
            ),
        ]
        .spacing(24)
        .width(Length::Fill)
        .into()
    }
}

/// Rows shown under a set-up integration. Device data is simulated in this build, so every
/// value here is labelled as a preview rather than as a live connection.
pub(super) fn build_connected_app_settings_rows<'a>(
    app: IntegrationApp,
    snapshot: &'a HomeStateSnapshot,
    access: UiAccessSettings,
) -> Vec<Element<'a, Message>> {
    let lights_of = |backend: LightBackend| {
        snapshot
            .lights
            .iter()
            .filter(|l| l.backend == backend)
            .count()
    };

    match app {
        IntegrationApp::Spotify => vec![
            kv_row("Plays On", snapshot.sonos.speaker_name.clone(), access),
            kv_row(
                "Preview Playlists",
                snapshot.spotify.playlists.len().to_string(),
                access,
            ),
            action_nav_row(
                "Open Music",
                String::new(),
                Message::OpenSpotifyFromSettings,
                access,
            ),
        ],
        IntegrationApp::Sonos => vec![
            kv_row(
                "Preview Volume",
                if snapshot.sonos.muted {
                    "Muted".into()
                } else {
                    format!("{}%", snapshot.sonos.volume)
                },
                access,
            ),
            action_nav_row(
                "Open Speaker Controls",
                String::new(),
                Message::OpenSonosFromSettings,
                access,
            ),
        ],
        IntegrationApp::Eufy => vec![
            kv_row(
                "Preview Cameras",
                snapshot.cameras.len().to_string(),
                access,
            ),
            kv_row(
                "When the Doorbell Rings",
                "Show camera and play chime".into(),
                access,
            ),
            action_nav_row(
                "Open Cameras",
                String::new(),
                Message::OpenEufyFromSettings,
                access,
            ),
        ],
        IntegrationApp::PhilipsHue => vec![
            kv_row(
                "Preview Lights",
                lights_of(LightBackend::PhilipsHue).to_string(),
                access,
            ),
            action_nav_row(
                "Open Lighting",
                String::new(),
                Message::OpenLightsFromSettings,
                access,
            ),
        ],
        IntegrationApp::Wiz => vec![
            kv_row(
                "Preview Lights",
                lights_of(LightBackend::Wiz).to_string(),
                access,
            ),
            action_nav_row(
                "Open Lighting",
                String::new(),
                Message::OpenLightsFromSettings,
                access,
            ),
        ],
    }
}
