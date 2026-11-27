//! What an integration's pane shows while it is being set up: the way to start, and each
//! stage of searching and connecting.

use homeview_core::accounts::{IntegrationApp, PairingSession};
use homeview_core::setup::{FoundDevice, SetupState};
use homeview_i18n::{tr, trf};
use iced::widget::{column, container, image, row, text};
use iced::{alignment, Alignment, Background, Border, Color, Element, Length, Theme};

use super::countdown_ring::countdown_ring;
use super::phone_card::phone_section;
use super::rows::{
    action_row, activity, capsule_button, card, chevron, framed, group, row_label, section,
    ButtonRole, GroupRow, ROW_INSET,
};
use crate::app::Message;
use crate::theme::{self, space, type_scale, UiAccessSettings};

/// The widest a line of a stage's explanation runs before it wraps.
const STAGE_TEXT_WIDTH: f32 = 840.0;
/// Size of the spinner, ring or symbol at the top of a stage card.
const STAGE_MARK: f32 = 44.0;

/// What a search is looking for, as the text under the spinner.
fn searching_title(app: IntegrationApp) -> &'static str {
    match app {
        IntegrationApp::PhilipsHue => tr("Looking for Your Hue Bridge…"),
        IntegrationApp::Sonos => tr("Looking for Sonos Speakers…"),
        IntegrationApp::Wiz => tr("Looking for WiZ Lights…"),
        IntegrationApp::Eufy => tr("Looking for the Eufy Helper…"),
        IntegrationApp::Spotify => tr("Searching…"),
    }
}

/// The heading and the advice shown when a search found nothing.
fn nothing_found_words(app: IntegrationApp) -> (&'static str, &'static str) {
    match app {
        IntegrationApp::PhilipsHue => (
            tr("No Hue Bridge Found"),
            tr(
                "Check that the bridge is powered and on the same network as this display. \
                Finding it automatically also needs the bridge to be connected to the internet. \
                If it still cannot be found, type its address on your phone instead.",
            ),
        ),
        IntegrationApp::Sonos => (
            tr("No Speakers Found"),
            tr(
                "Check that the speaker is powered on and connected to the same Wi-Fi as this \
                display. If it still cannot be found, type its address on your phone instead.",
            ),
        ),
        IntegrationApp::Wiz => (
            tr("No Lights Found"),
            tr(
                "Check that the lights are switched on at the wall and connected to the same \
                Wi-Fi as this display.",
            ),
        ),
        IntegrationApp::Eufy => (
            tr("No Helper Found"),
            tr(
                "Check that eufy-security-ws is running, or type its address on your phone \
                instead.",
            ),
        ),
        IntegrationApp::Spotify => (tr("Nothing Found"), tr("Sign in from your phone instead.")),
    }
}

/// Above the list of what a search found.
fn found_header(app: IntegrationApp) -> &'static str {
    match app {
        IntegrationApp::PhilipsHue => tr("Choose Your Bridge"),
        IntegrationApp::Sonos => tr("Choose a Speaker"),
        _ => tr("Found on Your Network"),
    }
}

/// Below the list of what a search found: what choosing one leads to.
fn found_footer(app: IntegrationApp) -> Option<&'static str> {
    match app {
        IntegrationApp::PhilipsHue => Some(tr(
            "Next you will be asked to press the round button on the bridge.",
        )),
        IntegrationApp::Sonos => Some(tr("This display controls one speaker.")),
        _ => None,
    }
}

/// The second line of a found device's row: its model and address, without saying the same
/// thing twice.
fn found_device_detail(device: &FoundDevice) -> String {
    if device.detail.is_empty() || device.detail == device.address {
        device.address.clone()
    } else if device.address.is_empty() {
        device.detail.clone()
    } else {
        format!("{} · {}", device.detail, device.address)
    }
}

/// Everything under the header of an integration that has no saved setup: how to start when
/// nothing is happening, otherwise the stage the attempt has reached.
pub(super) fn sections<'a>(
    app: IntegrationApp,
    state: Option<&'a SetupState>,
    session: Option<&'a (PairingSession, image::Handle)>,
    access: UiAccessSettings,
) -> Vec<Element<'a, Message>> {
    let phone = || phone_section(app, app.scan_headline(), session, access);
    match state {
        None | Some(SetupState::Idle) => match app.discovery_label() {
            Some(label) => vec![start_card(app, label, access), phone()],
            // Nothing to search for: the phone is the way in.
            None => vec![summary(app, access), phone()],
        },
        Some(state @ SetupState::Found(_)) => stage(app, state, false, access)
            .into_iter()
            .chain([group(
                vec![action_row(
                    tr("Search Again"),
                    theme::SYSTEM_BLUE,
                    Some(Message::StartDiscovery(app)),
                    access,
                )],
                access,
            )])
            .collect(),
        Some(state @ (SetupState::NothingFound | SetupState::Failed(_))) => {
            stage(app, state, false, access)
                .into_iter()
                .chain([phone()])
                .collect()
        }
        Some(state) => stage(app, state, false, access).into_iter().collect(),
    }
}

