//! What an integration's pane shows once it is set up: the saved details, what the device is
//! doing right now, a way to its controls, and how to remove it.

use homeview_core::accounts::{ConnectedAccount, IntegrationApp};
use homeview_core::models::{
    CameraFeedInfo, HomeStateSnapshot, LightBackend, LightDevice, TransportState,
};
use homeview_i18n::{tr, tr_as, trf};
use iced::widget::{column, row, text};
use iced::{Alignment, Color, Element, Length};

use super::phone_card::phone_section;
use super::rows::{
    action_row, capsule_button, card, dot, framed, group, nav_row, note_row, row_label, row_value,
    section, value_row, ButtonRole, GroupRow,
};
use super::status::AppStatus;
use super::Context;
use crate::app::Message;
use crate::theme::{self, space, type_scale, UiAccessSettings};

/// The room heading for lights that have no room.
fn no_room() -> &'static str {
    tr("Other")
}

/// Everything under the header of an integration that is set up.
pub(super) fn sections<'a>(
    app: IntegrationApp,
    account: &'a ConnectedAccount,
    status: AppStatus,
    ctx: Context<'a>,
) -> Vec<Element<'a, Message>> {
    let access = ctx.access;
    let mut sections = vec![saved_details(app, account, access)];

    if status == AppStatus::Connected {
        sections.extend(live_sections(app, account, ctx.snapshot, access));
    } else {
        sections.push(group(
            vec![note_row(
                None,
                trf!(
                    "What {app} is doing is shown here once it is connected.",
                    app = app.title()
                ),
                access,
            )],
            access,
        ));
    }

    // Inside the Setup Assistant nothing else can open, so the way to the app is left out.
    if !ctx.in_setup {
        sections.push(group(vec![shortcut_row(app, ctx.snapshot, access)], access));
    }

    if app == IntegrationApp::Wiz {
        sections.push(section(
            None,
            group(
                vec![action_row(
                    tr("Find More Lights"),
                    theme::SYSTEM_BLUE,
                    Some(Message::StartDiscovery(app)),
                    access,
                )],
                access,
            ),
            Some(tr(
                "Searches this Wi-Fi for WiZ lights that are switched on.",
            )),
            access,
        ));
        // WiZ lights do not know their own names; the phone page is where they are named.
        sections.push(phone_section(
            app,
            app.scan_headline(),
            ctx.qr_sessions.get(&app),
            access,
        ));
    }

    sections.push(removal(app, ctx.confirm_sign_out == Some(app), access));
    sections
}

/// The heading over the saved details.
fn details_header(app: IntegrationApp) -> &'static str {
    match app {
        IntegrationApp::Spotify => tr("Account"),
        IntegrationApp::Sonos => tr("Speaker"),
        IntegrationApp::Eufy => tr("Helper"),
        IntegrationApp::PhilipsHue => tr("Bridge"),
        IntegrationApp::Wiz => tr("Connection"),
    }
}

/// The rows saved when the integration was set up. Empty values are left out.
fn saved_details<'a>(
    app: IntegrationApp,
    account: &'a ConnectedAccount,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let rows = [
        (tr("Name"), &account.display_name),
        (app.account_field_label(), &account.account_id),
        (app.detail_field_label(), &account.plan_or_detail),
        (tr_as("detail", "Set Up"), &account.connected_at),
    ]
    .into_iter()
    .filter(|(_, value)| !value.trim().is_empty())
    .map(|(label, value)| value_row(label, value.as_str(), access))
    .collect();
    section(Some(details_header(app)), group(rows, access), None, access)
}

/// What the device is doing right now, from the latest state the hub reported.
fn live_sections<'a>(
    app: IntegrationApp,
    account: &'a ConnectedAccount,
    snapshot: &'a HomeStateSnapshot,
    access: UiAccessSettings,
) -> Vec<Element<'a, Message>> {
    match app {
        IntegrationApp::PhilipsHue => light_sections(LightBackend::PhilipsHue, snapshot, access),
        IntegrationApp::Wiz => light_sections(LightBackend::Wiz, snapshot, access),
        IntegrationApp::Sonos => vec![now_playing(snapshot, access)],
        IntegrationApp::Spotify => vec![spotify_library(account, snapshot, access)],
        IntegrationApp::Eufy => vec![camera_list(&snapshot.cameras, access)],
    }
}

