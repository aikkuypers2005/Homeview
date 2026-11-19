use std::collections::HashMap;

use homeview_core::accounts::{
    AccountStore, ConnectedAccount, IntegrationApp, PairingSession, SystemPreferences, TempUnit,
};
use homeview_core::models::{HomeStateSnapshot, LightBackend};
use iced::widget::{
    button, canvas, column, container, image, row, scrollable, text, text_input, Space,
};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding};

use crate::app::Message;
use crate::theme::{self, UiAccessSettings};
use crate::widgets::icon::{app_squircle_badge, icon, IconKind};
use crate::widgets::pill_slider::PillSlider;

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
            Self::WifiNetwork => "Wi-Fi & Pairing",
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
pub fn view<'a>(
    selected_pane: SettingsPane,
    search_query: &'a str,
    accounts: &'a AccountStore,
    qr_sessions: &'a HashMap<IntegrationApp, (PairingSession, image::Handle)>,
    hub_qr_handle: &'a image::Handle,
    confirm_sign_out: Option<IntegrationApp>,
    prefs: &'a SystemPreferences,
    snapshot: &'a HomeStateSnapshot,
    access: UiAccessSettings,
) -> Element<'a, Message> {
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
        hub_qr_handle,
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
        .size(access.px(34.0))
        .font(theme::FONT_BOLD)
        .color(Color::WHITE);

    let search_box = text_input("Search Settings & Apps", search_query)
        .on_input(Message::SettingsSearchChanged)
        .padding([11, 14])
        .size(access.px(15.0))
        .style(theme::settings_search_input);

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
                    text(format!(
                        "Apple Home Hub · {connected_total} of 5 Apps Signed In"
                    ))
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
                            iced::Font::DEFAULT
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
                            iced::Font::DEFAULT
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
    hub_qr_handle: &'a image::Handle,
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
        SettingsPane::WifiNetwork => build_wifi_pane(prefs, hub_qr_handle, access),
        SettingsPane::DisplayBrightness => build_display_pane(prefs, access),
        SettingsPane::SoundsChime => build_sounds_pane(prefs, access),
        SettingsPane::ClimateSensors => build_climate_pane(prefs, snapshot, access),
        SettingsPane::App(app) => build_app_detail_pane(
            app,
            accounts.get(app),
            qr_sessions.get(&app),
            confirm_sign_out == Some(app),
            prefs,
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

fn build_general_pane<'a>(
    accounts: &'a AccountStore,
    prefs: &'a SystemPreferences,
    snapshot: &'a HomeStateSnapshot,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let lights_on = snapshot.lights.iter().filter(|l| l.on).count();
    let lights_total = snapshot.lights.len();

    let about_group = inset_group_card(
        vec![
            kv_row("Name", prefs.device_name.clone(), access),
            kv_row(
                "Software Version",
                "Homeview OS 1.0 (Pure Rust)".into(),
                access,
            ),
            kv_row(
                "Target Board",
                "Raspberry Pi 4 Model B · 4 GB".into(),
                access,
            ),
            kv_row(
                "Touch Display",
                "10.1\" IPS · 1920 × 1200 (16:10)".into(),
                access,
            ),
            kv_row(
                "Signed-In Integrations",
                format!("{} of 5 Connected", accounts.connected_count()),
                access,
            ),
        ],
        access,
    );

    let time_group = inset_group_card(
        vec![toggle_table_row(
            "24-Hour Time",
            Some("Formats the Home Screen clock as 15:45 instead of 3:45 PM"),
            prefs.use_24h_time,
            Message::ToggleUse24hTime,
            access,
        )],
        access,
    );

    let quick_lights_group = inset_group_card(
        vec![action_nav_row(
            "Philips Hue & WiZ Lighting",
            format!("{lights_on} of {lights_total} Lights On"),
            Message::OpenLightsFromSettings,
            access,
        )],
        access,
    );

    column![
        labeled_section("ABOUT", about_group, None, access),
        labeled_section("DATE & TIME", time_group, None, access),
        labeled_section(
            "ACCESSORIES",
            quick_lights_group,
            Some("Manage individual bulb brightness, Kelvin warmth, and RGB scenes on the Home Screen or under Philips Hue & WiZ in the Apps sidebar."),
            access,
        ),
    ]
    .spacing(24)
    .width(Length::Fill)
    .into()
}

