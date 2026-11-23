//! The camera sheet: every camera as a tile, or one camera shown large and live.

use std::collections::HashMap;

use homeview_core::accounts::{AccountStore, IntegrationApp};
use homeview_core::models::{CameraFeedInfo, FeedState, HomeStateSnapshot};
use homeview_core::setup::LinkStatus;
use iced::widget::{column, container, image, row, scrollable, stack, text, Column, Space};
use iced::{
    Alignment, Background, Border, Color, ContentFit, Element, Length, Padding, Radians, Theme,
};

use crate::app::Message;
use crate::theme::{self, radius, space, type_scale, UiAccessSettings};
use crate::views::sonos_modal::{
    motion_phase, sheet_header, single_line, status_sheet, waiting, Capsule, CapsuleLook,
    SHEET_PADDING,
};
use crate::views::{empty_state, modal_sheet_frame};
use crate::widgets::icon::{icon, icon_badge, IconKind};
use crate::widgets::now_playing::tappable;
use crate::widgets::spinner::spinner;

const SHEET_WIDTH: f32 = 1440.0;
const CONTENT_WIDTH: f32 = SHEET_WIDTH - 2.0 * SHEET_PADDING;
const TILE_GAP: f32 = 20.0;
/// A single camera gets one tile, narrower than the sheet so it does not tower over it.
const SINGLE_TILE_WIDTH: f32 = 960.0;
/// Tallest the grid of tiles gets before it scrolls; keeps the sheet inside a 1080-pixel screen.
const MAX_GRID_HEIGHT: f32 = 800.0;
/// The dark mat between a picture and the rounded edge of its frame. Pictures have square
/// corners, and this keeps them inside the frame's round ones.
const PICTURE_MAT: f32 = 6.0;
/// Battery level at or below which the percentage is shown in red.
const LOW_BATTERY_PERCENT: u8 = 15;

/// What the camera sheet has to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SheetState<'a> {
    /// No cameras, and the Eufy helper has not been connected.
    NotSetUp,
    /// The helper is set up and has not answered yet.
    Connecting,
    /// The helper is set up but cannot be reached, and no cameras are known.
    Offline(&'a str),
    /// The helper answers and reports no cameras.
    NoCameras,
    Overview,
    /// The camera at this position in the list is shown large.
    Watching(usize),
}

/// Decides what the sheet shows. `watched` is the id of the camera chosen in the overview; a
/// missing link status means "not set up".
fn sheet_state<'a>(
    cameras: &[CameraFeedInfo],
    watched: Option<&str>,
    eufy_connected: bool,
    eufy_link: Option<&'a LinkStatus>,
) -> SheetState<'a> {
    if cameras.is_empty() {
        return match eufy_link {
            _ if !eufy_connected => SheetState::NotSetUp,
            Some(LinkStatus::Offline(reason)) => SheetState::Offline(reason),
            Some(LinkStatus::Online) => SheetState::NoCameras,
            Some(LinkStatus::Connecting | LinkStatus::NotSetUp) | None => SheetState::Connecting,
        };
    }
    watched
        .and_then(|id| cameras.iter().position(|camera| camera.id == id))
        .map_or(SheetState::Overview, SheetState::Watching)
}

/// How many tiles go side by side for `count` cameras: two or three, or one for a lone camera.
fn grid_columns(count: usize) -> usize {
    match count {
        0 | 1 => 1,
        2 | 4 => 2,
        _ => 3,
    }
}

/// Width and height of a 16:9 tile when `columns` of them share the sheet.
fn tile_size(columns: usize) -> (f32, f32) {
    let width = if columns <= 1 {
        SINGLE_TILE_WIDTH
    } else {
        (CONTENT_WIDTH - TILE_GAP * (columns as f32 - 1.0)) / columns as f32
    };
    (width, picture_height(width))
}

/// Height of a 16:9 picture `width` wide.
pub(super) fn picture_height(width: f32) -> f32 {
    (width * 9.0 / 16.0).round()
}

/// "1 camera", "3 cameras".
fn camera_count_label(count: usize) -> String {
    if count == 1 {
        "1 camera".to_string()
    } else {
        format!("{count} cameras")
    }
}

