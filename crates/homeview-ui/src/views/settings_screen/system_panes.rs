//! The system panes: General, Network & Setup, Display & Brightness, Sounds & Chime and
//! Climate & Sensors.

use homeview_core::accounts::{AccountStore, SystemPreferences, TempUnit};
use homeview_core::models::HomeStateSnapshot;
use iced::widget::{button, canvas, column, container, image, row, text, Space};
use iced::{Alignment, Background, Border, Color, Element, Length};

use super::rows::{action_nav_row, inset_group_card, kv_row, labeled_section, toggle_table_row};
use crate::app::Message;
use crate::theme::{self, UiAccessSettings};
use crate::widgets::icon::{icon, IconKind};
use crate::widgets::pill_slider::PillSlider;
pub(super) fn build_general_pane<'a>(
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
                "Version",
                format!("Homeview {}", env!("CARGO_PKG_VERSION")),
                access,
            ),
            kv_row(
                "Running On",
                format!("{} · {}", std::env::consts::OS, std::env::consts::ARCH),
                access,
            ),
            kv_row(
                "Integrations Set Up",
                format!("{} of 5", accounts.connected_count()),
                access,
            ),
            kv_row("Device Data", "Simulated preview".into(), access),
        ],
        access,
    );

    let time_group = inset_group_card(
        vec![toggle_table_row(
            "24-Hour Time",
            Some("Shows the Home Screen clock as 15:45 instead of 3:45 PM"),
            prefs.use_24h_time,
            Message::ToggleUse24hTime,
            access,
        )],
        access,
    );

    let quick_lights_group = inset_group_card(
        vec![action_nav_row(
            "Lighting",
            format!("{lights_on} of {lights_total} Lights On"),
            Message::OpenLightsFromSettings,
            access,
        )],
        access,
    );

    column![
        labeled_section(
            "ABOUT",
            about_group,
            Some("Lights, speaker, music and cameras show simulated preview data in this build. Weather is live whenever the network is available."),
            access,
        ),
        labeled_section("DATE & TIME", time_group, None, access),
        labeled_section("ACCESSORIES", quick_lights_group, None, access),
    ]
    .spacing(24)
    .width(Length::Fill)
    .into()
}

pub(super) fn build_wifi_pane<'a>(
    prefs: &'a SystemPreferences,
    hub_qr: Option<&'a (String, image::Handle)>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let has_network = prefs.lan_ip != "127.0.0.1" && !prefs.lan_ip.is_empty();

    let net_group = inset_group_card(
        vec![
            kv_row(
                "Local IP Address",
                if has_network {
                    prefs.lan_ip.clone()
                } else {
                    "No network found".into()
                },
                access,
            ),
            kv_row("Setup Details File", "config/accounts.json".into(), access),
        ],
        access,
    );

    let qr_box: Element<'a, Message> = match hub_qr {
        Some((_, handle)) => container(
            image(handle.clone())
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
        })
        .into(),
        None => container(icon(IconKind::QrCode, 72.0, theme::IOS_GRAY))
            .width(Length::Fixed(206.0))
            .height(Length::Fixed(206.0))
            .center_x(Length::Fixed(206.0))
            .center_y(Length::Fixed(206.0))
            .into(),
    };

    let url_line: Element<'a, Message> = match hub_qr {
        Some((url, _)) => container(
            text(url.as_str())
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
        })
        .into(),
        None => text("Preparing code…")
            .size(access.px(14.0))
            .color(theme::IOS_GRAY)
            .into(),
    };

    let portal_qr_card = container(
        row![
            qr_box,
            column![
                text("Set Up from Your Phone")
                    .size(access.px(20.0))
                    .font(theme::FONT_BOLD)
                    .color(Color::WHITE),
                text("Scan this code with a phone on the same Wi-Fi to enter setup details for any integration. The code works for 10 minutes, and the setup page closes when you leave this screen.")
                    .size(access.px(15.0))
                    .color(theme::TEXT_SECONDARY),
                url_line,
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
            "PHONE SETUP",
            portal_qr_card.into(),
            Some("Setup records which account or device each integration should use. It does not sign in to any service, and no password is requested or stored."),
            access,
        ),
    ]
    .spacing(24)
    .width(Length::Fill)
    .into()
}

pub(super) fn build_display_pane<'a>(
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
                    theme::FONT_REGULAR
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

pub(super) fn build_sounds_pane<'a>(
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

pub(super) fn build_climate_pane<'a>(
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
                    theme::FONT_REGULAR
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
            kv_row("Hallway Sensor", format!("{pi_temp} · Simulated"), access),
            kv_row(
                "Living Room Sensor",
                format!("{ext_indoor} · Simulated"),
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
                    "Sample forecast (offline)".into()
                },
                access,
            ),
            action_nav_row(
                "Open Weather",
                "Launch".into(),
                Message::OpenWeatherApp,
                access,
            ),
        ],
        access,
    );

    column![
        labeled_section("TEMPERATURE UNIT", unit_card, None, access),
        labeled_section("WEATHER", weather_group, None, access),
        labeled_section(
            "INDOOR SENSORS",
            sensors_group,
            Some("Sensor readings are simulated in this build. The Raspberry Pi temperature sensor and your external temperature source are not connected yet."),
            access,
        ),
    ]
    .spacing(24)
    .width(Length::Fill)
    .into()
}
