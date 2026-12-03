//! The system panes: General, Network, Display & Brightness, Sounds & Chime and
//! Climate & Sensors. Everything shown is a saved preference or a reading from the hub.

use homeview_core::accounts::{GraphicsLevel, TempUnit, TextSize};
use homeview_core::models::SensorReading;
use homeview_i18n::{tr, trf};
use homeview_system::power::PowerAction;
use iced::widget::{column, row};
use iced::{Element, Length};

use super::rows::{
    action_row, choice_row, framed, group, nav_row, note_row, row_label, section, slider_row,
    toggle_row, value_row, GroupRow,
};
use super::status::set_up_summary;
use super::Context;
use crate::app::{Message, SystemMessage};
use crate::theme::{self, space, UiAccessSettings};
use crate::views::keyboard::KeyboardTarget;
use crate::widgets::icon::IconKind;

/// How long without a touch before the screen dims, as offered in Display & Brightness.
/// Zero means never.
fn idle_dim_choices() -> [(u64, &'static str); 4] {
    [
        (60, tr("1 Minute")),
        (300, tr("5 Minutes")),
        (900, tr("15 Minutes")),
        (0, tr("Never")),
    ]
}

/// Stacks a pane's sections with the standard gap.
pub(super) fn pane<'a>(sections: Vec<Element<'a, Message>>) -> Element<'a, Message> {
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
                tr("Celsius (°C)"),
                unit == TempUnit::Celsius,
                Message::SetTempUnit(TempUnit::Celsius),
            ),
            (
                tr("Fahrenheit (°F)"),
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
            Some(tr("About")),
            group(
                vec![
                    name_row(ctx),
                    value_row(tr("Model"), ctx.system.model.as_str(), access),
                    nav_row(
                        tr("Software Update"),
                        if ctx.system.badge() {
                            tr("1 Update").to_string()
                        } else {
                            trf!("Version {version}", version = ctx.system.updates.running)
                        },
                        Message::System(SystemMessage::OpenSoftwareUpdate),
                        access,
                    ),
                    value_row(
                        tr("Integrations"),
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
            None,
            group(
                vec![nav_row(
                    tr("Language"),
                    homeview_i18n::current().name,
                    Message::SelectSettingsPane(super::SettingsPane::Language),
                    access,
                )],
                access,
            ),
            None,
            access,
        ),
        section(
            Some(tr("Clock")),
            group(
                vec![toggle_row(
                    tr("24-Hour Time"),
                    Some(tr("Shows the time as 15:45 instead of 3:45 PM.")),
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
            Some(tr("Temperature Unit")),
            group(
                vec![temperature_unit_row(ctx.prefs.temp_unit, access)],
                access,
            ),
            None,
            access,
        ),
        section(
            Some(tr("Accessibility")),
            group(
                vec![
                    toggle_row(
                        tr("Reduce Motion"),
                        Some(tr("Screens, sheets and controls change without sliding.")),
                        access.reduce_motion,
                        Message::ToggleReduceMotion,
                        access,
                    ),
                    toggle_row(
                        tr("Increase Contrast"),
                        Some(tr("Gives cards and controls brighter outlines.")),
                        access.high_contrast,
                        Message::ToggleHighContrast,
                        access,
                    ),
                    choice_row(
                        Some(tr("Text Size")),
                        vec![
                            (
                                tr("Default"),
                                access.text_size == TextSize::Default,
                                Message::SetTextSize(TextSize::Default),
                            ),
                            (
                                tr("Medium"),
                                access.text_size == TextSize::Medium,
                                Message::SetTextSize(TextSize::Medium),
                            ),
                            (
                                tr("Large"),
                                access.text_size == TextSize::Large,
                                Message::SetTextSize(TextSize::Large),
                            ),
                        ],
                        access,
                    ),
                ],
                access,
            ),
            None,
            access,
        ),
        section(
            None,
            group(
                vec![
                    action_row(
                        tr("Restart"),
                        theme::SYSTEM_BLUE,
                        Some(Message::System(SystemMessage::AskPower(
                            PowerAction::Restart,
                        ))),
                        access,
                    ),
                    action_row(
                        tr("Shut Down"),
                        theme::SYSTEM_RED,
                        Some(Message::System(SystemMessage::AskPower(
                            PowerAction::ShutDown,
                        ))),
                        access,
                    ),
                ],
                access,
            ),
            None,
            access,
        ),
        section(
            None,
            group(
                vec![action_row(
                    tr("Erase All Content and Settings"),
                    theme::SYSTEM_RED,
                    Some(Message::AskErase),
                    access,
                )],
                access,
            ),
            Some(tr(
                "Signs out every device and starts setup again. The Wi-Fi network is kept.",
            )),
            access,
        ),
    ])
}

/// The Language pane, reached from General: every language, each under its own name, with a
/// tick by the one in use.
pub(super) fn language<'a>(ctx: Context<'a>) -> Element<'a, Message> {
    let access = ctx.access;
    pane(vec![section(
        None,
        group(language_rows(access), access),
        None,
        access,
    )])
}

/// One row for each language, under its own name, with a tick by the one in use.
fn language_rows<'a>(access: UiAccessSettings) -> Vec<GroupRow<'a>> {
    let current = homeview_i18n::current().code;
    homeview_i18n::languages()
        .iter()
        .map(|language| {
            let tick: Element<'a, Message> = if language.code == current {
                crate::widgets::glyphs::glyph(
                    crate::widgets::glyphs::Glyph::Tick,
                    18.0,
                    theme::SYSTEM_BLUE,
                )
            } else {
                iced::widget::Space::with_width(Length::Fixed(18.0)).into()
            };
            GroupRow::Tappable(
                framed(
                    row![row_label(language.name, access).width(Length::Fill), tick]
                        .spacing(space::M)
                        .align_y(iced::Alignment::Center),
                ),
                Message::SetLanguage(language.code),
            )
        })
        .collect()
}

