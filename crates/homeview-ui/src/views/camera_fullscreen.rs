use std::collections::HashMap;

use homeview_core::models::CameraFeedInfo;
use iced::widget::{button, column, container, image, mouse_area, row, text, Space};
use iced::{Alignment, ContentFit, Element, Length};

use crate::app::Message;
use crate::theme::{self, UiAccessSettings};
use crate::views::modal_sheet_frame;
use crate::widgets::icon::{icon, IconKind};

pub fn view<'a>(
    snapshot: &'a homeview_core::models::HomeStateSnapshot,
    _accounts: &'a homeview_core::accounts::AccountStore,
    watched: Option<&'a str>,
    frames: &'a HashMap<String, image::Handle>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let cameras = &snapshot.cameras[..];
    let selected_id = watched.unwrap_or("all");
    let is_all = selected_id == "all";

    let mut seg_row = row![].spacing(4);
    seg_row = seg_row.push(
        button(text("All Cameras").size(access.px(15.0)).font(if is_all {
            theme::FONT_SEMIBOLD
        } else {
            theme::FONT_REGULAR
        }))
        .padding([10, 20])
        .style(theme::segment_button(is_all))
        .on_press(Message::OpenCameraFullscreen("all".to_string())),
    );

    for cam in cameras {
        let is_active = cam.id == selected_id;
        seg_row = seg_row.push(
            button(
                row![
                    icon(
                        if cam.is_doorbell {
                            IconKind::Bell
                        } else {
                            IconKind::Video
                        },
                        16.0,
                        if is_active {
                            theme::TEXT_PRIMARY
                        } else {
                            theme::TEXT_SECONDARY
                        },
                    ),
                    text(&cam.name).size(access.px(15.0)).font(if is_active {
                        theme::FONT_SEMIBOLD
                    } else {
                        theme::FONT_REGULAR
                    }),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([10, 20])
            .style(theme::segment_button(is_active))
            .on_press(Message::OpenCameraFullscreen(cam.id.clone())),
        );
    }
    let camera_switcher = container(seg_row)
        .padding(4)
        .style(theme::segmented_track(access.high_contrast));

    let top_bar = row![
        camera_switcher,
        Space::with_width(Length::Fill),
        button(
            row![
                icon(IconKind::Bell, 16.0, theme::TEXT_PRIMARY),
                text("Test Doorbell Ring")
                    .size(access.px(14.0))
                    .font(theme::FONT_SEMIBOLD),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
        )
        .padding([12, 20])
        .style(theme::action_button(false, theme::SYSTEM_WHITE))
        .on_press(Message::TestDoorbell),
        button(
            text("Done")
                .size(access.px(15.0))
                .font(theme::FONT_SEMIBOLD)
        )
        .padding([12, 26])
        .style(theme::action_button(true, theme::SYSTEM_WHITE))
        .on_press(Message::CloseModal),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let feed_view: Element<'a, Message> = if is_all {
        // Sized so each feed is shown at its native 16:9 without cropping.
        let mut grid = row![].spacing(18).height(Length::Fixed(440.0));
        for cam in cameras {
            let v_body: Element<'a, Message> = if let Some(handle) = frames.get(&cam.id) {
                mouse_area(
                    image(handle.clone())
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .content_fit(ContentFit::Cover),
                )
                .on_press(Message::OpenCameraFullscreen(cam.id.clone()))
                .into()
            } else {
                container(text("Connecting…").size(access.px(16.0)))
                    .center_x(Length::Fill)
                    .center_y(Length::Fill)
                    .into()
            };

            let card = container(
                column![
                    container(v_body).width(Length::Fill).height(Length::Fill),
                    row![
                        text(&cam.name)
                            .size(access.px(17.0))
                            .font(theme::FONT_SEMIBOLD)
                            .color(theme::TEXT_PRIMARY),
                        text("Preview feed")
                            .size(access.px(13.0))
                            .color(theme::TEXT_SECONDARY),
                        Space::with_width(Length::Fill),
                        icon(IconKind::Battery, 17.0, theme::SYSTEM_GREEN),
                        text(
                            cam.battery_percent
                                .map(|b| format!("{b}%"))
                                .unwrap_or_else(|| "Wired".into())
                        )
                        .size(access.px(14.0))
                        .color(theme::TEXT_SECONDARY),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                ]
                .spacing(12),
            )
            .padding(16)
            .width(Length::FillPortion(1))
            .height(Length::Fill)
            .style(theme::elevated_subcard(access.high_contrast));

            grid = grid.push(card);
        }
        grid.into()
    } else if let Some(cam) = cameras
        .iter()
        .find(|c| c.id == selected_id)
        .or_else(|| cameras.first())
    {
        let video_body: Element<'a, Message> = if let Some(handle) = frames.get(&cam.id) {
            image(handle.clone())
                .width(Length::Fill)
                .height(Length::Fill)
                .content_fit(ContentFit::Contain)
                .into()
        } else {
            container(
                text("Connecting to camera…")
                    .size(access.px(18.0))
                    .color(theme::TEXT_SECONDARY),
            )
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
        };

        let meta_footer = row![
            row![
                text(&cam.name)
                    .size(access.px(17.0))
                    .font(theme::FONT_SEMIBOLD)
                    .color(theme::TEXT_PRIMARY),
                text("Preview feed")
                    .size(access.px(13.0))
                    .color(theme::TEXT_SECONDARY),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            Space::with_width(Length::Fill),
            row![
                icon(IconKind::Battery, 18.0, theme::SYSTEM_GREEN),
                text(
                    cam.battery_percent
                        .map(|b| format!("{b}%"))
                        .unwrap_or_else(|| "Wired".into()),
                )
                .size(access.px(15.0))
                .font(theme::FONT_SEMIBOLD)
                .color(theme::TEXT_SECONDARY),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        ]
        .spacing(16)
        .align_y(Alignment::Center);

        column![
            container(video_body)
                .width(Length::Fill)
                .height(Length::Fixed(764.0))
                .padding(8)
                .style(theme::elevated_subcard(access.high_contrast)),
            meta_footer,
        ]
        .spacing(14)
        .into()
    } else {
        container(text("No cameras configured").size(access.px(18.0)))
            .height(Length::Fixed(400.0))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    };

    let body = column![top_bar, feed_view].spacing(18).width(Length::Fill);
    modal_sheet_frame(body.into(), 1440.0, access, Message::CloseModal)
}