/// The stage a search or connection attempt has reached, for showing above the details of an
/// integration that is already set up (WiZ looks for more lights from there). Nothing when
/// no attempt is under way.
pub(super) fn progress<'a>(
    app: IntegrationApp,
    state: Option<&'a SetupState>,
    access: UiAccessSettings,
) -> Option<Element<'a, Message>> {
    stage(app, state?, true, access)
}

/// How the integration connects, as a paragraph on the pane itself.
fn summary<'a>(app: IntegrationApp, access: UiAccessSettings) -> Element<'a, Message> {
    container(
        text(app.connection_summary())
            .size(access.px(type_scale::BODY))
            .color(theme::TEXT_SECONDARY),
    )
    .padding([0.0, ROW_INSET])
    .into()
}

/// The card that starts setup from the display: how the integration connects, and the button
/// that searches for it.
fn start_card<'a>(
    app: IntegrationApp,
    label: &'static str,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    card(
        column![
            text(app.connection_summary())
                .size(access.px(type_scale::BODY))
                .color(theme::TEXT_SECONDARY),
            capsule_button(
                label,
                ButtonRole::Primary,
                Message::StartDiscovery(app),
                access
            ),
        ]
        .spacing(space::L),
        space::XL,
        access,
    )
}

/// Draws one stage of setup. `dismissible` adds a Close button to the stages that would
/// otherwise stay on screen (used when the integration is already set up and the stage sits
/// above its details).
fn stage<'a>(
    app: IntegrationApp,
    state: &'a SetupState,
    dismissible: bool,
    access: UiAccessSettings,
) -> Option<Element<'a, Message>> {
    let cancel = || {
        capsule_button(
            tr("Cancel"),
            ButtonRole::Secondary,
            Message::CancelSetup(app),
            access,
        )
    };
    let retry = |label: &'static str| {
        let mut buttons = vec![capsule_button(
            label,
            ButtonRole::Primary,
            Message::StartDiscovery(app),
            access,
        )];
        if dismissible {
            buttons.push(capsule_button(
                tr("Close"),
                ButtonRole::Secondary,
                Message::CancelSetup(app),
                access,
            ));
        }
        buttons
    };
    let spinner = || activity(STAGE_MARK, theme::TEXT_SECONDARY, access);

    Some(match state {
        SetupState::Idle => return None,
        SetupState::Searching => stage_card(
            spinner(),
            searching_title(app).to_string(),
            tr("This takes a few seconds.").to_string(),
            vec![cancel()],
            access,
        ),
        SetupState::Found(devices) => section(
            Some(found_header(app)),
            group(
                devices
                    .iter()
                    .map(|device| found_device_row(app, device, access))
                    .collect(),
                access,
            ),
            found_footer(app),
            access,
        ),
        SetupState::NothingFound => {
            let (title, advice) = nothing_found_words(app);
            stage_card(
                symbol("?", theme::IOS_GRAY, access),
                title.to_string(),
                advice.to_string(),
                retry(tr("Search Again")),
                access,
            )
        }
        SetupState::WaitingForLinkButton {
            bridge_name,
            seconds_left,
        } => stage_card(
            countdown_ring(*seconds_left, access),
            trf!("Press the Button on {bridge}", bridge = bridge_name),
            tr(
                "Press the round button on top of the bridge. This display connects as soon as \
                 it is pressed.",
            )
            .to_string(),
            vec![cancel()],
            access,
        ),
        SetupState::Connecting(detail) => stage_card(
            spinner(),
            tr("Connecting…").to_string(),
            detail.clone(),
            // A Spotify sign-in is finished on the phone and cannot be stopped from here.
            if app == IntegrationApp::Spotify {
                Vec::new()
            } else {
                vec![cancel()]
            },
            access,
        ),
        SetupState::Failed(message) => stage_card(
            symbol("!", theme::SYSTEM_ORANGE, access),
            if app == IntegrationApp::Spotify {
                tr("Not Signed In").to_string()
            } else {
                tr("Not Connected").to_string()
            },
            message.clone(),
            // Spotify has nothing to try again from the display; the phone card is the way.
            if app == IntegrationApp::Spotify {
                Vec::new()
            } else {
                retry(tr("Try Again"))
            },
            access,
        ),
    })
}

/// Splits a paragraph into its sentences, breaking after a full stop that is followed by a
/// space and a capital letter. Addresses such as 192.168.1.5 stay whole.
fn sentences(paragraph: &str) -> Vec<&str> {
    let mut sentences = Vec::new();
    let mut start = 0;
    for (idx, _) in paragraph.match_indices(". ") {
        let next = paragraph[idx + 2..].chars().next();
        if next.is_some_and(char::is_uppercase) {
            sentences.push(paragraph[start..=idx].trim());
            start = idx + 1;
        }
    }
    let last = paragraph[start..].trim();
    if !last.is_empty() {
        sentences.push(last);
    }
    sentences
}