fn build_wifi_pane<'a>(
    prefs: &'a SystemPreferences,
    hub_qr_handle: &'a image::Handle,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let portal_url = format!("http://{}:{}", prefs.lan_ip, prefs.portal_port);

    let net_group = inset_group_card(
        vec![
            kv_row_colored(
                "Wi-Fi Status",
                "● Connected".into(),
                theme::SYSTEM_GREEN,
                access,
            ),
            kv_row("Local IPv4 Address", prefs.lan_ip.clone(), access),
            kv_row("QR Pairing Server", portal_url.clone(), access),
            kv_row(
                "Credential Storage",
                "Local Only (config/accounts.json)".into(),
                access,
            ),
        ],
        access,
    );

    let portal_qr_card = container(
        row![
            container(
                image(hub_qr_handle.clone())
                    .width(Length::Fixed(186.0))
                    .height(Length::Fixed(186.0)),
            )
            .padding(10)
            .style(|_theme| container::Style {
                background: Some(Background::Color(Color::WHITE)),
                border: Border {
                    radius: 16.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            }),
            column![
                text("Phone Companion Setup Hub")
                    .size(access.px(20.0))
                    .font(theme::FONT_BOLD)
                    .color(Color::WHITE),
                text("Scan this QR code with your iPhone or Android camera on the same Wi-Fi network to open the master Homeview setup directory for all 5 integrations.")
                    .size(access.px(15.0))
                    .color(theme::TEXT_SECONDARY),
                container(
                    text(portal_url)
                        .size(access.px(14.0))
                        .font(theme::FONT_SEMIBOLD)
                        .color(theme::SYSTEM_BLUE),
                )
                .padding([8, 14])
                .style(|_theme| container::Style {
                    background: Some(Background::Color(Color::from_rgba(0.04, 0.52, 1.0, 0.14))),
                    border: Border {
                        radius: 10.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }),
            ]
            .spacing(12)
            .width(Length::Fill),
        ]
        .spacing(26)
        .align_y(Alignment::Center),
    )
    .padding(24)
    .width(Length::Fill)
    .style(theme::settings_inset_group(access.high_contrast));

    column![
        labeled_section("LOCAL NETWORK", net_group, None, access),
        labeled_section(
            "UNIVERSAL QR COMPANION PORTAL",
            portal_qr_card.into(),
            Some("You can also select any individual app under APPS on the left to scan a dedicated single-app QR code."),
            access,
        ),
    ]
    .spacing(24)
    .width(Length::Fill)
    .into()
}

fn build_display_pane<'a>(
    prefs: &'a SystemPreferences,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let brightness_slider_row: Element<'a, Message> = container(
        column![
            row![
                text("Panel Backlight")
                    .size(access.px(16.0))
                    .font(theme::FONT_SEMIBOLD)
                    .color(Color::WHITE),
                Space::with_width(Length::Fill),
                text(format!("{}%", prefs.brightness_percent))
                    .size(access.px(16.0))
                    .font(theme::FONT_SEMIBOLD)
                    .color(theme::IOS_GRAY),
            ],
            row![
                icon(IconKind::SunBrightness, 18.0, theme::IOS_GRAY),
                canvas(PillSlider::horizontal(
                    prefs.brightness_percent as f32,
                    10.0,
                    100.0,
                    theme::SYSTEM_WHITE,
                    |v| Message::SetDisplayBrightness(v.round() as u8),
                ))
                .width(Length::Fill)
                .height(Length::Fixed(34.0)),
                icon(IconKind::SunBrightness, 24.0, Color::WHITE),
            ]
            .spacing(14)
            .align_y(Alignment::Center),
        ]
        .spacing(12),
    )
    .padding([16, 18])
    .width(Length::Fill)
    .into();

    let timeouts: [(u64, &str); 4] = [(60, "1 Min"), (300, "5 Min"), (900, "15 Min"), (0, "Never")];
    let mut timeout_segs = row![].spacing(6);
    for (secs, label) in timeouts {
        let active = prefs.idle_dim_seconds == secs;
        timeout_segs = timeout_segs.push(
            button(
                container(text(label).size(access.px(14.0)).font(if active {
                    theme::FONT_SEMIBOLD
                } else {
                    iced::Font::DEFAULT
                }))
                .width(Length::Fill)
                .center_x(Length::Fill),
            )
            .width(Length::FillPortion(1))
            .padding([9, 10])
            .style(theme::segment_button(active))
            .on_press(Message::SetIdleDimSeconds(secs)),
        );
    }

    let idle_row: Element<'a, Message> = container(
        column![
            text("Auto-Dim Idle Timeout")
                .size(access.px(16.0))
                .color(Color::WHITE),
            container(timeout_segs)
                .padding(4)
                .width(Length::Fill)
                .style(theme::segmented_track(access.high_contrast)),
        ]
        .spacing(10),
    )
    .padding([14, 18])
    .width(Length::Fill)
    .into();

    let brightness_group = inset_group_card(vec![brightness_slider_row, idle_row], access);

    let access_group = inset_group_card(
        vec![
            toggle_table_row(
                "Larger Text",
                Some("Increases font sizes across the 10.1\" screen for distance legibility"),
                access.large_text,
                Message::ToggleLargeText,
                access,
            ),
            toggle_table_row(
                "Increase Contrast",
                Some("Replaces translucent frosted glass with solid high-contrast dark surfaces"),
                access.high_contrast,
                Message::ToggleHighContrast,
                access,
            ),
            toggle_table_row(
                "Reduce Motion",
                Some("Stills the HomePod ribbon wave shader and transitions"),
                access.reduce_motion,
                Message::ToggleReduceMotion,
                access,
            ),
        ],
        access,
    );

    column![
        labeled_section(
            "BRIGHTNESS & BACKLIGHT",
            brightness_group,
            Some("Controls the Raspberry Pi DSI / HDMI touchscreen backlight via /sys/class/backlight."),
            access,
        ),
        labeled_section("APPEARANCE & ACCESSIBILITY", access_group, None, access),
    ]
    .spacing(24)
    .width(Length::Fill)
    .into()
}