/// The line under a watched camera's name: what kind it is, its battery, and its model.
fn camera_details(camera: &CameraFeedInfo) -> String {
    let mut details: Vec<String> = Vec::new();
    if camera.is_doorbell {
        details.push("Doorbell".to_string());
    }
    if !camera.online {
        details.push("Offline".to_string());
    }
    if let Some(percent) = camera.battery_percent {
        details.push(format!("Battery {percent}%"));
    }
    if !camera.resolution_label.trim().is_empty() {
        details.push(camera.resolution_label.trim().to_string());
    }
    details.join(" · ")
}

/// What the picture area shows for a camera that should be streaming.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FeedStage<'a> {
    /// The stream has been asked for and no picture has arrived yet.
    Waking,
    Live,
    /// The stream could not be shown; the text says why.
    Unavailable(&'a str),
}

/// Decides what the picture area shows from the camera's feed and whether a picture of it
/// has arrived.
pub(super) fn feed_stage(feed: &FeedState, has_picture: bool) -> FeedStage<'_> {
    match feed {
        FeedState::Unavailable(reason) => FeedStage::Unavailable(reason),
        FeedState::Live if has_picture => FeedStage::Live,
        // Live without a picture is the moment before the first one is decoded.
        FeedState::Live | FeedState::Idle | FeedState::Connecting => FeedStage::Waking,
    }
}

/// The camera sheet in whichever state the cameras and the Eufy helper are in.
pub fn view<'a>(
    snapshot: &'a HomeStateSnapshot,
    accounts: &'a AccountStore,
    watched: Option<&'a str>,
    frames: &'a HashMap<String, image::Handle>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let cameras = &snapshot.cameras[..];
    let eufy_link = snapshot.links.get(&IntegrationApp::Eufy);
    let state = sheet_state(
        cameras,
        watched,
        accounts.is_connected(IntegrationApp::Eufy),
        eufy_link,
    );
    let open_settings = || {
        Some((
            "Open Eufy Settings",
            Message::OpenAppSettings(IntegrationApp::Eufy),
        ))
    };
    match state {
        SheetState::NotSetUp => status_sheet(
            "Cameras",
            empty_state(
                IconKind::Video,
                theme::SYSTEM_BLUE,
                "No Cameras Yet",
                "Eufy cameras and doorbells connect through the eufy-security-ws helper. \
                 Point Homeview at it in Settings and they appear here.",
                open_settings(),
                access,
            ),
            access,
        ),
        SheetState::Offline(reason) => status_sheet(
            "Cameras",
            empty_state(
                IconKind::Alert,
                theme::SYSTEM_ORANGE,
                "Cameras Not Reachable",
                reason,
                open_settings(),
                access,
            ),
            access,
        ),
        SheetState::NoCameras => status_sheet(
            "Cameras",
            empty_state(
                IconKind::Video,
                theme::TEXT_SECONDARY,
                "No Cameras Found",
                "The Eufy helper is connected and has not reported any cameras.",
                open_settings(),
                access,
            ),
            access,
        ),
        SheetState::Connecting => status_sheet(
            "Cameras",
            container(waiting(
                "Connecting to the Eufy helper…".to_string(),
                None,
                access,
            ))
            .width(Length::Fill)
            .height(Length::Fixed(280.0))
            .into(),
            access,
        ),
        SheetState::Overview => {
            // Cameras that are still listed while the helper is away come with the reason.
            let trouble = match eufy_link {
                Some(LinkStatus::Offline(reason)) => Some(reason.as_str()),
                _ => None,
            };
            modal_sheet_frame(
                overview(cameras, frames, trouble, access),
                SHEET_WIDTH,
                access,
                Message::CloseModal,
            )
        }
        SheetState::Watching(index) => modal_sheet_frame(
            watching(&cameras[index], frames, access),
            SHEET_WIDTH,
            access,
            Message::CloseModal,
        ),
    }
}