/// What this display is called: a field that can be typed into.
fn name_row<'a>(ctx: Context<'a>) -> GroupRow<'a> {
    let access = ctx.access;
    GroupRow::Plain(framed(
        row![
            row_label(tr("Name"), access).width(Length::Fixed(access.px(96.0))),
            crate::views::search_field(
                tr("Name"),
                ctx.prefs.device_name.as_str(),
                KeyboardTarget::DeviceName,
                access.keyboard,
                |name| Message::System(SystemMessage::NameTyped(name)),
                access.px(crate::theme::type_scale::BODY),
                [8.0, 12.0],
                Length::Fill,
                theme::settings_search_input,
            ),
        ]
        .spacing(space::M)
        .align_y(iced::Alignment::Center),
    ))
}

/// True when `lan_ip` is an address other devices on the network can reach.
pub(super) fn has_network(lan_ip: &str) -> bool {
    !lan_ip.trim().is_empty() && lan_ip != "127.0.0.1"
}

/// Draws Display & Brightness: the backlight slider and when the screen dims.
pub(super) fn display<'a>(ctx: Context<'a>) -> Element<'a, Message> {
    let access = ctx.access;
    let dim_choices = idle_dim_choices()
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
        (GraphicsLevel::Automatic, tr("Automatic")),
        (GraphicsLevel::Full, tr("Full")),
        (GraphicsLevel::Balanced, tr("Balanced")),
        (GraphicsLevel::Reduced, tr("Reduced")),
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
            Some(tr("Brightness")),
            group(
                vec![slider_row(
                    tr("Brightness"),
                    ctx.prefs.brightness_percent,
                    10.0,
                    (IconKind::SunBrightness, IconKind::SunBrightness),
                    Message::SetDisplayBrightness,
                    access,
                )],
                access,
            ),
            Some(tr(
                "Sets the backlight of the Raspberry Pi's screen. It has no effect on a \
                 screen without a backlight this display can control.",
            )),
            access,
        ),
        section(
            Some(tr("Dim When Idle")),
            group(vec![choice_row(None, dim_choices, access)], access),
            Some(tr(
                "The screen dims after this long without a touch. The next touch wakes it.",
            )),
            access,
        ),
        section(
            Some(tr("Graphics")),
            group(vec![choice_row(None, graphics_choices, access)], access),
            Some(tr(
                "Automatic suits the device and turns effects down by itself if movement is not \
                 smooth. Full adds blur behind cards and smoother edges. Balanced and Reduced \
                 leave those out and redraw the moving backgrounds less often. Edge smoothing \
                 changes the next time the display starts.",
            )),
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
            Some(tr("Doorbell Chime")),
            group(
                vec![
                    toggle_row(
                        tr("Chime"),
                        Some(tr("Plays a chime on this display when the doorbell rings.")),
                        chime_on,
                        Message::ToggleChimeEnabled,
                        access,
                    ),
                    slider_row(
                        tr("Volume"),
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
            Some(tr("Try It")),
            group(
                vec![
                    action_row(
                        tr("Play Chime"),
                        theme::SYSTEM_BLUE,
                        chime_on.then_some(Message::PreviewChimeSound),
                        access,
                    ),
                    action_row(
                        tr("Test Doorbell"),
                        theme::SYSTEM_BLUE,
                        Some(Message::TestDoorbell),
                        access,
                    ),
                ],
                access,
            ),
            Some(if chime_on {
                tr("Test Doorbell shows the doorbell screen as a real ring would.")
            } else {
                tr(
                    "Test Doorbell shows the doorbell screen as a real ring would. Play Chime is \
                    not available while the chime is switched off.",
                )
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
        tr("Not Responding").to_string()
    }
}

/// Draws Climate & Sensors: the room sensor, the thermostat, and the temperature unit.
pub(super) fn climate<'a>(ctx: Context<'a>) -> Element<'a, Message> {
    let access = ctx.access;
    let unit = ctx.prefs.temp_unit;
    let climate = &ctx.snapshot.climate;

    let sensor = &climate.pi_sensor;
    let sensor_rows =
        if sensor.online {
            let mut rows = vec![value_row(
                homeview_core::config::room_sensor_label(sensor.label.as_str()),
                sensor_reading(sensor, unit),
                access,
            )];
            if let Some(humidity) = sensor.humidity_percent {
                rows.push(value_row(
                    tr("Humidity"),
                    format!("{}%", humidity.round()),
                    access,
                ));
            }
            if !sensor.updated_at.trim().is_empty() {
                rows.push(value_row(tr("Updated"), sensor.updated_at.as_str(), access));
            }
            rows
        } else {
            vec![note_row(
            Some(tr("No temperature sensor found")),
            tr("An SHT45 (I2C) or DS18B20 (1-Wire) sensor on the Raspberry Pi is found by itself \
                and its reading appears here and on the Home Screen."),
            access,
        )]
        };

    let mut sections = vec![section(
        Some(tr("Room Sensor")),
        group(sensor_rows, access),
        None,
        access,
    )];
    // With more than one sensor on the pin, choose which one is the room's.
    let found = &ctx.system.sensors;
    if found.len() > 1 {
        let chosen = ctx.system.room_sensor.as_deref();
        let rows = found
            .iter()
            .enumerate()
            .map(|(index, sensor)| {
                let is_chosen = match chosen {
                    Some(id) => id == sensor.id,
                    None => index == 0,
                };
                GroupRow::Tappable(
                    framed(
                        row![
                            row_label(trf!("Sensor {id}", id = sensor.id), access)
                                .width(Length::Fill),
                            if is_chosen {
                                crate::widgets::glyphs::glyph(
                                    crate::widgets::glyphs::Glyph::Tick,
                                    18.0,
                                    theme::SYSTEM_BLUE,
                                )
                            } else {
                                iced::widget::Space::with_width(Length::Fixed(18.0)).into()
                            },
                        ]
                        .align_y(iced::Alignment::Center),
                    ),
                    Message::System(SystemMessage::ChooseRoomSensor(Some(sensor.id.clone()))),
                )
            })
            .collect();
        sections.push(section(
            Some(tr("Which Sensor")),
            group(rows, access),
            Some(tr("The choice is used from the next time Homeview starts.")),
            access,
        ));
    }
    // A thermostat has its own group once one is connected.
    if climate.thermostat_available {
        sections.push(section(
            Some(tr("Thermostat")),
            group(
                vec![
                    value_row(
                        tr("Target"),
                        unit.format_with_unit(climate.target_celsius),
                        access,
                    ),
                    value_row(tr("Mode"), climate.mode.label(), access),
                ],
                access,
            ),
            None,
            access,
        ));
    }
    // The thermostat's own sensors, when it is connected and reports any.
    if climate.thermostat_available && !climate.external_sensors.is_empty() {
        let rows = climate
            .external_sensors
            .iter()
            .map(|sensor| value_row(sensor.label.as_str(), sensor_reading(sensor, unit), access))
            .collect();
        sections.push(section(
            Some(tr("Thermostat Sensors")),
            group(rows, access),
            None,
            access,
        ));
    }
    sections.push(section(
        Some(tr("Temperature Unit")),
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