fn build_sounds_pane<'a>(
    prefs: &'a SystemPreferences,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let chime_toggle = toggle_table_row(
        "Raspberry Pi Speaker Chime",
        Some("Plays a warm harmonic chime on the Pi-attached speaker when Eufy Doorbell rings"),
        prefs.chime_enabled,
        Message::ToggleChimeEnabled,
        access,
    );

    let volume_row: Element<'a, Message> = container(
        column![
            row![
                text("Chime Speaker Volume")
                    .size(access.px(16.0))
                    .color(Color::WHITE),
                Space::with_width(Length::Fill),
                text(format!("{}%", prefs.chime_volume_percent))
                    .size(access.px(16.0))
                    .font(theme::FONT_SEMIBOLD)
                    .color(theme::IOS_GRAY),
            ],
            row![
                icon(IconKind::SpeakerMute, 18.0, theme::IOS_GRAY),
                canvas(PillSlider::horizontal(
                    prefs.chime_volume_percent as f32,
                    0.0,
                    100.0,
                    theme::SYSTEM_WHITE,
                    |v| Message::SetChimeVolume(v.round() as u8),
                ))
                .width(Length::Fill)
                .height(Length::Fixed(34.0)),
                icon(IconKind::SpeakerWave, 20.0, Color::WHITE),
            ]
            .spacing(14)
            .align_y(Alignment::Center),
        ]
        .spacing(12),
    )
    .padding([16, 18])
    .width(Length::Fill)
    .into();

    let sound_group = inset_group_card(
        vec![
            chime_toggle,
            volume_row,
            kv_row(
                "Chime Sound",
                "HomePod Crystalline Two-Note (48 kHz)".into(),
                access,
            ),
        ],
        access,
    );

    let test_group = inset_group_card(
        vec![
            action_nav_row(
                "Preview Speaker Chime Only",
                "Play Audio".into(),
                Message::PreviewChimeSound,
                access,
            ),
            action_nav_row(
                "Simulate Full Eufy Doorbell Ring",
                "Takeover + Chime".into(),
                Message::TriggerMockDoorbell,
                access,
            ),
        ],
        access,
    );

    column![
        labeled_section("DOORBELL SPEAKER AUDIO", sound_group, None, access),
        labeled_section("DIAGNOSTICS", test_group, None, access),
    ]
    .spacing(24)
    .width(Length::Fill)
    .into()
}