/// Every camera as a tile in a grid. The tiles are not live: only one camera streams at a
/// time, and tapping a tile chooses it.
fn overview<'a>(
    cameras: &'a [CameraFeedInfo],
    frames: &'a HashMap<String, image::Handle>,
    trouble: Option<&'a str>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let header = sheet_header(
        Some(icon_badge(
            IconKind::Video,
            48.0,
            24.0,
            Color::WHITE,
            theme::SYSTEM_BLUE,
        )),
        "Cameras",
        Some(&format!(
            "{} · Tap one to watch it live",
            camera_count_label(cameras.len())
        )),
        CONTENT_WIDTH - 260.0,
        Vec::new(),
        access,
    );

    let columns = grid_columns(cameras.len());
    let (tile_width, tile_height) = tile_size(columns);
    let mut grid = Column::new().spacing(TILE_GAP);
    for shelf in cameras.chunks(columns) {
        let mut tiles = row![].spacing(TILE_GAP);
        for camera in shelf {
            tiles = tiles.push(camera_tile(
                camera,
                frames.get(&camera.id),
                tile_width,
                tile_height,
                access,
            ));
        }
        grid = grid.push(tiles);
    }
    let rows = cameras.len().div_ceil(columns) as f32;
    let grid_height = rows * tile_height + (rows - 1.0) * TILE_GAP;
    let grid: Element<'a, Message> = if grid_height > MAX_GRID_HEIGHT {
        scrollable(grid)
            .height(Length::Fixed(MAX_GRID_HEIGHT))
            .into()
    } else {
        grid.into()
    };

    let mut body = column![header, container(grid).center_x(Length::Fill)]
        .spacing(space::XL)
        .width(Length::Fill);
    if let Some(reason) = trouble {
        body = body.push(
            row![
                icon(IconKind::Alert, 20.0, theme::SYSTEM_ORANGE),
                text(reason)
                    .size(access.px(type_scale::FOOTNOTE))
                    .color(theme::TEXT_SECONDARY)
                    .width(Length::Fill),
            ]
            .spacing(space::S)
            .align_y(Alignment::Center),
        );
    }
    body.into()
}

/// One camera in the overview: its latest picture if there is one, otherwise a calm dark
/// tile, with the name, badges and battery drawn over it. Tapping it shows the camera live.
fn camera_tile<'a>(
    camera: &'a CameraFeedInfo,
    frame: Option<&'a image::Handle>,
    width: f32,
    height: f32,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let picture: Element<'a, Message> = match frame {
        Some(handle) => image(handle.clone())
            .width(Length::Fill)
            .height(Length::Fill)
            .content_fit(ContentFit::Cover)
            .opacity(if camera.online { 1.0_f32 } else { 0.35_f32 })
            .into(),
        None => container(
            column![
                icon(
                    IconKind::Video,
                    40.0,
                    if camera.online {
                        theme::TEXT_TERTIARY
                    } else {
                        Color {
                            a: 0.45,
                            ..theme::TEXT_TERTIARY
                        }
                    },
                ),
                text(if camera.online {
                    "Tap to view live"
                } else {
                    "Offline"
                })
                .size(access.px(type_scale::BODY - 1.0))
                .color(theme::TEXT_TERTIARY),
            ]
            .spacing(space::S)
            .align_x(Alignment::Center),
        )
        .center(Length::Fill)
        .into(),
    };

    let mut badges = row![].spacing(space::S).align_y(Alignment::Center);
    if camera.is_doorbell {
        badges = badges.push(badge(
            "Doorbell",
            Some(IconKind::Bell),
            BadgeTone::Neutral,
            access,
        ));
    }
    badges = badges.push(Space::with_width(Length::Fill));
    if !camera.online && frame.is_some() {
        badges = badges.push(badge("Offline", None, BadgeTone::Neutral, access));
    } else if camera.online && camera.motion_detected {
        badges = badges.push(badge("Motion", None, BadgeTone::Motion, access));
    }

    let mut caption = row![single_line(
        &camera.name,
        width - 150.0,
        access.px(type_scale::BODY + 2.0),
        theme::FONT_SEMIBOLD,
        if camera.online {
            theme::TEXT_PRIMARY
        } else {
            theme::TEXT_SECONDARY
        },
    )]
    .spacing(space::S)
    .align_y(Alignment::Center);
    caption = caption.push(Space::with_width(Length::Fill));
    if let Some(percent) = camera.battery_percent {
        caption = caption.push(battery(percent, access));
    }

    let labels = column![
        container(badges).padding(space::L),
        Space::with_height(Length::Fill),
        container(caption)
            .width(Length::Fill)
            .padding(Padding {
                top: space::XL,
                right: space::L,
                bottom: space::M,
                left: space::L,
            })
            .style(caption_shade),
    ];

    let tile = container(stack![picture, labels])
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .padding(PICTURE_MAT)
        .style(picture_surface(access.high_contrast));

    tappable(
        tile,
        Message::WatchCamera(Some(camera.id.clone())),
        radius::CARD,
        !access.reduce_motion,
    )
}

