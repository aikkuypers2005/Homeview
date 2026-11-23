use homeview_core::models::{TransportAction, TransportState};
use iced::widget::{button, canvas, column, container, image, row, text, Space};
use iced::{Alignment, Color, ContentFit, Element, Length};

use crate::app::Message;
use crate::theme::{self, UiAccessSettings};
use crate::views::modal_sheet_frame;
use crate::widgets::icon::{icon, icon_badge, IconKind};
use crate::widgets::pill_slider::PillSlider;

pub fn view<'a>(
    snapshot: &'a homeview_core::models::HomeStateSnapshot,
    _accounts: &'a homeview_core::accounts::AccountStore,
    album_art: Option<&'a image::Handle>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let sonos = &snapshot.sonos;
    let header = row![
        icon_badge(
            IconKind::HomePod,
            48.0,
            24.0,
            Color::WHITE,
            Color::from_rgb8(36, 36, 42),
        ),
        column![
            text(&sonos.speaker_name)
                .size(access.px(24.0))
                .font(theme::FONT_BOLD)
                .color(theme::TEXT_PRIMARY),
            text(format!("Sonos Soundbar · {}", sonos.source.label()))
                .size(access.px(14.0))
                .color(theme::TEXT_SECONDARY),
        ]
        .spacing(2),
        Space::with_width(Length::Fill),
        button(
            row![
                icon(IconKind::SpotifyWaves, 17.0, Color::from_rgb8(30, 215, 96)),
                text("Spotify…")
                    .size(access.px(14.0))
                    .font(theme::FONT_SEMIBOLD),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
        )
        .padding([12, 20])
        .style(theme::action_button(false, theme::SYSTEM_WHITE))
        .on_press(Message::OpenSpotifyDrawer),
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

    let art_view: Element<'a, Message> = if let Some(h) = album_art {
        image(h.clone())
            .width(Length::Fixed(132.0))
            .height(Length::Fixed(132.0))
            .content_fit(ContentFit::Cover)
            .into()
    } else {
        Space::new(Length::Fixed(132.0), Length::Fixed(132.0)).into()
    };

    let pos_m = sonos.position_secs / 60;
    let pos_s = sonos.position_secs % 60;
    let rem = sonos.duration_secs.saturating_sub(sonos.position_secs);
    let rem_m = rem / 60;
    let rem_s = rem % 60;

    let scrubber = canvas(PillSlider::scrubber(
        sonos.position_secs as f32,
        0.0,
        sonos.duration_secs.max(1) as f32,
        theme::SYSTEM_WHITE,
        |sec| Message::SeekSonos(sec.round() as u32),
    ))
    .width(Length::Fill)
    .height(Length::Fixed(24.0));

    let is_playing = sonos.transport == TransportState::Playing;
    let transport_row = row![
        button(icon(IconKind::SkipBack, 20.0, theme::TEXT_PRIMARY))
            .padding(12)
            .style(theme::circular_ghost_button)
            .on_press(Message::SonosTransport(TransportAction::Previous)),
        button(icon(
            if is_playing {
                IconKind::Pause
            } else {
                IconKind::Play
            },
            22.0,
            Color::from_rgb(0.05, 0.06, 0.09),
        ))
        .padding(15)
        .style(theme::action_button(true, theme::SYSTEM_WHITE))
        .on_press(Message::SonosTransport(TransportAction::TogglePlayPause)),
        button(icon(IconKind::SkipForward, 20.0, theme::TEXT_PRIMARY))
            .padding(12)
            .style(theme::circular_ghost_button)
            .on_press(Message::SonosTransport(TransportAction::Next)),
    ]
    .spacing(20)
    .align_y(Alignment::Center);

    let now_playing_card = container(
        column![
            row![
                art_view,
                column![
                    text(&sonos.track_title)
                        .size(access.px(24.0))
                        .font(theme::FONT_BOLD)
                        .color(theme::TEXT_PRIMARY),
                    text(format!("{} — {}", sonos.artist, sonos.album))
                        .size(access.px(15.0))
                        .color(theme::TEXT_SECONDARY),
                    Space::with_height(Length::Fixed(8.0)),
                    scrubber,
                    row![
                        text(format!("{pos_m}:{pos_s:02}"))
                            .size(access.px(13.0))
                            .color(theme::TEXT_TERTIARY),
                        Space::with_width(Length::Fill),
                        text(format!("−{rem_m}:{rem_s:02}"))
                            .size(access.px(13.0))
                            .color(theme::TEXT_TERTIARY),
                    ],
                ]
                .spacing(3)
                .width(Length::Fill),
            ]
            .spacing(22)
            .align_y(Alignment::Center),
            container(transport_row)
                .width(Length::Fill)
                .center_x(Length::Fill),
        ]
        .spacing(16),
    )
    .padding(22)
    .style(theme::elevated_subcard(access.high_contrast));

    let volume_card = container(
        column![
            row![
                text("Soundbar Volume")
                    .size(access.px(16.0))
                    .font(theme::FONT_SEMIBOLD)
                    .color(theme::TEXT_PRIMARY),
                Space::with_width(Length::Fill),
                text(if sonos.muted {
                    "Muted".to_string()
                } else {
                    format!("{}%", sonos.volume)
                })
                .size(access.px(18.0))
                .font(theme::FONT_BOLD)
                .color(theme::TEXT_PRIMARY),
            ]
            .align_y(Alignment::Center),
            row![
                icon(
                    if sonos.muted {
                        IconKind::SpeakerMute
                    } else {
                        IconKind::SpeakerWave
                    },
                    22.0,
                    theme::TEXT_SECONDARY,
                ),
                canvas(
                    PillSlider::horizontal(
                        sonos.volume as f32,
                        0.0,
                        100.0,
                        theme::SYSTEM_WHITE,
                        |v| Message::SetSonosVolume(v.round() as u8),
                    )
                    .muted(sonos.muted),
                )
                .width(Length::Fill)
                .height(Length::Fixed(52.0)),
                button(
                    row![
                        icon(
                            if sonos.muted {
                                IconKind::SpeakerMute
                            } else {
                                IconKind::SpeakerWave
                            },
                            17.0,
                            if sonos.muted {
                                Color::WHITE
                            } else {
                                theme::TEXT_PRIMARY
                            },
                        ),
                        text(if sonos.muted { "Unmute" } else { "Mute" })
                            .size(access.px(15.0))
                            .font(theme::FONT_SEMIBOLD),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center)
                )
                .padding([13, 22])
                .style(theme::action_button(sonos.muted, theme::SYSTEM_RED))
                .on_press(Message::ToggleSonosMute(!sonos.muted)),
            ]
            .spacing(16)
            .align_y(Alignment::Center),
        ]
        .spacing(12),
    )
    .padding(22)
    .style(theme::elevated_subcard(access.high_contrast));

    let body = column![header, now_playing_card, volume_card]
        .spacing(18)
        .width(Length::Fill);

    modal_sheet_frame(body.into(), 820.0, access, Message::CloseModal)
}