fn build_climate_pane<'a>(
    prefs: &'a SystemPreferences,
    snapshot: &'a HomeStateSnapshot,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let unit = prefs.temp_unit;

    let mut unit_segs = row![].spacing(6);
    for (u, label) in [
        (TempUnit::Celsius, "Celsius (°C)"),
        (TempUnit::Fahrenheit, "Fahrenheit (°F)"),
    ] {
        let active = unit == u;
        unit_segs = unit_segs.push(
            button(
                container(text(label).size(access.px(15.0)).font(if active {
                    theme::FONT_SEMIBOLD
                } else {
                    iced::Font::DEFAULT
                }))
                .width(Length::Fill)
                .center_x(Length::Fill),
            )
            .width(Length::FillPortion(1))
            .padding([10, 14])
            .style(theme::segment_button(active))
            .on_press(Message::SetTempUnit(u)),
        );
    }

    let unit_card: Element<'a, Message> = container(
        container(unit_segs)
            .padding(5)
            .width(Length::Fill)
            .style(theme::segmented_track(access.high_contrast)),
    )
    .padding(14)
    .width(Length::Fill)
    .style(theme::settings_inset_group(access.high_contrast))
    .into();

    let pi_temp = unit.format_with_unit(snapshot.climate.pi_sensor.temperature_c);
    let ext_indoor = snapshot
        .climate
        .external_sensors
        .iter()
        .find(|s| !s.is_outdoor)
        .map(|s| unit.format_with_unit(s.temperature_c))
        .unwrap_or_else(|| "Awaiting API".into());
    let outdoor = unit.format_with_unit(snapshot.weather.current_temp_c);

    let sensors_group = inset_group_card(
        vec![
            kv_row(
                "Raspberry Pi 1-Wire (DS18B20)",
                format!("{pi_temp} · Online"),
                access,
            ),
            kv_row(
                "External Zone Sensor Feed",
                format!("{ext_indoor} · Pluggable API"),
                access,
            ),
            kv_row(
                "Current Thermostat Setpoint",
                unit.format_with_unit(snapshot.climate.target_celsius),
                access,
            ),
        ],
        access,
    );

    let weather_group = inset_group_card(
        vec![
            kv_row(
                "Primary Weather City",
                format!(
                    "{} ({})",
                    snapshot.weather.location.name, snapshot.weather.location.region_or_country
                ),
                access,
            ),
            kv_row(
                "Current Outdoor Weather",
                format!(
                    "{outdoor} · {}",
                    snapshot.weather.condition.label(snapshot.weather.is_day)
                ),
                access,
            ),
            kv_row(
                "Forecast Provider",
                if snapshot.weather.live_from_network {
                    format!("Open-Meteo Live · Updated {}", snapshot.weather.updated_at)
                } else {
                    "Offline Fallback Forecast".into()
                },
                access,
            ),
            action_nav_row(
                "Open Apple Weather App & City Search",
                "Launch".into(),
                Message::OpenWeatherApp,
                access,
            ),
        ],
        access,
    );

    column![
        labeled_section("TEMPERATURE UNIT", unit_card, None, access),
        labeled_section("APPLE WEATHER & LOCATION", weather_group, None, access),
        labeled_section(
            "INDOOR SENSORS & EXTERNAL API",
            sensors_group,
            Some("Homeview blends the local Raspberry Pi DS18B20 sensor with your external climate API provider."),
            access,
        ),
    ]
    .spacing(24)
    .width(Length::Fill)
    .into()
}