/// The lights of one kind, split into rooms in the order the rooms first appear.
fn lights_by_room(lights: &[LightDevice], backend: LightBackend) -> Vec<(&str, Vec<&LightDevice>)> {
    let mut rooms: Vec<(&str, Vec<&LightDevice>)> = Vec::new();
    for light in lights.iter().filter(|light| light.backend == backend) {
        let room = match light.room.trim() {
            "" => no_room(),
            named => named,
        };
        match rooms.iter_mut().find(|(name, _)| *name == room) {
            Some((_, in_room)) => in_room.push(light),
            None => rooms.push((room, vec![light])),
        }
    }
    rooms
}

/// What a light's row says on the right: whether it is on and how bright, or that it is not
/// answering.
fn light_state(light: &LightDevice) -> String {
    if !light.reachable {
        tr("Not Reachable").to_string()
    } else if light.on {
        trf!("On · {percent}%", percent = light.brightness)
    } else {
        tr("Off").to_string()
    }
}

/// "3 of 6 on" for the lights of one kind.
fn lights_on_summary(lights: &[LightDevice], backend: LightBackend) -> String {
    let of_kind = || lights.iter().filter(move |light| light.backend == backend);
    trf!(
        "{on} of {total} on",
        on = of_kind().filter(|light| light.on).count(),
        total = of_kind().count()
    )
}

/// One section per room, each listing its lights with their state.
fn light_sections<'a>(
    backend: LightBackend,
    snapshot: &'a HomeStateSnapshot,
    access: UiAccessSettings,
) -> Vec<Element<'a, Message>> {
    let rooms = lights_by_room(&snapshot.lights, backend);
    if rooms.is_empty() {
        return vec![section(
            Some(tr("Lights")),
            group(
                vec![note_row(
                    None,
                    tr("No lights have been reported yet."),
                    access,
                )],
                access,
            ),
            None,
            access,
        )];
    }
    rooms
        .into_iter()
        .map(|(room, lights)| {
            let rows = lights
                .into_iter()
                .map(|light| light_row(light, access))
                .collect();
            section(Some(room), group(rows, access), None, access)
        })
        .collect()
}

/// One light: a dot in its colour, its name, and its state.
fn light_row<'a>(light: &'a LightDevice, access: UiAccessSettings) -> GroupRow<'a> {
    let [r, g, b] = light.display_rgb();
    let state_color = if light.reachable {
        theme::IOS_GRAY
    } else {
        theme::SYSTEM_ORANGE
    };
    GroupRow::Plain(framed(
        row![
            dot(12.0, Color::from_rgb8(r, g, b), None),
            row_label(light.name.as_str(), access),
            row_value(light_state(light), state_color, access),
        ]
        .spacing(space::M)
        .align_y(Alignment::Center),
    ))
}

/// What the speaker is playing and how loud it is.
fn now_playing<'a>(
    snapshot: &'a HomeStateSnapshot,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let sonos = &snapshot.sonos;
    let mut rows = Vec::new();
    if sonos.has_track() {
        rows.push(value_row(tr("Track"), sonos.track_title.as_str(), access));
        if !sonos.artist.trim().is_empty() {
            rows.push(value_row(tr("Artist"), sonos.artist.as_str(), access));
        }
        rows.push(value_row(
            tr("Status"),
            match sonos.transport {
                TransportState::Playing => tr("Playing"),
                TransportState::Paused => tr("Paused"),
                TransportState::Stopped => tr("Stopped"),
            },
            access,
        ));
    } else {
        rows.push(value_row(tr("Status"), tr("Nothing Playing"), access));
    }
    rows.push(value_row(
        tr("Volume"),
        if sonos.muted {
            tr("Muted").to_string()
        } else {
            format!("{}%", sonos.volume)
        },
        access,
    ));
    section(Some(tr("Now Playing")), group(rows, access), None, access)
}

/// Who is signed in to Spotify, how many playlists arrived, and where music will start.
fn spotify_library<'a>(
    account: &'a ConnectedAccount,
    snapshot: &'a HomeStateSnapshot,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let spotify = &snapshot.spotify;
    let signed_in_as = if spotify.account_label.trim().is_empty() {
        account.display_name.as_str()
    } else {
        spotify.account_label.as_str()
    };
    let mut rows = vec![
        value_row(tr("Signed In As"), signed_in_as, access),
        value_row(tr("Playlists"), spotify.playlists.len().to_string(), access),
    ];
    if spotify.target_speaker.trim().is_empty() {
        rows.push(note_row(
            Some(tr("Plays On")),
            tr("Music starts on whichever device is active in your Spotify account."),
            access,
        ));
    } else {
        rows.push(value_row(
            tr("Plays On"),
            spotify.target_speaker.as_str(),
            access,
        ));
    }
    section(Some(tr("Music")), group(rows, access), None, access)
}

/// What a camera's row says under its name.
fn camera_kind(camera: &CameraFeedInfo) -> &'static str {
    if camera.is_doorbell {
        tr("Doorbell")
    } else {
        tr("Camera")
    }
}