/// The dark, rounded surface a camera picture sits on.
fn picture_surface(high_contrast: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme: &Theme| container::Style {
        text_color: Some(theme::TEXT_PRIMARY),
        background: Some(Background::Color(Color::from_rgb(0.043, 0.043, 0.051))),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, if high_contrast { 0.36 } else { 0.10 }),
            width: 1.0,
            radius: radius::CARD.into(),
        },
        ..container::Style::default()
    }
}

/// Darkens the bottom of a tile so the name stays readable over any picture.
fn caption_shade(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Gradient(
            iced::gradient::Linear::new(Radians(std::f32::consts::PI))
                .add_stop(0.0, Color::from_rgba(0.0, 0.0, 0.0, 0.0))
                .add_stop(1.0, Color::from_rgba(0.0, 0.0, 0.0, 0.72))
                .into(),
        )),
        ..container::Style::default()
    }
}

/// What a badge on a picture is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BadgeTone {
    /// A fact about the camera.
    Neutral,
    /// Something is moving in front of it.
    Motion,
    /// The picture is live.
    Live,
}

/// A small capsule label drawn over a picture, with a glyph or a coloured dot before the text.
fn badge<'a>(
    label: &'a str,
    glyph: Option<IconKind>,
    tone: BadgeTone,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let (fill, dot) = match tone {
        BadgeTone::Neutral => (Color::from_rgba(0.0, 0.0, 0.0, 0.62), None),
        BadgeTone::Motion => (
            Color::from_rgba(0.0, 0.0, 0.0, 0.62),
            Some(theme::SYSTEM_ORANGE),
        ),
        BadgeTone::Live => (theme::SYSTEM_RED, Some(Color::WHITE)),
    };
    let mut content = row![].spacing(6).align_y(Alignment::Center);
    if let Some(glyph) = glyph {
        content = content.push(icon(glyph, 15.0, Color::WHITE));
    }
    if let Some(color) = dot {
        content = content.push(
            container(Space::new(Length::Fixed(8.0), Length::Fixed(8.0))).style(
                move |_theme: &Theme| container::Style {
                    background: Some(Background::Color(color)),
                    border: Border {
                        radius: 4.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                },
            ),
        );
    }
    content = content.push(
        text(label)
            .size(access.px(type_scale::CAPTION))
            .font(theme::FONT_SEMIBOLD)
            .color(Color::WHITE),
    );
    container(content)
        .padding([5.0, 11.0])
        .style(move |_theme: &Theme| container::Style {
            background: Some(Background::Color(fill)),
            border: Border {
                radius: 999.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// A battery glyph and percentage, red when the battery is nearly empty.
fn battery<'a>(percent: u8, access: UiAccessSettings) -> Element<'a, Message> {
    let color = if percent <= LOW_BATTERY_PERCENT {
        theme::SYSTEM_RED
    } else {
        theme::TEXT_SECONDARY
    };
    row![
        icon(IconKind::Battery, 20.0, color),
        text(format!("{percent}%"))
            .size(access.px(type_scale::FOOTNOTE))
            .font(theme::FONT_SEMIBOLD)
            .color(color),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .into()
}

/// One camera shown large: a way back to the overview, its name and details, and its picture
/// or what is keeping the picture from showing.
fn watching<'a>(
    camera: &'a CameraFeedInfo,
    frames: &'a HashMap<String, image::Handle>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let back = Capsule {
        glyph: Some(IconKind::ChevronLeft),
        ..Capsule::new("Cameras")
    }
    .view(Some(Message::WatchCamera(None)), access);
    let details = camera_details(camera);
    let header = sheet_header(
        Some(back),
        &camera.name,
        (!details.is_empty()).then_some(details.as_str()),
        CONTENT_WIDTH - 420.0,
        Vec::new(),
        access,
    );
    column![
        header,
        feed_picture(
            &camera.feed,
            frames.get(&camera.id),
            CONTENT_WIDTH,
            Some(Message::WatchCamera(Some(camera.id.clone()))),
            access,
        ),
    ]
    .spacing(space::XL)
    .width(Length::Fill)
    .into()
}

/// The 16:9 picture area for a camera that should be streaming, `width` wide: the live
/// picture, a spinner while the camera wakes, or the reason there is no picture, with a
/// Try Again button when `retry` is given.
pub(super) fn feed_picture<'a>(
    feed: &'a FeedState,
    frame: Option<&'a image::Handle>,
    width: f32,
    retry: Option<Message>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let content: Element<'a, Message> = match (feed_stage(feed, frame.is_some()), frame) {
        (FeedStage::Live, Some(handle)) => stack![
            image(handle.clone())
                .width(Length::Fill)
                .height(Length::Fill)
                .content_fit(ContentFit::Contain),
            container(badge("LIVE", None, BadgeTone::Live, access)).padding(space::L),
        ]
        .into(),
        (FeedStage::Unavailable(reason), _) => {
            let mut message = column![
                icon(IconKind::Alert, 44.0, theme::SYSTEM_ORANGE),
                text("Live View Unavailable")
                    .size(access.px(type_scale::HEADLINE + 2.0))
                    .font(theme::FONT_BOLD)
                    .color(theme::TEXT_PRIMARY),
                container(
                    text(reason)
                        .size(access.px(type_scale::BODY))
                        .color(theme::TEXT_SECONDARY)
                        .align_x(Alignment::Center),
                )
                .max_width(560),
            ]
            .spacing(space::M)
            .align_x(Alignment::Center);
            if let Some(retry) = retry {
                message = message
                    .push(Space::with_height(Length::Fixed(space::S)))
                    .push(
                        Capsule {
                            look: CapsuleLook::Primary(theme::SYSTEM_WHITE),
                            ..Capsule::new("Try Again")
                        }
                        .view(Some(retry), access),
                    );
            }
            container(message).center(Length::Fill).into()
        }
        _ => container(
            column![
                spinner(
                    44.0,
                    theme::TEXT_SECONDARY,
                    motion_phase(access).unwrap_or(0.0)
                ),
                text("Waking the camera…")
                    .size(access.px(type_scale::HEADLINE + 2.0))
                    .font(theme::FONT_BOLD)
                    .color(theme::TEXT_PRIMARY),
                text("Battery cameras take a few seconds.")
                    .size(access.px(type_scale::BODY))
                    .color(theme::TEXT_SECONDARY),
            ]
            .spacing(space::M)
            .align_x(Alignment::Center),
        )
        .center(Length::Fill)
        .into(),
    };
    picture_frame(content, width, access)
}

/// The dark 16:9 frame, `width` wide, that a camera picture or a message about it sits in.
pub(super) fn picture_frame<'a>(
    content: Element<'a, Message>,
    width: f32,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    container(content)
        .width(Length::Fixed(width))
        .height(Length::Fixed(picture_height(width)))
        .padding(PICTURE_MAT)
        .style(picture_surface(access.high_contrast))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera(id: &str) -> CameraFeedInfo {
        CameraFeedInfo {
            id: id.into(),
            name: id.to_uppercase(),
            is_doorbell: false,
            online: true,
            battery_percent: None,
            motion_detected: false,
            resolution_label: String::new(),
            feed: FeedState::Idle,
        }
    }

    #[test]
    fn without_cameras_the_sheet_says_why() {
        let offline = LinkStatus::Offline("The Eufy helper is not reachable.".into());
        assert_eq!(sheet_state(&[], None, false, None), SheetState::NotSetUp);
        // Not connected wins over whatever the link last said.
        assert_eq!(
            sheet_state(&[], None, false, Some(&offline)),
            SheetState::NotSetUp
        );
        assert_eq!(
            sheet_state(&[], None, true, Some(&offline)),
            SheetState::Offline("The Eufy helper is not reachable.")
        );
        assert_eq!(
            sheet_state(&[], None, true, Some(&LinkStatus::Connecting)),
            SheetState::Connecting
        );
        assert_eq!(sheet_state(&[], None, true, None), SheetState::Connecting);
        assert_eq!(
            sheet_state(&[], Some("front"), true, Some(&LinkStatus::Online)),
            SheetState::NoCameras
        );
    }

    #[test]
    fn with_cameras_the_sheet_shows_them_even_when_eufy_is_away() {
        let cameras = [camera("front"), camera("garden")];
        let offline = LinkStatus::Offline("Gone.".into());
        assert_eq!(
            sheet_state(&cameras, None, false, None),
            SheetState::Overview
        );
        assert_eq!(
            sheet_state(&cameras, None, true, Some(&offline)),
            SheetState::Overview
        );
        assert_eq!(
            sheet_state(&cameras, Some("garden"), true, Some(&LinkStatus::Online)),
            SheetState::Watching(1)
        );
        // A camera that has since disappeared falls back to the overview.
        assert_eq!(
            sheet_state(&cameras, Some("shed"), true, Some(&LinkStatus::Online)),
            SheetState::Overview
        );
    }

    #[test]
    fn the_grid_has_two_or_three_columns() {
        assert_eq!(grid_columns(1), 1);
        assert_eq!(grid_columns(2), 2);
        assert_eq!(grid_columns(3), 3);
        assert_eq!(grid_columns(4), 2);
        assert_eq!(grid_columns(5), 3);
        assert_eq!(grid_columns(6), 3);
        assert_eq!(grid_columns(9), 3);
    }

    #[test]
    fn tiles_are_sixteen_by_nine_and_fill_the_sheet() {
        for columns in 1..=3 {
            let (width, height) = tile_size(columns);
            assert!(
                (width / height - 16.0 / 9.0).abs() < 0.01,
                "{width}x{height}"
            );
            let used = width * columns as f32 + TILE_GAP * (columns as f32 - 1.0);
            assert!(used <= CONTENT_WIDTH + 0.01, "{used}");
        }
        assert_eq!(tile_size(2).0 * 2.0 + TILE_GAP, CONTENT_WIDTH);
        // Up to six cameras fit without scrolling.
        let two_rows_of_two = tile_size(2).1 * 2.0 + TILE_GAP;
        let two_rows_of_three = tile_size(3).1 * 2.0 + TILE_GAP;
        assert!(two_rows_of_two <= MAX_GRID_HEIGHT, "{two_rows_of_two}");
        assert!(two_rows_of_three <= MAX_GRID_HEIGHT, "{two_rows_of_three}");
    }

    #[test]
    fn the_picture_area_follows_the_feed() {
        let ended = FeedState::Unavailable("The camera ended the live view.".into());
        assert_eq!(feed_stage(&FeedState::Idle, false), FeedStage::Waking);
        assert_eq!(feed_stage(&FeedState::Connecting, false), FeedStage::Waking);
        // A picture left over from last time is not shown as live.
        assert_eq!(feed_stage(&FeedState::Connecting, true), FeedStage::Waking);
        assert_eq!(feed_stage(&FeedState::Live, false), FeedStage::Waking);
        assert_eq!(feed_stage(&FeedState::Live, true), FeedStage::Live);
        assert_eq!(
            feed_stage(&ended, true),
            FeedStage::Unavailable("The camera ended the live view.")
        );
    }

    #[test]
    fn labels() {
        assert_eq!(camera_count_label(1), "1 camera");
        assert_eq!(camera_count_label(3), "3 cameras");

        assert_eq!(camera_details(&camera("front")), "");
        let doorbell = CameraFeedInfo {
            is_doorbell: true,
            battery_percent: Some(92),
            resolution_label: "T8210".into(),
            ..camera("front")
        };
        assert_eq!(camera_details(&doorbell), "Doorbell · Battery 92% · T8210");
        let away = CameraFeedInfo {
            online: false,
            ..camera("garden")
        };
        assert_eq!(camera_details(&away), "Offline");
    }
}