fn build_app_detail_pane<'a>(
    app: IntegrationApp,
    account: Option<&'a ConnectedAccount>,
    qr_entry: Option<&'a (PairingSession, image::Handle)>,
    confirming_sign_out: bool,
    prefs: &'a SystemPreferences,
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
            text(if is_connected {
                "Signed In"
            } else {
                "Not Signed In"
            })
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
                kv_row_colored("Account", acct.display_name.clone(), Color::WHITE, access),
                kv_row(app.account_field_label(), acct.account_id.clone(), access),
                kv_row(
                    app.detail_field_label(),
                    acct.plan_or_detail.clone(),
                    access,
                ),
                kv_row("Signed In", acct.connected_at.clone(), access),
            ],
            access,
        );

        let app_specific_rows = build_connected_app_settings_rows(app, snapshot, access);
        let app_settings_group = inset_group_card(app_specific_rows, access);

        let sign_out_section: Element<'a, Message> = if confirming_sign_out {
            container(
                column![
                    text(format!("Sign out of {}?", app.title()))
                        .size(access.px(18.0))
                        .font(theme::FONT_BOLD)
                        .color(Color::WHITE),
                    text(format!(
                        "This removes {} ({}) from this Homeview display. You can sign back in anytime using a QR code.",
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
                                text(format!("Sign Out of {}", app.title()))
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
                        text(format!("Sign Out of {}", app.title()))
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
            labeled_section("SIGNED-IN ACCOUNT", acct_group, None, access),
            labeled_section("INTEGRATION SETTINGS", app_settings_group, None, access),
            labeled_section(
                "ACCOUNT ACCESS",
                sign_out_section,
                Some("Signing out immediately deletes local OAuth tokens and pairing keys from config/accounts.json."),
                access,
            ),
        ]
        .spacing(24)
        .width(Length::Fill)
        .into()
    } else {
        // Disconnected State -> Prominent Apple QR Code Setup View
        let fallback_url = format!(
            "http://{}:{}/pair/{}",
            prefs.lan_ip,
            prefs.portal_port,
            app.slug()
        );
        let (code_str, pair_url) = qr_entry
            .map(|(s, _)| (s.code.as_str(), s.pair_url.clone()))
            .unwrap_or(("------", fallback_url));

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
            container(icon(IconKind::QrCode, 96.0, Color::BLACK))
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
                    row![
                        button(
                            text("New QR Code")
                                .size(access.px(15.0))
                                .font(theme::FONT_SEMIBOLD),
                        )
                        .padding([11, 20])
                        .style(theme::action_button(false, theme::SYSTEM_WHITE))
                        .on_press(Message::RefreshPairingQr(app)),
                        button(
                            row![
                                icon(IconKind::Checkmark, 16.0, Color::WHITE),
                                text("Simulate Phone Login")
                                    .size(access.px(15.0))
                                    .font(theme::FONT_BOLD),
                            ]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        )
                        .padding([11, 22])
                        .style(theme::action_button(true, theme::SYSTEM_BLUE))
                        .on_press(Message::SimulateAppLogin(app)),
                    ]
                    .spacing(12),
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
                "SIGN IN & SETUP",
                qr_login_card.into(),
                Some("Scanning the QR code opens Homeview's local Wi-Fi setup page on your phone so you never have to type passwords on the wall touchscreen."),
                access,
            ),
        ]
        .spacing(24)
        .width(Length::Fill)
        .into()
    }
}