/// What a camera's row says on the right: that it is offline, or its battery level when it
/// reports one.
fn camera_state(camera: &CameraFeedInfo) -> String {
    match (camera.online, camera.battery_percent) {
        (false, _) => tr("Offline").to_string(),
        (true, Some(percent)) => trf!("Battery {percent}%", percent = percent),
        (true, None) => String::new(),
    }
}

/// The cameras the helper reported, each with whether it is the doorbell and its battery.
fn camera_list<'a>(
    cameras: &'a [CameraFeedInfo],
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let rows = if cameras.is_empty() {
        vec![note_row(
            None,
            tr("No cameras have been reported yet."),
            access,
        )]
    } else {
        cameras
            .iter()
            .map(|camera| {
                GroupRow::Plain(framed(
                    row![
                        column![
                            row_label(camera.name.as_str(), access),
                            text(camera_kind(camera))
                                .size(access.px(type_scale::FOOTNOTE))
                                .color(theme::IOS_GRAY),
                        ]
                        .spacing(2),
                        row_value(
                            camera_state(camera),
                            if camera.online {
                                theme::IOS_GRAY
                            } else {
                                theme::SYSTEM_ORANGE
                            },
                            access,
                        ),
                    ]
                    .spacing(space::L)
                    .align_y(Alignment::Center),
                ))
            })
            .collect()
    };
    section(Some(tr("Cameras")), group(rows, access), None, access)
}

/// The row that opens the sheet where the integration's devices are controlled.
fn shortcut_row<'a>(
    app: IntegrationApp,
    snapshot: &'a HomeStateSnapshot,
    access: UiAccessSettings,
) -> GroupRow<'a> {
    let lights = |backend| lights_on_summary(&snapshot.lights, backend);
    match app {
        IntegrationApp::Spotify => nav_row(
            tr("Open Music"),
            "",
            Message::OpenSpotifyFromSettings,
            access,
        ),
        IntegrationApp::Sonos => nav_row(
            tr("Open Speaker Controls"),
            "",
            Message::OpenSonosFromSettings,
            access,
        ),
        IntegrationApp::Eufy => nav_row(
            tr("Open Cameras"),
            "",
            Message::OpenEufyFromSettings,
            access,
        ),
        IntegrationApp::PhilipsHue => nav_row(
            tr("Open Lighting"),
            lights(LightBackend::PhilipsHue),
            Message::OpenLightsFromSettings,
            access,
        ),
        IntegrationApp::Wiz => nav_row(
            tr("Open Lighting"),
            lights(LightBackend::Wiz),
            Message::OpenLightsFromSettings,
            access,
        ),
    }
}

/// The label of the row and button that remove the integration.
fn removal_label(app: IntegrationApp) -> String {
    match app {
        IntegrationApp::Spotify => tr("Sign Out").to_string(),
        _ => trf!("Remove {app}", app = app.title()),
    }
}

/// The question asked before removing.
fn removal_question(app: IntegrationApp) -> String {
    match app {
        IntegrationApp::Spotify => tr("Sign Out of Spotify?").to_string(),
        _ => trf!("Remove {app}?", app = app.title()),
    }
}

/// What removing does and does not do, in a sentence or two.
fn removal_note(app: IntegrationApp) -> &'static str {
    match app {
        IntegrationApp::Spotify => tr(
            "Removes the Spotify sign-in from this display. Your Spotify account is not changed.",
        ),
        IntegrationApp::Sonos => {
            tr("The speaker itself is not changed; this display just stops controlling it.")
        }
        IntegrationApp::Eufy => {
            tr("Cameras and the helper are not changed; this display just stops showing them.")
        }
        IntegrationApp::PhilipsHue => {
            tr("Lights stay as they are; this display just stops controlling them.")
        }
        IntegrationApp::Wiz => tr(
            "Lights stay as they are; this display stops controlling them and forgets their \
             names and rooms.",
        ),
    }
}

/// The last section: a red row that asks to remove the integration, or, once tapped, the
/// question with Cancel and the red button that really removes it.
fn removal<'a>(
    app: IntegrationApp,
    confirming: bool,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    if !confirming {
        return section(
            None,
            group(
                vec![action_row(
                    removal_label(app),
                    theme::SYSTEM_RED,
                    Some(Message::RequestSignOut(app)),
                    access,
                )],
                access,
            ),
            Some(removal_note(app)),
            access,
        );
    }
    card(
        column![
            column![
                text(removal_question(app))
                    .size(access.px(type_scale::HEADLINE))
                    .font(theme::FONT_SEMIBOLD)
                    .color(theme::TEXT_PRIMARY),
                text(removal_note(app))
                    .size(access.px(type_scale::BODY))
                    .color(theme::TEXT_SECONDARY),
            ]
            .spacing(space::S)
            .width(Length::Fill),
            row![
                capsule_button(
                    tr("Cancel"),
                    ButtonRole::Secondary,
                    Message::CancelSignOut,
                    access
                ),
                capsule_button(
                    removal_label(app),
                    ButtonRole::Destructive,
                    Message::ConfirmSignOut(app),
                    access,
                ),
            ]
            .spacing(space::M),
        ]
        .spacing(space::L),
        space::XL,
        access,
    )
}

