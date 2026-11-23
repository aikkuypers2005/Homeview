//! The doorbell takeover: a ring covers whatever is on screen until it is dismissed or its
//! countdown ends.

use std::collections::HashMap;

use homeview_core::models::{CameraFeedInfo, DoorbellAlert};
use iced::widget::{column, container, image, mouse_area, row, stack, text, Space};
use iced::{Alignment, Background, Color, Element, Length, Vector};

use crate::app::Message;
use crate::theme::{self, space, type_scale, UiAccessSettings};
use crate::views::camera_fullscreen::{feed_picture, picture_frame, picture_height};
use crate::views::sonos_modal::{motion_phase, Capsule, CapsuleLook};
use crate::widgets::icon::{icon, IconKind};
use crate::widgets::motion::transformed;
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
/// How far below its place the card starts when the takeover appears.
const ENTRANCE_RISE: f32 = 56.0;
/// How large the card is drawn when the takeover appears, relative to its resting size.
const ENTRANCE_SCALE: f32 = 0.94;
/// How dark everything behind the card gets. Blending is done in linear light, where this
/// leaves the Home screen recognisable but far in the background.
const SCRIM: f32 = 0.93;

/// The line that says when the takeover will close by itself.
fn countdown_label(remaining_secs: u32, held: bool) -> String {
    match (held, remaining_secs) {
        (true, _) => "Stays open until dismissed".to_string(),
        (false, 1) => "Closes in 1 second".to_string(),
        (false, secs) => format!("Closes in {secs} seconds"),
    }
}

/// Offset and scale of the card for an entrance that is `progress` (0.0..=1.0) of the way in.
fn entrance(progress: f32) -> (Vector, f32) {
    let progress = if progress.is_finite() {
        progress.clamp(0.0, 1.0)
    } else {
        1.0
    };
    (
        Vector::new(0.0, (1.0 - progress) * ENTRANCE_RISE),
        ENTRANCE_SCALE + (1.0 - ENTRANCE_SCALE) * progress,
    )
}

/// The takeover: everything behind is darkened, and a card shows the picture from the door
/// beside who rang, when, and the buttons to answer it with.
pub fn view<'a>(
    alert: &'a DoorbellAlert,
    camera: Option<&'a CameraFeedInfo>,
    timer_held: bool,
    frames: &'a HashMap<String, image::Handle>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let progress = access.sheet_progress.clamp(0.0, 1.0);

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

    let card = container(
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
    .style(theme::glass_modal_sheet(access.high_contrast));

    // Nothing underneath can be touched while the door is being answered, and a stray touch
    // beside the card does not dismiss it.
    let scrim = mouse_area(
        container(Space::new(Length::Fill, Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_theme| container::Style {
                background: Some(Background::Color(Color::from_rgba(
                    0.0,
                    0.0,
                    0.0,
                    SCRIM * progress,
                ))),
                ..container::Style::default()
            }),
    )
    .on_press(Message::NoOp);

    let (offset, scale) = entrance(progress);
    stack![
        scrim,
        container(transformed(card, offset, scale)).center(Length::Fill),
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// Shown in the picture area when the bell that rang has no camera.
fn no_camera<'a>(access: UiAccessSettings) -> Element<'a, Message> {
    container(
        column![
            icon(IconKind::Bell, 72.0, theme::TEXT_TERTIARY),
            text("No camera is linked to this doorbell")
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
        pulse_rings(RING_SIZE, theme::SYSTEM_GREEN, motion_phase(access)),
        container(icon(
            IconKind::Bell,
            RING_SIZE * 0.26,
            Color::from_rgb(0.03, 0.12, 0.05)
        ))
        .center(Length::Fill),
    ];

    let heading = column![
        text("DOORBELL")
            .size(access.px(type_scale::FOOTNOTE))
            .font(theme::FONT_BOLD)
            .color(theme::SYSTEM_GREEN),
        // A long name wraps onto a second line rather than being cut: it is the one thing
        // on this screen that has to be read.
        text(&alert.camera_name)
            .size(access.px(type_scale::LARGE_TITLE + 6.0))
            .font(theme::FONT_BOLD)
            .color(theme::TEXT_PRIMARY),
        text(format!("Rang at {}", alert.triggered_at))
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
    let dismiss = wide("Dismiss", None, CapsuleLook::Primary(theme::SYSTEM_WHITE))
        .view(Some(Message::DismissDoorbell), access);
    let hold = wide(
        if timer_held {
            "Resume Countdown"
        } else {
            "Keep Open"
        },
        Some(IconKind::Pin),
        CapsuleLook::Quiet,
    )
    .view(Some(Message::ToggleHoldDoorbell), access);
    // Once the chime is muted it stays muted for this ring; the button says so and rests.
    let mute = if alert.chime_muted {
        wide(
            "Chime Muted",
            Some(IconKind::SpeakerMute),
            CapsuleLook::Quiet,
        )
        .view(None, access)
    } else {
        wide(
            "Mute Chime",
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
    fn the_card_rises_and_grows_into_place() {
        let (offset, scale) = entrance(0.0);
        assert_eq!(offset, Vector::new(0.0, ENTRANCE_RISE));
        assert_eq!(scale, ENTRANCE_SCALE);

        let (offset, scale) = entrance(0.5);
        assert!(offset.y > 0.0 && offset.y < ENTRANCE_RISE);
        assert!(scale > ENTRANCE_SCALE && scale < 1.0);

        // At rest, and for anything out of range, the card is exactly in place.
        for progress in [1.0, 1.7, f32::NAN, f32::INFINITY] {
            assert_eq!(entrance(progress), (Vector::ZERO, 1.0), "{progress}");
        }
        assert_eq!(entrance(-3.0), entrance(0.0));
    }

    #[test]
    fn the_card_fits_both_screens() {
        let card_height = picture_height(PICTURE_WIDTH) + 2.0 * CARD_PADDING;
        assert!(CARD_WIDTH <= 1920.0 - 2.0 * 80.0);
        assert!(card_height <= 1080.0 - 2.0 * 80.0, "{card_height}");
    }
}