/// A card for one stage: something to look at, a heading, an explanation and its buttons,
/// all centred.
fn stage_card<'a>(
    mark: Element<'a, Message>,
    title: String,
    explanation: String,
    buttons: Vec<Element<'a, Message>>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut words = column![text(title)
        .size(access.px(type_scale::HEADLINE))
        .font(theme::FONT_SEMIBOLD)
        .color(theme::TEXT_PRIMARY)
        .width(Length::Fill)
        .align_x(alignment::Horizontal::Center)]
    .spacing(space::XS)
    .max_width(STAGE_TEXT_WIDTH);
    // One sentence per line: a wrapped paragraph would not be centred line by line.
    for sentence in sentences(&explanation) {
        words = words.push(
            text(sentence.to_string())
                .size(access.px(type_scale::BODY))
                .color(theme::TEXT_SECONDARY)
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Center),
        );
    }

    let mut content = column![mark, words]
        .spacing(space::L)
        .align_x(Alignment::Center)
        .width(Length::Fill);

    if !buttons.is_empty() {
        content = content.push(
            container(row(buttons).spacing(space::M)).padding(iced::Padding {
                top: space::S,
                ..iced::Padding::ZERO
            }),
        );
    }
    card(content, [space::XXL, space::XL], access)
}

/// A round mark with a single character in it, for stages that have no spinner: a question
/// mark when nothing was found, an exclamation mark when something went wrong.
fn symbol<'a>(
    character: &'static str,
    tint: Color,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let high_contrast = access.high_contrast;
    container(
        text(character)
            .size(type_scale::TITLE)
            .font(theme::FONT_BOLD)
            .color(tint),
    )
    .width(Length::Fixed(STAGE_MARK + space::M))
    .height(Length::Fixed(STAGE_MARK + space::M))
    .center_x(Length::Fixed(STAGE_MARK + space::M))
    .center_y(Length::Fixed(STAGE_MARK + space::M))
    .style(move |_theme: &Theme| container::Style {
        background: Some(Background::Color(Color { a: 0.16, ..tint })),
        border: Border {
            color: Color {
                a: if high_contrast { 0.7 } else { 0.0 },
                ..tint
            },
            width: 1.0,
            radius: 999.0.into(),
        },
        ..container::Style::default()
    })
    .into()
}

/// One thing the search found: its name, its model and address, and a chevron. Tapping it
/// chooses it.
fn found_device_row<'a>(
    app: IntegrationApp,
    device: &'a FoundDevice,
    access: UiAccessSettings,
) -> GroupRow<'a> {
    GroupRow::Tappable(
        framed(
            row![
                column![
                    row_label(device.name.as_str(), access),
                    text(found_device_detail(device))
                        .size(access.px(type_scale::FOOTNOTE))
                        .color(theme::IOS_GRAY),
                ]
                .spacing(2)
                .width(Length::Fill),
                chevron(),
            ]
            .spacing(space::M)
            .align_y(Alignment::Center),
        ),
        Message::ChooseFoundDevice(app, device.clone()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(detail: &str, address: &str) -> FoundDevice {
        FoundDevice {
            id: "id".into(),
            name: "Living Room".into(),
            address: address.into(),
            detail: detail.into(),
        }
    }

    #[test]
    fn a_found_device_shows_its_model_and_address_once_each() {
        assert_eq!(
            found_device_detail(&device("Sonos Arc", "192.168.1.60")),
            "Sonos Arc · 192.168.1.60"
        );
        // The Hue search reports the address as the detail too.
        assert_eq!(
            found_device_detail(&device("192.168.1.50", "192.168.1.50")),
            "192.168.1.50"
        );
        assert_eq!(
            found_device_detail(&device("", "192.168.1.50")),
            "192.168.1.50"
        );
        assert_eq!(found_device_detail(&device("Sonos One", "")), "Sonos One");
    }

    #[test]
    fn a_paragraph_is_split_into_sentences_but_addresses_stay_whole() {
        assert_eq!(
            sentences("No helper answered. Check that it is running."),
            vec!["No helper answered.", "Check that it is running."]
        );
        assert_eq!(
            sentences("Looking for the helper at ws://127.0.0.1:3000"),
            vec!["Looking for the helper at ws://127.0.0.1:3000"]
        );
        assert_eq!(
            sentences("No speaker answered at 192.168.1.60. Check the address."),
            vec!["No speaker answered at 192.168.1.60.", "Check the address."]
        );
        assert_eq!(sentences("One sentence."), vec!["One sentence."]);
        assert!(sentences("  ").is_empty());
    }

    #[test]
    fn every_integration_has_words_for_searching_and_finding_nothing() {
        for app in IntegrationApp::ALL {
            assert!(!searching_title(app).is_empty());
            let (title, advice) = nothing_found_words(app);
            assert!(!title.is_empty() && !advice.is_empty());
        }
    }

    #[test]
    fn the_hue_advice_mentions_the_internet_and_the_phone() {
        let (_, advice) = nothing_found_words(IntegrationApp::PhilipsHue);
        assert!(advice.contains("internet"));
        assert!(advice.contains("phone"));
    }
}
