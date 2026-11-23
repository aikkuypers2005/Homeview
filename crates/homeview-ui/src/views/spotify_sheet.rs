use homeview_core::accounts::IntegrationApp;
use homeview_core::models::{TransportAction, TransportState};
use iced::widget::{button, canvas, column, container, image, row, scrollable, text, Space};
use iced::{Alignment, Color, ContentFit, Element, Length};

use crate::app::Message;
use crate::theme::{self, UiAccessSettings};
use crate::views::keyboard::KeyboardTarget;
use crate::views::{modal_sheet_frame, search_field};
use crate::widgets::icon::{icon, icon_badge, IconKind};
use crate::widgets::pill_slider::PillSlider;

pub fn view<'a>(
    snapshot: &'a homeview_core::models::HomeStateSnapshot,
    _accounts: &'a homeview_core::accounts::AccountStore,
    _covers: &'a std::collections::HashMap<String, image::Handle>,
    search_query: &'a str,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let catalog = &snapshot.spotify;
    let sonos = &snapshot.sonos;
    let album_art: Option<&image::Handle> = None;
    let header = row![
        icon_badge(
            IconKind::MusicNote,
            46.0,
            21.0,
            Color::WHITE,
            Color::from_rgb8(250, 45, 85),
        ),
        column![
            text("Music & Sonos Soundbar")
                .size(access.px(24.0))
                .font(theme::FONT_BOLD)
                .color(theme::TEXT_PRIMARY),
            row![
                icon(IconKind::SpeakerWave, 15.0, theme::TEXT_SECONDARY),
                text(if catalog.authenticated {
                    format!(
                        "{} · Set up for {}",
                        sonos.speaker_name, catalog.account_label
                    )
                } else {
                    format!("{} · Not set up", sonos.speaker_name)
                })
                .size(access.px(14.0))
                .color(theme::TEXT_SECONDARY),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        ]
        .spacing(3),
        Space::with_width(Length::Fill),
        button(
            text(if catalog.authenticated {
                "Setup"
            } else {
                "Set Up"
            })
            .size(access.px(14.0))
            .font(theme::FONT_SEMIBOLD),
        )
        .padding([11, 18])
        .style(theme::action_button(
            !catalog.authenticated,
            theme::SYSTEM_GREEN,
        ))
        .on_press(Message::OpenAppSettings(IntegrationApp::Spotify)),
        button(
            text("Done")
                .size(access.px(15.0))
                .font(theme::FONT_SEMIBOLD)
        )
        .padding([12, 26])
        .style(theme::action_button(true, theme::SYSTEM_WHITE))
        .on_press(Message::CloseModal),
    ]
    .spacing(16)
    .align_y(Alignment::Center);

    // Embedded Now Playing + Sonos Soundbar Volume Deck
    let art_thumb: Element<'a, Message> = if let Some(h) = album_art {
        image(h.clone())
            .width(Length::Fixed(64.0))
            .height(Length::Fixed(64.0))
            .content_fit(ContentFit::Cover)
            .into()
    } else {
        Space::new(Length::Fixed(64.0), Length::Fixed(64.0)).into()
    };

    let is_playing = sonos.transport == TransportState::Playing;
    let sonos_deck = container(
        row![
            art_thumb,
            column![
                text(&sonos.track_title)
                    .size(access.px(18.0))
                    .font(theme::FONT_BOLD)
                    .color(theme::TEXT_PRIMARY),
                text(format!("{} — {}", sonos.artist, sonos.album))
                    .size(access.px(14.0))
                    .color(theme::TEXT_SECONDARY),
            ]
            .spacing(2)
            .width(Length::FillPortion(4)),
            row![
                button(icon(IconKind::SkipBack, 18.0, theme::TEXT_PRIMARY))
                    .padding(10)
                    .style(theme::circular_ghost_button)
                    .on_press(Message::SonosTransport(TransportAction::Previous)),
                button(icon(
                    if is_playing {
                        IconKind::Pause
                    } else {
                        IconKind::Play
                    },
                    19.0,
                    Color::from_rgb(0.05, 0.06, 0.09),
                ))
                .padding(12)
                .style(theme::action_button(true, theme::SYSTEM_WHITE))
                .on_press(Message::SonosTransport(TransportAction::TogglePlayPause)),
                button(icon(IconKind::SkipForward, 18.0, theme::TEXT_PRIMARY))
                    .padding(10)
                    .style(theme::circular_ghost_button)
                    .on_press(Message::SonosTransport(TransportAction::Next)),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            Space::with_width(Length::Fixed(12.0)),
            row![
                icon(
                    if sonos.muted {
                        IconKind::SpeakerMute
                    } else {
                        IconKind::SpeakerWave
                    },
                    18.0,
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
                .width(Length::Fixed(210.0))
                .height(Length::Fixed(36.0)),
                button(
                    text(if sonos.muted {
                        "Muted".to_string()
                    } else {
                        format!("{}%", sonos.volume)
                    })
                    .size(access.px(14.0))
                    .font(theme::FONT_SEMIBOLD)
                )
                .padding([9, 14])
                .style(theme::action_button(sonos.muted, theme::SYSTEM_RED))
                .on_press(Message::ToggleSonosMute(!sonos.muted)),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(16)
        .align_y(Alignment::Center),
    )
    .padding([14, 18])
    .style(theme::elevated_subcard(access.high_contrast));

    let search = search_field(
        "Search songs, artists or albums",
        search_query,
        KeyboardTarget::SpotifySearch,
        access.keyboard,
        Message::SpotifySearchChanged,
        access.px(16.0),
        [13, 18],
        Length::Fill,
        theme::glass_search_input,
    );

    let mut playlist_row = row![].spacing(14);
    for pl in &catalog.playlists {
        playlist_row = playlist_row.push(
            button(
                column![
                    row![
                        icon(IconKind::MusicNote, 16.0, theme::TEXT_PRIMARY),
                        Space::with_width(Length::Fill),
                        text(format!("{} songs", pl.track_count))
                            .size(access.px(13.0))
                            .color(theme::TEXT_SECONDARY),
                    ]
                    .align_y(Alignment::Center),
                    Space::with_height(Length::Fixed(6.0)),
                    text(&pl.name)
                        .size(access.px(16.0))
                        .font(theme::FONT_SEMIBOLD)
                        .color(theme::TEXT_PRIMARY),
                    text(&pl.subtitle)
                        .size(access.px(13.0))
                        .color(theme::TEXT_SECONDARY),
                ]
                .spacing(3)
                .width(Length::Fill),
            )
            .width(Length::FillPortion(1))
            .padding(16)
            .style(theme::light_tile_button(
                true,
                pl.accent_rgb,
                access.high_contrast,
            ))
            .on_press(Message::PlaySpotifyPlaylist(pl.id.clone())),
        );
    }

    let q_lower = search_query.trim().to_lowercase();
    let mut track_list = column![].spacing(10);
    let mut matched_any = false;

    for trk in &catalog.tracks {
        if !q_lower.is_empty()
            && !trk.title.to_lowercase().contains(&q_lower)
            && !trk.artist.to_lowercase().contains(&q_lower)
            && !trk.album.to_lowercase().contains(&q_lower)
        {
            continue;
        }
        matched_any = true;
        let is_now_playing = trk.title == sonos.track_title;
        let mins = trk.duration_secs / 60;
        let secs = trk.duration_secs % 60;

        let play_icon_fg = if is_now_playing {
            Color::from_rgb(0.06, 0.07, 0.10)
        } else {
            theme::TEXT_PRIMARY
        };

        let row_item = container(
            row![
                column![
                    text(&trk.title)
                        .size(access.px(16.0))
                        .font(theme::FONT_SEMIBOLD)
                        .color(if is_now_playing {
                            theme::SYSTEM_GREEN
                        } else {
                            theme::TEXT_PRIMARY
                        }),
                    text(format!("{} · {}", trk.artist, trk.album))
                        .size(access.px(13.0))
                        .color(theme::TEXT_SECONDARY),
                ]
                .spacing(2),
                Space::with_width(Length::Fill),
                text(format!("{mins}:{secs:02}"))
                    .size(access.px(14.0))
                    .color(theme::TEXT_TERTIARY),
                button(
                    row![
                        icon(
                            if is_now_playing {
                                IconKind::SpeakerWave
                            } else {
                                IconKind::Play
                            },
                            15.0,
                            play_icon_fg,
                        ),
                        text(if is_now_playing { "Playing" } else { "Play" })
                            .size(access.px(14.0))
                            .font(theme::FONT_SEMIBOLD),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center)
                )
                .padding([10, 18])
                .style(theme::action_button(is_now_playing, theme::SYSTEM_WHITE))
                .on_press(Message::PlaySpotifyTrack(trk.id.clone())),
            ]
            .spacing(16)
            .align_y(Alignment::Center),
        )
        .padding([12, 18])
        .style(theme::elevated_subcard(access.high_contrast));

        track_list = track_list.push(row_item);
    }

    if !matched_any {
        track_list = track_list.push(
            container(
                row![
                    text("No matching songs found.")
                        .size(access.px(15.0))
                        .color(theme::TEXT_SECONDARY),
                    Space::with_width(Length::Fill),
                    button(text("Clear Search").size(access.px(14.0)))
                        .padding([10, 18])
                        .style(theme::action_button(false, theme::SYSTEM_WHITE))
                        .on_press(Message::SpotifySearchChanged(String::new())),
                ]
                .align_y(Alignment::Center),
            )
            .padding(18)
            .style(theme::elevated_subcard(access.high_contrast)),
        );
    }

    let body = column![
        header,
        sonos_deck,
        search,
        playlist_row,
        scrollable(track_list).height(Length::Fixed(240.0)),
    ]
    .spacing(16)
    .width(Length::Fill);

    modal_sheet_frame(body.into(), 1080.0, access, Message::CloseModal)
}