#[cfg(test)]
mod tests {
    use homeview_core::models::ColorMode;

    use super::*;

    fn light(name: &str, room: &str, backend: LightBackend, on: bool) -> LightDevice {
        LightDevice {
            id: name.to_lowercase(),
            name: name.into(),
            room: room.into(),
            backend,
            on,
            brightness: 80,
            color_temp_kelvin: 2700,
            rgb: [255, 255, 255],
            color_mode: ColorMode::Temperature,
            reachable: true,
            supports_color: true,
            supports_temperature: true,
        }
    }

    fn camera(is_doorbell: bool, online: bool, battery_percent: Option<u8>) -> CameraFeedInfo {
        CameraFeedInfo {
            id: "cam".into(),
            name: "Front Door".into(),
            is_doorbell,
            online,
            battery_percent,
            motion_detected: false,
            resolution_label: String::new(),
            feed: Default::default(),
        }
    }

    #[test]
    fn lights_are_grouped_by_room_in_first_seen_order_for_one_kind_only() {
        let lights = [
            light("Sofa", "Living Room", LightBackend::PhilipsHue, true),
            light("Island", "Kitchen", LightBackend::Wiz, true),
            light("Desk", "Studio", LightBackend::PhilipsHue, false),
            light("Shelf", "Living Room", LightBackend::PhilipsHue, false),
            light("Spare", "  ", LightBackend::PhilipsHue, false),
        ];
        let rooms = lights_by_room(&lights, LightBackend::PhilipsHue);
        let names: Vec<(&str, Vec<&str>)> = rooms
            .iter()
            .map(|(room, in_room)| (*room, in_room.iter().map(|l| l.name.as_str()).collect()))
            .collect();
        assert_eq!(
            names,
            vec![
                ("Living Room", vec!["Sofa", "Shelf"]),
                ("Studio", vec!["Desk"]),
                (no_room(), vec!["Spare"]),
            ]
        );
        assert!(lights_by_room(&[], LightBackend::Wiz).is_empty());
    }

    #[test]
    fn a_light_says_whether_it_is_on_off_or_not_answering() {
        let mut lamp = light("Sofa", "Living Room", LightBackend::PhilipsHue, true);
        assert_eq!(light_state(&lamp), "On · 80%");
        lamp.on = false;
        assert_eq!(light_state(&lamp), "Off");
        lamp.reachable = false;
        assert_eq!(light_state(&lamp), "Not Reachable");
    }

    #[test]
    fn the_summary_counts_only_lights_of_its_own_kind() {
        let lights = [
            light("Sofa", "Living Room", LightBackend::PhilipsHue, true),
            light("Desk", "Studio", LightBackend::PhilipsHue, false),
            light("Island", "Kitchen", LightBackend::Wiz, true),
        ];
        assert_eq!(
            lights_on_summary(&lights, LightBackend::PhilipsHue),
            "1 of 2 on"
        );
        assert_eq!(lights_on_summary(&lights, LightBackend::Wiz), "1 of 1 on");
    }

    #[test]
    fn a_camera_shows_its_battery_unless_it_is_offline_or_has_none() {
        assert_eq!(camera_state(&camera(true, true, Some(92))), "Battery 92%");
        assert_eq!(camera_state(&camera(false, true, None)), "");
        assert_eq!(camera_state(&camera(false, false, Some(40))), "Offline");
        assert_eq!(camera_kind(&camera(true, true, None)), "Doorbell");
        assert_eq!(camera_kind(&camera(false, true, None)), "Camera");
    }

    #[test]
    fn spotify_is_signed_out_of_and_the_others_are_removed() {
        assert_eq!(removal_label(IntegrationApp::Spotify), "Sign Out");
        assert_eq!(
            removal_label(IntegrationApp::PhilipsHue),
            "Remove Philips Hue"
        );
        assert_eq!(removal_question(IntegrationApp::Wiz), "Remove WiZ?");
        for app in IntegrationApp::ALL {
            assert!(!removal_note(app).is_empty());
        }
    }
}
