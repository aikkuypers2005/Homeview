//! The system panes: General, Network, Display & Brightness, Sounds & Chime and
//! Climate & Sensors. Everything shown is a saved preference or a reading from the hub.

use homeview_core::accounts::{GraphicsLevel, TempUnit};
use homeview_core::models::SensorReading;
use iced::widget::column;
use iced::{Element, Length};

use super::rows::{
    action_row, choice_row, group, note_row, section, slider_row, toggle_row, value_row, GroupRow,
};
use super::status::set_up_summary;
use super::Context;
use crate::app::Message;
use crate::theme::{self, space, UiAccessSettings};
use crate::widgets::icon::IconKind;

/// How long without a touch before the screen dims, as offered in Display & Brightness.
/// Zero means never.
const IDLE_DIM_CHOICES: [(u64, &str); 4] = [
    (60, "1 Minute"),
    (300, "5 Minutes"),
    (900, "15 Minutes"),
    (0, "Never"),
];

/// Stacks a pane's sections with the standard gap.
fn pane<'a>(sections: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    column(sections)
        .spacing(space::XL)
        .width(Length::Fill)
        .into()
}

/// The Celsius / Fahrenheit control, shared by General and Climate & Sensors.
fn temperature_unit_row<'a>(unit: TempUnit, access: UiAccessSettings) -> GroupRow<'a> {
    choice_row(
        None,
        vec![
            (
                "Celsius (°C)",
                unit == TempUnit::Celsius,
                Message::SetTempUnit(TempUnit::Celsius),
            ),
            (
                "Fahrenheit (°F)",
                unit == TempUnit::Fahrenheit,
                Message::SetTempUnit(TempUnit::Fahrenheit),
            ),
        ],
        access,
    )
}

/// Draws General: about this display, the clock format, the temperature unit and the
/// accessibility switches.
pub(super) fn general<'a>(ctx: Context<'a>) -> Element<'a, Message> {
    let access = ctx.access;
    pane(vec![
        section(
            Some("About"),
            group(
                vec![
                    value_row("Name", ctx.prefs.device_name.as_str(), access),
                    value_row("Software Version", env!("CARGO_PKG_VERSION"), access),
                    value_row(
                        "Integrations",
                        set_up_summary(ctx.accounts.connected_count()),
                        access,
                    ),
                ],
                access,
            ),
            None,
            access,
        ),
        section(
            Some("Clock"),
            group(
                vec![toggle_row(
                    "24-Hour Time",
                    Some("Shows the time as 15:45 instead of 3:45 PM."),
                    ctx.prefs.use_24h_time,
                    Message::ToggleUse24hTime,
                    access,
                )],
                access,
            ),
            None,
            access,
        ),
        section(
            Some("Temperature Unit"),
            group(
                vec![temperature_unit_row(ctx.prefs.temp_unit, access)],
                access,
            ),
            None,
            access,
        ),
        section(
            Some("Accessibility"),
            group(
                vec![
                    toggle_row(
                        "Reduce Motion",
                        Some("Screens, sheets and controls change without sliding."),
                        access.reduce_motion,
                        Message::ToggleReduceMotion,
                        access,
                    ),
                    toggle_row(
                        "Increase Contrast",
                        Some("Gives cards and controls brighter outlines."),
                        access.high_contrast,
                        Message::ToggleHighContrast,
                        access,
                    ),
                    toggle_row(
                        "Larger Text",
                        Some("Makes text about 15% larger."),
                        access.large_text,
                        Message::ToggleLargeText,
                        access,
                    ),
                ],
                access,
            ),
            None,
            access,
        ),
    ])
}

/// True when `lan_ip` is an address other devices on the network can reach.
fn has_network(lan_ip: &str) -> bool {
    !lan_ip.trim().is_empty() && lan_ip != "127.0.0.1"
}

/// Where a phone finds the setup page, or why it cannot.
fn setup_page_address(lan_ip: &str, port: u16) -> String {
    if has_network(lan_ip) {
        format!("http://{lan_ip}:{port}")
    } else {
        "Needs a network connection".to_string()
    }
}