fn build_connected_app_settings_rows<'a>(
    app: IntegrationApp,
    snapshot: &'a HomeStateSnapshot,
    access: UiAccessSettings,
) -> Vec<Element<'a, Message>> {
    match app {
        IntegrationApp::Spotify => vec![
            kv_row(
                "Default Output Speaker",
                snapshot.sonos.speaker_name.clone(),
                access,
            ),
            kv_row(
                "Synced Playlists",
                format!("{} Playlists", snapshot.spotify.playlists.len()),
                access,
            ),
            action_nav_row(
                "Open Spotify Music Browser",
                "Launch".into(),
                Message::OpenSpotifyFromSettings,
                access,
            ),
        ],
        IntegrationApp::Sonos => vec![
            kv_row("Control Protocol", "Local UPnP SOAP (:1400)".into(), access),
            kv_row(
                "Current Volume",
                if snapshot.sonos.muted {
                    "Muted".into()
                } else {
                    format!("{}%", snapshot.sonos.volume)
                },
                access,
            ),
            action_nav_row(
                "Open Sonos Soundbar Sheet",
                "Launch".into(),
                Message::OpenSonosFromSettings,
                access,
            ),
        ],
        IntegrationApp::Eufy => vec![
            kv_row(
                "Connected Cameras",
                format!("{} Feeds Online", snapshot.cameras.len()),
                access,
            ),
            kv_row(
                "Doorbell Ring Takeover",
                "Automatic Fullscreen + Pi Chime".into(),
                access,
            ),
            action_nav_row(
                "Open Live Camera Feeds",
                "Launch".into(),
                Message::OpenEufyFromSettings,
                access,
            ),
        ],
        IntegrationApp::PhilipsHue => {
            let hue_count = snapshot
                .lights
                .iter()
                .filter(|l| l.backend == LightBackend::PhilipsHue)
                .count();
            vec![
                kv_row("Bridge API", "HTTPS CLIP v2 + EventStream".into(), access),
                kv_row(
                    "Registered Hue Lights",
                    format!("{hue_count} Lights"),
                    access,
                ),
                action_nav_row(
                    "Open Lighting Controls",
                    "Launch".into(),
                    Message::OpenLightsFromSettings,
                    access,
                ),
            ]
        }
        IntegrationApp::Wiz => {
            let wiz_count = snapshot
                .lights
                .iter()
                .filter(|l| l.backend == LightBackend::Wiz)
                .count();
            vec![
                kv_row("Local Transport", "Wi-Fi UDP :38899 JSON".into(), access),
                kv_row("Discovered WiZ Bulbs", format!("{wiz_count} Bulbs"), access),
                action_nav_row(
                    "Open Lighting Controls",
                    "Launch".into(),
                    Message::OpenLightsFromSettings,
                    access,
                ),
            ]
        }
    }
}

fn labeled_section<'a>(
    header: &'static str,
    card: Element<'a, Message>,
    footer: Option<&'static str>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut col = column![
        container(
            text(header)
                .size(access.px(13.0))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::IOS_GRAY),
        )
        .padding(Padding {
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
            left: 16.0,
        }),
        card,
    ]
    .spacing(8)
    .width(Length::Fill);

    if let Some(foot) = footer {
        col = col.push(
            container(text(foot).size(access.px(13.0)).color(theme::IOS_GRAY)).padding(Padding {
                top: 2.0,
                right: 16.0,
                bottom: 0.0,
                left: 16.0,
            }),
        );
    }

    col.into()
}

fn inset_group_card<'a>(
    rows: Vec<Element<'a, Message>>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut seq: Vec<Element<'a, Message>> = Vec::with_capacity(rows.len() * 2);
    for (idx, r) in rows.into_iter().enumerate() {
        if idx > 0 {
            seq.push(indented_hairline(18.0));
        }
        seq.push(r);
    }

    container(column(seq).width(Length::Fill))
        .width(Length::Fill)
        .style(theme::settings_inset_group(access.high_contrast))
        .into()
}

