//! The doorbell takeover: a ring covers whatever is on screen until it is dismissed or its
//! countdown ends.

use std::collections::HashMap;

use homeview_core::models::{CameraFeedInfo, DoorbellAlert};
use homeview_i18n::{tr, trf, trn};
use iced::widget::{column, container, image, row, stack, text, Space};
use iced::{Alignment, Color, Element, Length};

use crate::app::Message;
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::views::camera_fullscreen::{feed_picture, picture_frame, picture_height};
use crate::views::sonos_modal::{Capsule, CapsuleLook};
use crate::widgets::icon::{icon, IconKind};
use crate::widgets::now_playing::pulse_rings;

const CARD_WIDTH: f32 = 1640.0;
const CARD_PADDING: f32 = 32.0;
/// Width of the column beside the picture that says who rang and holds the buttons.
const SIDE_WIDTH: f32 = 420.0;
const COLUMN_GAP: f32 = 40.0;
const PICTURE_WIDTH: f32 = CARD_WIDTH - 2.0 * CARD_PADDING - SIDE_WIDTH - COLUMN_GAP;
const BUTTON_HEIGHT: f32 = 64.0;
/// Across the ring indicator, rings included.
const RING_SIZE: f32 = 124.0;

/// The line that says when the takeover will close by itself.
fn countdown_label(remaining_secs: u32, held: bool) -> String {
    if held {
        tr("Stays open until dismissed").to_string()
    } else {
        trn!(
            remaining_secs,
            "Closes in {n} second",
            "Closes in {n} seconds"
        )
    }
}

/// The doorbell card: the picture from the door beside who rang, when, and the buttons to
/// answer it with. The stage centres it, darkens everything behind it and keeps touches away
/// from what is underneath.
pub fn view<'a>(
    alert: &'a DoorbellAlert,
    camera: Option<&'a CameraFeedInfo>,
    timer_held: bool,
    frames: &'a HashMap<String, image::Handle>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let picture = match camera {
        Some(camera) => feed_picture(
            &camera.feed,
            frames.get(&camera.id),
            PICTURE_WIDTH,
            None,
            access,
        ),
        None => picture_frame(no_camera(access), PICTURE_WIDTH, access),
    };

    container(
        row![
            picture,
            container(side_column(alert, timer_held, access))
                .width(Length::Fixed(SIDE_WIDTH))
                .height(Length::Fixed(picture_height(PICTURE_WIDTH))),
        ]
        .spacing(COLUMN_GAP),
    )
    .width(Length::Fixed(CARD_WIDTH))
    .padding(CARD_PADDING)
    .style(theme::glass_modal_sheet(access.high_contrast))
    .into()
}

/// Shown in the picture area when the bell that rang has no camera.
fn no_camera<'a>(access: UiAccessSettings) -> Element<'a, Message> {
    container(
        column![
            icon(IconKind::Bell, 72.0, theme::TEXT_TERTIARY),
            text(tr("No camera is linked to this doorbell"))
                .size(access.px(type_scale::HEADLINE))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::TEXT_SECONDARY),
        ]
        .spacing(space::L)
        .align_x(Alignment::Center),
    )
    .center(Length::Fill)
    .into()
}

/// Beside the picture: the ringing bell, where it rang and when, how long the takeover stays,
/// and the three buttons.
fn side_column<'a>(
    alert: &'a DoorbellAlert,
    timer_held: bool,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let bell = stack![
        pulse_rings(RING_SIZE, theme::SYSTEM_GREEN, !access.reduce_motion),
        container(icon(
            IconKind::Bell,
            RING_SIZE * 0.26,
            Color::from_rgb(0.03, 0.12, 0.05)
        ))
        .center(Length::Fill),
    ];

    let heading = column![
        text(tr("DOORBELL"))
            .size(access.px(type_scale::FOOTNOTE))
            .font(theme::FONT_BOLD)
            .color(theme::SYSTEM_GREEN),
        // A long name wraps onto a second line rather than being cut: it is the one thing
        // on this screen that has to be read.
        text(&alert.camera_name)
            .size(access.px(type_scale::LARGE_TITLE + 6.0))
            .font(theme::FONT_BOLD)
            .color(theme::TEXT_PRIMARY),
        text(trf!("Rang at {time}", time = alert.triggered_at))
            .size(access.px(type_scale::HEADLINE))
            .color(theme::TEXT_SECONDARY),
        text(countdown_label(alert.remaining_secs, timer_held))
            .size(access.px(type_scale::BODY))
            .color(theme::TEXT_TERTIARY),
    ]
    .spacing(space::XS);

    let wide = |label, glyph, look| Capsule {
        glyph,
        look,
        width: Length::Fill,
        height: BUTTON_HEIGHT,
        ..Capsule::new(label)
    };
    let dismiss = wide(
        tr("Dismiss"),
        None,
        CapsuleLook::Primary(theme::SYSTEM_WHITE),
    )
    .view(Some(Message::DismissDoorbell), access);
    let hold = wide(
        if timer_held {
            tr("Resume Countdown")
        } else {
            tr("Keep Open")
        },
        Some(IconKind::Pin),
        CapsuleLook::Quiet,
    )
    .view(Some(Message::ToggleHoldDoorbell), access);
    // Once the chime is muted it stays muted for this ring; the button says so and rests.
    let mute = if alert.chime_muted {
        wide(
            tr("Chime Muted"),
            Some(IconKind::SpeakerMute),
            CapsuleLook::Quiet,
        )
        .view(None, access)
    } else {
        wide(
            tr("Mute Chime"),
            Some(IconKind::SpeakerWave),
            CapsuleLook::Quiet,
        )
        .view(Some(Message::MuteDoorbellChime), access)
    };

    column![
        bell,
        Space::with_height(Length::Fixed(space::L)),
        heading,
        Space::with_height(Length::Fill),
        column![dismiss, hold, mute].spacing(space::M),
    ]
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_countdown_reads_naturally() {
        assert_eq!(countdown_label(41, false), "Closes in 41 seconds");
        assert_eq!(countdown_label(1, false), "Closes in 1 second");
        assert_eq!(countdown_label(0, false), "Closes in 0 seconds");
        assert_eq!(countdown_label(41, true), "Stays open until dismissed");
    }

    #[test]
    fn the_card_fits_both_screens() {
        let card_height = picture_height(PICTURE_WIDTH) + 2.0 * CARD_PADDING;
        assert!(CARD_WIDTH <= 1920.0 - 2.0 * 80.0);
        assert!(card_height <= 1080.0 - 2.0 * 80.0, "{card_height}");
    }
}