/// Draws Network: this display's address, where the phone setup page is, and where Wi-Fi is
/// configured.
pub(super) fn network<'a>(ctx: Context<'a>) -> Element<'a, Message> {
    let access = ctx.access;
    let lan_ip = ctx.prefs.lan_ip.as_str();
    pane(vec![
        section(
            Some("This Display"),
            group(
                vec![value_row(
                    "IP Address",
                    if has_network(lan_ip) {
                        lan_ip
                    } else {
                        "No network found"
                    },
                    access,
                )],
                access,
            ),
            None,
            access,
        ),
        section(
            Some("Phone Setup Page"),
            group(
                vec![
                    value_row(
                        "Address",
                        setup_page_address(lan_ip, ctx.prefs.portal_port),
                        access,
                    ),
                    value_row("Port", ctx.prefs.portal_port.to_string(), access),
                ],
                access,
            ),
            Some(
                "The page is only open while an integration's setup pane is showing, and it \
                 needs the code shown on that pane.",
            ),
            access,
        ),
        section(
            Some("Wi-Fi"),
            group(
                vec![note_row(
                    None,
                    "Wi-Fi is configured in the Raspberry Pi's system settings, not in Homeview.",
                    access,
                )],
                access,
            ),
            None,
            access,
        ),
    ])
}

/// Draws Display & Brightness: the backlight slider and when the screen dims.
pub(super) fn display<'a>(ctx: Context<'a>) -> Element<'a, Message> {
    let access = ctx.access;
    let dim_choices = IDLE_DIM_CHOICES
        .into_iter()
        .map(|(seconds, label)| {
            (
                label,
                ctx.prefs.idle_dim_seconds == seconds,
                Message::SetIdleDimSeconds(seconds),
            )
        })
        .collect();
    let graphics_choices = [
        (GraphicsLevel::Automatic, "Automatic"),
        (GraphicsLevel::Full, "Full"),
        (GraphicsLevel::Balanced, "Balanced"),
        (GraphicsLevel::Reduced, "Reduced"),
    ]
    .into_iter()
    .map(|(level, label)| {
        (
            label,
            ctx.prefs.graphics == level,
            Message::SetGraphicsLevel(level),
        )
    })
    .collect();
    pane(vec![
        section(
            Some("Brightness"),
            group(
                vec![slider_row(
                    "Brightness",
                    ctx.prefs.brightness_percent,
                    10.0,
                    (IconKind::SunBrightness, IconKind::SunBrightness),
                    Message::SetDisplayBrightness,
                    access,
                )],
                access,
            ),
            Some(
                "Sets the backlight of the Raspberry Pi's screen. It has no effect on a \
                 screen without a backlight this display can control.",
            ),
            access,
        ),
        section(
            Some("Dim When Idle"),
            group(vec![choice_row(None, dim_choices, access)], access),
            Some("The screen dims after this long without a touch. The next touch wakes it."),
            access,
        ),
        section(
            Some("Graphics"),
            group(vec![choice_row(None, graphics_choices, access)], access),
            Some(
                "Automatic suits the device and turns effects down by itself if movement is not \
                 smooth. Full adds blur behind cards and smoother edges. Balanced and Reduced \
                 leave those out and redraw the moving backgrounds less often. Edge smoothing \
                 changes the next time the display starts.",
            ),
            access,
        ),
    ])
}

/// Draws Sounds & Chime: the doorbell chime switch and volume, and two ways to try it.
pub(super) fn sounds<'a>(ctx: Context<'a>) -> Element<'a, Message> {
    let access = ctx.access;
    let chime_on = ctx.prefs.chime_enabled;
    pane(vec![
        section(
            Some("Doorbell Chime"),
            group(
                vec![
                    toggle_row(
                        "Chime",
                        Some("Plays a chime on this display when the doorbell rings."),
                        chime_on,
                        Message::ToggleChimeEnabled,
                        access,
                    ),
                    slider_row(
                        "Volume",
                        ctx.prefs.chime_volume_percent,
                        0.0,
                        (IconKind::SpeakerMute, IconKind::SpeakerWave),
                        Message::SetChimeVolume,
                        access,
                    ),
                ],
                access,
            ),
            None,
            access,
        ),
        section(
            Some("Try It"),
            group(
                vec![
                    action_row(
                        "Play Chime",
                        theme::SYSTEM_BLUE,
                        chime_on.then_some(Message::PreviewChimeSound),
                        access,
                    ),
                    action_row(
                        "Test Doorbell",
                        theme::SYSTEM_BLUE,
                        Some(Message::TestDoorbell),
                        access,
                    ),
                ],
                access,
            ),
            Some(if chime_on {
                "Test Doorbell shows the doorbell screen as a real ring would."
            } else {
                "Test Doorbell shows the doorbell screen as a real ring would. Play Chime is \
                 not available while the chime is switched off."
            }),
            access,
        ),
    ])
}