fn indented_hairline<'a>(left_px: f32) -> Element<'a, Message> {
    row![
        Space::with_width(Length::Fixed(left_px)),
        container(Space::new(Length::Fill, Length::Fixed(1.0))).style(theme::settings_hairline),
    ]
    .width(Length::Fill)
    .into()
}

fn kv_row<'a>(
    label: &'static str,
    value: String,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    kv_row_colored(label, value, theme::IOS_GRAY, access)
}

fn kv_row_colored<'a>(
    label: &'static str,
    value: String,
    value_color: Color,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    container(
        row![
            text(label).size(access.px(16.0)).color(Color::WHITE),
            Space::with_width(Length::Fill),
            text(value).size(access.px(16.0)).color(value_color),
        ]
        .spacing(16)
        .align_y(Alignment::Center),
    )
    .padding([14, 18])
    .width(Length::Fill)
    .into()
}

fn action_nav_row<'a>(
    label: &'static str,
    right_hint: String,
    on_press: Message,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    container(
        button(
            row![
                text(label).size(access.px(16.0)).color(Color::WHITE),
                Space::with_width(Length::Fill),
                text(right_hint)
                    .size(access.px(15.0))
                    .color(theme::IOS_GRAY),
                icon(IconKind::ChevronRight, 15.0, theme::IOS_GRAY),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding([12, 14])
        .width(Length::Fill)
        .style(theme::settings_table_row_button)
        .on_press(on_press),
    )
    .padding(4)
    .width(Length::Fill)
    .into()
}

/// Authentic iOS / iPadOS `#30D158` Pill Switch Row inside an Inset Grouped Card.
fn toggle_table_row<'a>(
    title: &'static str,
    subtitle: Option<&'static str>,
    enabled: bool,
    on_toggle: Message,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut text_col = column![text(title).size(access.px(16.0)).color(Color::WHITE),]
        .spacing(3)
        .width(Length::Fill);

    if let Some(sub) = subtitle {
        text_col = text_col.push(text(sub).size(access.px(13.0)).color(theme::IOS_GRAY));
    }

    container(
        row![text_col, ios_pill_switch(enabled, on_toggle)]
            .spacing(18)
            .align_y(Alignment::Center),
    )
    .padding([13, 18])
    .width(Length::Fill)
    .into()
}

fn ios_pill_switch<'a>(enabled: bool, on_toggle: Message) -> Element<'a, Message> {
    let thumb = container(Space::new(Length::Fixed(26.0), Length::Fixed(26.0))).style(|_theme| {
        container::Style {
            background: Some(Background::Color(Color::WHITE)),
            border: Border {
                radius: 999.0.into(),
                ..Border::default()
            },
            shadow: iced::Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.30),
                offset: iced::Vector::new(0.0, 1.5),
                blur_radius: 3.0,
            },
            ..container::Style::default()
        }
    });

    let switch_row = if enabled {
        row![Space::with_width(Length::Fill), thumb].align_y(Alignment::Center)
    } else {
        row![thumb, Space::with_width(Length::Fill)].align_y(Alignment::Center)
    };

    button(switch_row)
        .width(Length::Fixed(52.0))
        .height(Length::Fixed(32.0))
        .padding([3, 3])
        .style(move |_theme, status| {
            let pressed = matches!(status, button::Status::Pressed);
            let bg = if enabled {
                if pressed {
                    Color::from_rgb8(42, 192, 80)
                } else {
                    theme::SYSTEM_GREEN
                }
            } else if pressed {
                Color::from_rgb8(76, 76, 82)
            } else {
                Color::from_rgb8(57, 57, 61)
            };
            button::Style {
                background: Some(Background::Color(bg)),
                text_color: Color::WHITE,
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: 999.0.into(),
                },
                shadow: iced::Shadow::default(),
            }
        })
        .on_press(on_toggle)
        .into()
}
