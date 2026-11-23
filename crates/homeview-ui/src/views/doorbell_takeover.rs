use std::collections::HashMap;

use homeview_core::models::DoorbellAlert;
use iced::widget::{button, column, container, image, row, text, Space};
use iced::{Alignment, Color, ContentFit, Element, Length};

use crate::app::Message;
use crate::theme::{self, UiAccessSettings};
use crate::views::modal_sheet_frame;
use crate::widgets::icon::{icon, icon_badge, IconKind};

pub fn view<'a>(
    alert: &'a DoorbellAlert,
    _camera: Option<&'a homeview_core::models::CameraFeedInfo>,
    timer_held: bool,
    frames: &'a HashMap<String, image::Handle>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let subtitle = if timer_held {
        format!("Rang at {} · Pinned onscreen", alert.triggered_at)
    } else {
        format!(
            "Rang at {} · Closes in {}s",
            alert.triggered_at, alert.remaining_secs
        )
    };

    let pin_fg = if timer_held {
        Color::from_rgb(0.06, 0.07, 0.10)
    } else {
        theme::TEXT_PRIMARY
    };

    let header = row![
        row![
            icon_badge(
                IconKind::Bell,
                50.0,
                23.0,
                Color::from_rgb(0.03, 0.12, 0.05),
                theme::SYSTEM_GREEN,
            ),
            column![
                text(format!("Someone's at the {}", alert.camera_name))
                    .size(access.px(27.0))
                    .font(theme::FONT_BOLD)
                    .color(theme::TEXT_PRIMARY),
                text(subtitle)
                    .size(access.px(15.0))
                    .color(theme::TEXT_SECONDARY),
            ]
            .spacing(3),
        ]
        .spacing(16)
        .align_y(Alignment::Center),
        Space::with_width(Length::Fill),
        button(
            row![
                icon(IconKind::Pin, 16.0, pin_fg),
                text(if timer_held { "Pinned" } else { "Keep Open" })
                    .size(access.px(15.0))
                    .font(theme::FONT_SEMIBOLD),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
        )
        .padding([12, 22])
        .style(theme::action_button(timer_held, theme::SYSTEM_WHITE))
        .on_press(Message::ToggleHoldDoorbell),
        button(
            row![
                icon(
                    if alert.chime_muted {
                        IconKind::SpeakerMute
                    } else {
                        IconKind::SpeakerWave
                    },
                    17.0,
                    if alert.chime_muted {
                        Color::WHITE
                    } else {
                        theme::TEXT_PRIMARY
                    },
                ),
                text(if alert.chime_muted {
                    "Chime Muted"
                } else {
                    "Mute Chime"
                })
                .size(access.px(15.0))
                .font(theme::FONT_SEMIBOLD),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
        )
        .padding([12, 22])
        .style(theme::action_button(alert.chime_muted, theme::SYSTEM_RED))
        .on_press(Message::MuteDoorbellChime),
        button(
            text("Dismiss")
                .size(access.px(16.0))
                .font(theme::FONT_SEMIBOLD)
        )
        .padding([12, 28])
        .style(theme::action_button(true, theme::SYSTEM_GREEN))
        .on_press(Message::DismissDoorbell),
    ]
    .spacing(14)
    .align_y(Alignment::Center);

    let stream_view: Element<'a, Message> = if let Some(handle) = frames.get(&alert.camera_id) {
        image(handle.clone())
            .width(Length::Fill)
            .height(Length::Fill)
            .content_fit(ContentFit::Cover)
            .into()
    } else {
        container(
            text("Opening camera…")
                .size(access.px(20.0))
                .color(theme::TEXT_SECONDARY),
        )
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into()
    };

    let body = column![
        header,
        // 16:9 at this sheet width, so the feed fills its frame on both 1200p and 1080p.
        container(stream_view)
            .width(Length::Fill)
            .height(Length::Fixed(700.0))
            .padding(10)
            .style(theme::elevated_subcard(access.high_contrast)),
        text("Preview feed")
            .size(access.px(13.0))
            .color(theme::TEXT_SECONDARY),
    ]
    .spacing(16)
    .width(Length::Fill);

    modal_sheet_frame(body.into(), 1328.0, access, Message::DismissDoorbell)
}