/// What a sensor's row says on the right: its temperature in the chosen unit, or that it is
/// not answering.
fn sensor_reading(sensor: &SensorReading, unit: TempUnit) -> String {
    if sensor.online {
        unit.format_with_unit(sensor.temperature_c)
    } else {
        "Not Responding".to_string()
    }
}

/// Draws Climate & Sensors: the room sensor, the thermostat, and the temperature unit.
pub(super) fn climate<'a>(ctx: Context<'a>) -> Element<'a, Message> {
    let access = ctx.access;
    let unit = ctx.prefs.temp_unit;
    let climate = &ctx.snapshot.climate;

    let sensor = &climate.pi_sensor;
    let sensor_rows = if sensor.online {
        let mut rows = vec![value_row(
            sensor.label.as_str(),
            sensor_reading(sensor, unit),
            access,
        )];
        if let Some(humidity) = sensor.humidity_percent {
            rows.push(value_row(
                "Humidity",
                format!("{}%", humidity.round()),
                access,
            ));
        }
        if !sensor.updated_at.trim().is_empty() {
            rows.push(value_row("Updated", sensor.updated_at.as_str(), access));
        }
        rows
    } else {
        vec![note_row(
            Some("No temperature sensor found"),
            "A DS18B20 sensor on the Raspberry Pi's 1-Wire pin is found automatically. A \
             different sensor can be named as pi_sensor_path in config/homeview.toml.",
            access,
        )]
    };

    let thermostat_rows = if climate.thermostat_available {
        vec![
            value_row(
                "Target",
                unit.format_with_unit(climate.target_celsius),
                access,
            ),
            value_row("Mode", climate.mode.label(), access),
        ]
    } else {
        vec![note_row(
            Some("No thermostat connected"),
            "A thermostat can be added as thermostat_api_url in config/homeview.toml.",
            access,
        )]
    };

    let mut sections = vec![
        section(
            Some("Room Sensor"),
            group(sensor_rows, access),
            None,
            access,
        ),
        section(
            Some("Thermostat"),
            group(thermostat_rows, access),
            None,
            access,
        ),
    ];
    // The thermostat's own sensors, when it is connected and reports any.
    if climate.thermostat_available && !climate.external_sensors.is_empty() {
        let rows = climate
            .external_sensors
            .iter()
            .map(|sensor| value_row(sensor.label.as_str(), sensor_reading(sensor, unit), access))
            .collect();
        sections.push(section(
            Some("Thermostat Sensors"),
            group(rows, access),
            None,
            access,
        ));
    }
    sections.push(section(
        Some("Temperature Unit"),
        group(vec![temperature_unit_row(unit, access)], access),
        None,
        access,
    ));
    pane(sections)
}

#[cfg(test)]
mod tests {
    use homeview_core::models::ClimateSourceKind;

    use super::*;

    #[test]
    fn the_loopback_address_is_not_a_network() {
        assert!(has_network("192.168.1.23"));
        assert!(!has_network("127.0.0.1"));
        assert!(!has_network(""));
        assert!(!has_network("  "));
    }

    #[test]
    fn the_setup_page_address_is_the_display_address_and_port() {
        assert_eq!(
            setup_page_address("192.168.1.23", 8900),
            "http://192.168.1.23:8900"
        );
        assert_eq!(
            setup_page_address("127.0.0.1", 8900),
            "Needs a network connection"
        );
    }

    #[test]
    fn a_sensor_shows_its_temperature_only_while_it_answers() {
        let mut sensor = SensorReading {
            id: "pi".into(),
            label: "This Room".into(),
            source: ClimateSourceKind::RaspberryPiLocal,
            temperature_c: 20.5,
            humidity_percent: None,
            is_outdoor: false,
            online: true,
            updated_at: "14:10".into(),
        };
        assert_eq!(sensor_reading(&sensor, TempUnit::Celsius), "20.5°C");
        assert_eq!(sensor_reading(&sensor, TempUnit::Fahrenheit), "69°F");
        sensor.online = false;
        assert_eq!(sensor_reading(&sensor, TempUnit::Celsius), "Not Responding");
    }
}
