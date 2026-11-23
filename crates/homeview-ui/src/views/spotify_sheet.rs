//! The Spotify sheet: search, the playlists and recently played tracks, and a bar showing
//! what is playing.

use std::collections::HashMap;

use homeview_core::accounts::{AccountStore, IntegrationApp};
use homeview_core::models::{
    HomeStateSnapshot, SonosState, SpotifyCatalog, SpotifyPlaylist, SpotifyTrack, TransportAction,
    TransportState,
};
use homeview_core::setup::LinkStatus;
use iced::widget::{button, column, container, image, row, scrollable, stack, text, Column, Space};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding, Theme};

use crate::app::Message;
use crate::theme::{self, radius, space, type_scale, UiAccessSettings};
use crate::views::keyboard::KeyboardTarget;
use crate::views::sonos_modal::{
    artist_and_album, cover_tile, ellipsize, format_clock, motion_phase, player_state,
    round_button, sheet_header, single_line, status_sheet, waiting, PlayerState, RoundLook,
    SHEET_PADDING, SPOTIFY_GREEN, TOUCH_TARGET,
};
use crate::views::{empty_state, modal_sheet_frame, search_field};
use crate::widgets::icon::{icon, icon_badge, IconKind};
use crate::widgets::motion::pressable;
use crate::widgets::now_playing::{equalizer_bars, tappable};

const SHEET_WIDTH: f32 = 1160.0;
const CONTENT_WIDTH: f32 = SHEET_WIDTH - 2.0 * SHEET_PADDING;
/// Kept clear on the right of the list for the scroll bar.
const SCROLL_GUTTER: f32 = 16.0;
/// Height of the scrolling area. With the header, the search field and the bar at the bottom
/// the sheet stays inside a 1080-pixel-high screen.
const LIST_HEIGHT: f32 = 620.0;
const MINI_PLAYER_HEIGHT: f32 = 80.0;

const PLAYLIST_COLUMNS: usize = 5;
const PLAYLIST_GAP: f32 = 10.0;
/// Space around a playlist's cover inside its tap target.
const PLAYLIST_PADDING: f32 = 6.0;
const PLAYLIST_COVER: f32 =
    (CONTENT_WIDTH - SCROLL_GUTTER - PLAYLIST_GAP * (PLAYLIST_COLUMNS as f32 - 1.0))
        / PLAYLIST_COLUMNS as f32
        - 2.0 * PLAYLIST_PADDING;

const TRACK_COVER: f32 = 52.0;
const TRACK_ROW_PADDING: f32 = 10.0;
/// Room for a track's length at the end of its row.
const TRACK_LENGTH_WIDTH: f32 = 72.0;
/// Width left for a track's title and artist.
const TRACK_TEXT_WIDTH: f32 = CONTENT_WIDTH
    - SCROLL_GUTTER
    - 2.0 * TRACK_ROW_PADDING
    - TRACK_COVER
    - TRACK_LENGTH_WIDTH
    - 2.0 * space::L;

/// What the sheet as a whole has to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SheetState<'a> {
    NotSignedIn,
    /// Signed in, and the library has not arrived yet.
    Connecting,
    /// Signed in but Spotify cannot be reached; the text says why.
    Offline(&'a str),
    Ready,
}

/// Decides what the sheet shows from the saved sign-in, the link to Spotify and whether the
/// library has loaded. A missing link status means "not set up".
fn sheet_state(connected: bool, link: Option<&LinkStatus>, authenticated: bool) -> SheetState<'_> {
    if !connected {
        return SheetState::NotSignedIn;
    }
    match link {
        Some(LinkStatus::Offline(reason)) => SheetState::Offline(reason),
        _ if authenticated => SheetState::Ready,
        _ => SheetState::Connecting,
    }
}

/// What the scrolling area shows.
#[derive(Debug, Clone, Copy)]
enum Browse<'a> {
    /// Nothing typed: playlists and recently played.
    Library,
    /// Waiting for Spotify to answer what was typed.
    Searching,
    /// Spotify's answer to `query`.
    Results {
        query: &'a str,
        tracks: &'a [SpotifyTrack],
    },
    /// Spotify found nothing for what was typed.
    NoResults,
}

/// Decides what the scrolling area shows for the text in the search field. The search itself
/// is done by Spotify; `catalog` carries the latest answer and the query it belongs to.
fn browse_state<'a>(typed: &str, catalog: &'a SpotifyCatalog) -> Browse<'a> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Browse::Library;
    }
    if catalog.searching {
        return Browse::Searching;
    }
    let answered_query = catalog.search_query.trim();
    let answered = answered_query == typed;
    // While the answer for the latest keystrokes is on its way, the answer to what was typed
    // just before stays up, under the query it was for.
    let refines = !answered_query.is_empty()
        && (typed.starts_with(answered_query) || answered_query.starts_with(typed));
    if !catalog.search_results.is_empty() && (answered || refines) {
        Browse::Results {
            query: answered_query,
            tracks: &catalog.search_results,
        }
    } else if answered {
        Browse::NoResults
    } else {
        Browse::Searching
    }
}

/// Whether `track` is what the speaker has loaded right now, judged by title and artist.
fn is_current_track(track: &SpotifyTrack, player: &SonosState) -> bool {
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    player.online
        && player.has_track()
        && same(&track.title, &player.track_title)
        && same(&track.artist, &player.artist)
}

/// "1 song", "42 songs".
fn song_count_label(count: u32) -> String {
    if count == 1 {
        "1 song".to_string()
    } else {
        format!("{count} songs")
    }
}

/// The line under the title: who is signed in and where music will start.
fn account_line(account_label: &str, target_speaker: &str) -> String {
    let target = if target_speaker.trim().is_empty() {
        "Plays on the Spotify device that is active".to_string()
    } else {
        format!("Plays on {}", target_speaker.trim())
    };
    if account_label.trim().is_empty() {
        target
    } else {
        format!("{} · {target}", account_label.trim())
    }
}

/// The Spotify sheet in whichever state the sign-in and the library are in.
pub fn view<'a>(
    snapshot: &'a HomeStateSnapshot,
    accounts: &'a AccountStore,
    covers: &'a HashMap<String, image::Handle>,
    search_query: &'a str,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let state = sheet_state(
        accounts.is_connected(IntegrationApp::Spotify),
        snapshot.links.get(&IntegrationApp::Spotify),
        snapshot.spotify.authenticated,
    );
    match state {
        SheetState::NotSignedIn => status_sheet("Spotify", not_signed_in(access), access),
        SheetState::Offline(reason) => status_sheet("Spotify", offline(reason, access), access),
        SheetState::Connecting => status_sheet(
            "Spotify",
            container(waiting("Connecting to Spotify…".to_string(), None, access))
                .width(Length::Fill)
                .height(Length::Fixed(280.0))
                .into(),
            access,
        ),
        SheetState::Ready => {
            let now_playing = player_state(snapshot, accounts) == PlayerState::Track;
            modal_sheet_frame(
                browser(snapshot, covers, search_query, now_playing, access),
                SHEET_WIDTH,
                access,
                Message::CloseModal,
            )
        }
    }
}

/// No Spotify account is connected: says so and leads to Settings.
fn not_signed_in<'a>(access: UiAccessSettings) -> Element<'a, Message> {
    empty_state(
        IconKind::SpotifyWaves,
        SPOTIFY_GREEN,
        "Spotify Is Not Connected",
        "Sign in to Spotify in Settings to browse your playlists and start music from here.",
        Some((
            "Open Spotify Settings",
            Message::OpenAppSettings(IntegrationApp::Spotify),
        )),
        access,
    )
}

/// Signed in, but Spotify cannot be reached: the reason, and a way to Settings.
fn offline<'a>(reason: &'a str, access: UiAccessSettings) -> Element<'a, Message> {
    empty_state(
        IconKind::Alert,
        theme::SYSTEM_ORANGE,
        "Spotify Not Reachable",
        reason,
        Some((
            "Open Spotify Settings",
            Message::OpenAppSettings(IntegrationApp::Spotify),
        )),
        access,
    )
}

/// The signed-in sheet: header, search field, the scrolling library or search results, and
/// the bar for what is playing.
fn browser<'a>(
    snapshot: &'a HomeStateSnapshot,
    covers: &'a HashMap<String, image::Handle>,
    typed: &'a str,
    now_playing: bool,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let catalog = &snapshot.spotify;
    let player = &snapshot.sonos;

    let header = sheet_header(
        Some(icon_badge(
            IconKind::SpotifyWaves,
            48.0,
            26.0,
            Color::from_rgb(0.04, 0.08, 0.05),
            SPOTIFY_GREEN,
        )),
        "Spotify",
        Some(&account_line(
            &catalog.account_label,
            &catalog.target_speaker,
        )),
        CONTENT_WIDTH - 260.0,
        Vec::new(),
        access,
    );

    let search = search_field(
        "Search songs, artists or albums",
        typed,
        KeyboardTarget::SpotifySearch,
        access.keyboard,
        Message::SpotifySearchChanged,
        access.px(type_scale::BODY + 1.0),
        [16.0, 20.0],
        Length::Fill,
        theme::glass_search_input,
    );

    // The list takes the room of the bar when nothing is playing, so the sheet keeps its size.
    let list_height = if now_playing {
        LIST_HEIGHT
    } else {
        LIST_HEIGHT + MINI_PLAYER_HEIGHT + space::L
    };
    let list: Element<'a, Message> = match browse_state(typed, catalog) {
        Browse::Library => scrolling(library(catalog, player, covers, access), list_height),
        Browse::Results { query, tracks } => scrolling(
            column![
                section_title(format!("Results for “{}”", ellipsize(query, 40)), access),
                track_list(tracks, player, covers, access),
            ]
            .spacing(space::M)
            .into(),
            list_height,
        ),
        Browse::Searching => container(waiting(
            format!("Searching for “{}”…", ellipsize(typed.trim(), 40)),
            None,
            access,
        ))
        .width(Length::Fill)
        .height(Length::Fixed(list_height))
        .into(),
        Browse::NoResults => container(
            container(
                column![
                    text(format!("No results for “{}”", ellipsize(typed.trim(), 40)))
                        .size(access.px(type_scale::HEADLINE))
                        .font(theme::FONT_SEMIBOLD)
                        .color(theme::TEXT_PRIMARY),
                    text("Check the spelling or try other words.")
                        .size(access.px(type_scale::BODY))
                        .color(theme::TEXT_SECONDARY),
                ]
                .spacing(space::S)
                .align_x(Alignment::Center),
            )
            .center(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fixed(list_height))
        .into(),
    };
    let mut body = column![header, search, list]
        .spacing(space::L)
        .width(Length::Fill);
    if now_playing {
        body = body.push(mini_player(catalog, player, covers, access));
    }
    body.into()
}

/// Puts `content` in the scrolling area, clear of the scroll bar.
fn scrolling<'a>(content: Element<'a, Message>, height: f32) -> Element<'a, Message> {
    scrollable(container(content).padding(Padding {
        right: SCROLL_GUTTER,
        bottom: space::S,
        ..Padding::ZERO
    }))
    .width(Length::Fill)
    .height(Length::Fixed(height))
    .style(scroll_bar)
    .into()
}

/// A thin scroll bar that stays out of the way of the covers.
fn scroll_bar(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let mut style = scrollable::default(theme, status);
    let rail = scrollable::Rail {
        background: None,
        border: Border::default(),
        scroller: scrollable::Scroller {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.24),
            border: Border {
                radius: 999.0.into(),
                ..Border::default()
            },
        },
    };
    style.vertical_rail = rail;
    style.horizontal_rail = rail;
    style
}

/// The title above a group in the list.
fn section_title<'a>(title: String, access: UiAccessSettings) -> Element<'a, Message> {
    text(title)
        .size(access.px(type_scale::HEADLINE))
        .font(theme::FONT_BOLD)
        .color(theme::TEXT_PRIMARY)
        .into()
}

/// A line of secondary text standing in for a group that has nothing in it.
fn empty_group<'a>(message: &'a str, access: UiAccessSettings) -> Element<'a, Message> {
    container(
        text(message)
            .size(access.px(type_scale::BODY))
            .color(theme::TEXT_SECONDARY),
    )
    .padding([space::M, 0.0])
    .into()
}

/// The library: the playlists as a grid of covers, then the recently played tracks.
fn library<'a>(
    catalog: &'a SpotifyCatalog,
    player: &'a SonosState,
    covers: &'a HashMap<String, image::Handle>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let playlists: Element<'a, Message> = if catalog.playlists.is_empty() {
        empty_group("No playlists yet", access)
    } else {
        let mut grid = Column::new().spacing(PLAYLIST_GAP);
        for shelf in catalog.playlists.chunks(PLAYLIST_COLUMNS) {
            let mut tiles = row![].spacing(PLAYLIST_GAP);
            for playlist in shelf {
                tiles = tiles.push(playlist_tile(playlist, covers, access));
            }
            grid = grid.push(tiles);
        }
        grid.into()
    };
    let recent: Element<'a, Message> = if catalog.tracks.is_empty() {
        empty_group("Nothing played recently", access)
    } else {
        track_list(&catalog.tracks, player, covers, access)
    };

    column![
        section_title("Playlists".to_string(), access),
        playlists,
        Space::with_height(Length::Fixed(space::M)),
        section_title("Recently Played".to_string(), access),
        recent,
    ]
    .spacing(space::M)
    .into()
}

/// One playlist: its cover over its name and number of songs. Tapping starts it.
fn playlist_tile<'a>(
    playlist: &'a SpotifyPlaylist,
    covers: &'a HashMap<String, image::Handle>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let art = playlist.image_url.as_ref().and_then(|url| covers.get(url));
    let [r, g, b] = playlist.accent_rgb;
    let tile = column![
        cover_tile(
            art,
            PLAYLIST_COVER,
            Color::from_rgb8(r, g, b),
            IconKind::MusicNote,
            radius::CONTROL,
            access.high_contrast,
        ),
        column![
            single_line(
                &playlist.name,
                PLAYLIST_COVER,
                access.px(type_scale::BODY - 1.0),
                theme::FONT_SEMIBOLD,
                theme::TEXT_PRIMARY,
            ),
            text(song_count_label(playlist.track_count))
                .size(access.px(type_scale::CAPTION))
                .color(theme::TEXT_TERTIARY),
        ]
        .spacing(2),
    ]
    .spacing(space::S)
    .width(Length::Fixed(PLAYLIST_COVER));

    tappable(
        container(tile).padding(PLAYLIST_PADDING),
        Message::PlaySpotifyPlaylist(playlist.id.clone()),
        radius::CARD,
        !access.reduce_motion,
    )
}

/// Tracks as rows, one under the other with a hairline between them.
fn track_list<'a>(
    tracks: &'a [SpotifyTrack],
    player: &'a SonosState,
    covers: &'a HashMap<String, image::Handle>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut list = Column::new();
    for (index, track) in tracks.iter().enumerate() {
        if index > 0 {
            list = list.push(
                container(container(Space::new(Length::Fill, Length::Fixed(1.0))).style(hairline))
                    .padding(Padding {
                        left: TRACK_ROW_PADDING + TRACK_COVER + space::L,
                        ..Padding::ZERO
                    }),
            );
        }
        list = list.push(track_row(track, player, covers, access));
    }
    list.into()
}

/// The line between two rows of a list.
fn hairline(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.07))),
        ..container::Style::default()
    }
}

/// One track: small cover, title over artist and album, and its length. Tapping plays it.
/// The track the speaker has loaded is marked in green with equaliser bars over its cover.
fn track_row<'a>(
    track: &'a SpotifyTrack,
    player: &'a SonosState,
    covers: &'a HashMap<String, image::Handle>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let current = is_current_track(track, player);
    let art = track.image_url.as_ref().and_then(|url| covers.get(url));
    let [r, g, b] = track.accent_rgb;
    let cover = cover_tile(
        art,
        TRACK_COVER,
        Color::from_rgb8(r, g, b),
        IconKind::MusicNote,
        radius::CONTROL - 4.0,
        access.high_contrast,
    );
    let cover: Element<'a, Message> = if current {
        // The bars dance only while the music does.
        let phase = motion_phase(access).filter(|_| player.transport == TransportState::Playing);
        stack![
            cover,
            container(equalizer_bars(22.0, 20.0, SPOTIFY_GREEN, phase))
                .center(Length::Fill)
                .style(cover_scrim),
        ]
        .into()
    } else {
        cover
    };

    let content = row![
        cover,
        column![
            single_line(
                &track.title,
                TRACK_TEXT_WIDTH,
                access.px(type_scale::BODY + 1.0),
                theme::FONT_SEMIBOLD,
                if current {
                    SPOTIFY_GREEN
                } else {
                    theme::TEXT_PRIMARY
                },
            ),
            single_line(
                &artist_and_album(&track.artist, &track.album, "·"),
                TRACK_TEXT_WIDTH,
                access.px(type_scale::FOOTNOTE),
                theme::FONT_REGULAR,
                theme::TEXT_SECONDARY,
            ),
        ]
        .spacing(2),
        Space::with_width(Length::Fill),
        text(format_clock(track.duration_secs))
            .size(access.px(type_scale::FOOTNOTE))
            .color(theme::TEXT_TERTIARY),
    ]
    .spacing(space::L)
    .align_y(Alignment::Center);

    tappable(
        container(content)
            .padding(TRACK_ROW_PADDING)
            .width(Length::Fill),
        Message::PlaySpotifyTrack(track.id.clone()),
        radius::CONTROL,
        false,
    )
}

/// Darkens a cover so the equaliser bars drawn over it stand out.
fn cover_scrim(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.62))),
        border: Border {
            radius: (radius::CONTROL - 4.0).into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// The bar at the bottom for what is playing: cover, title and artist (tapping them opens the
/// Now Playing sheet), then play or pause and next.
fn mini_player<'a>(
    catalog: &'a SpotifyCatalog,
    player: &'a SonosState,
    covers: &'a HashMap<String, image::Handle>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let tint = Color::from_rgb(
        player.palette[0][0],
        player.palette[0][1],
        player.palette[0][2],
    );
    // The sheet is only given the list covers, so the bar borrows the cover of the same
    // track in the library when it is there.
    let art = catalog
        .tracks
        .iter()
        .chain(&catalog.search_results)
        .filter(|track| is_current_track(track, player))
        .find_map(|track| covers.get(track.image_url.as_ref()?));
    let text_width = CONTENT_WIDTH - 2.0 * space::L - TRACK_COVER - 2.0 * TOUCH_TARGET - 120.0;
    let open_now_playing = button(
        row![
            cover_tile(
                art,
                TRACK_COVER,
                tint,
                IconKind::MusicNote,
                radius::CONTROL - 4.0,
                access.high_contrast,
            ),
            column![
                single_line(
                    &player.track_title,
                    text_width,
                    access.px(type_scale::BODY + 1.0),
                    theme::FONT_SEMIBOLD,
                    theme::TEXT_PRIMARY,
                ),
                single_line(
                    &artist_and_album(&player.artist, &player.speaker_name, "·"),
                    text_width,
                    access.px(type_scale::FOOTNOTE),
                    theme::FONT_REGULAR,
                    theme::TEXT_SECONDARY,
                ),
            ]
            .spacing(2),
            Space::with_width(Length::Fill),
            icon(IconKind::ChevronRight, 18.0, theme::TEXT_TERTIARY),
        ]
        .spacing(space::L)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(0)
    .style(plain_button)
    .on_press(Message::OpenSonosModal);

    let play_or_pause = if player.transport == TransportState::Playing {
        IconKind::Pause
    } else {
        IconKind::Play
    };
    container(
        row![
            pressable(open_now_playing, !access.reduce_motion),
            round_button(
                play_or_pause,
                24.0,
                TOUCH_TARGET,
                RoundLook::Primary,
                Message::SonosTransport(TransportAction::TogglePlayPause),
                access,
            ),
            round_button(
                IconKind::SkipForward,
                22.0,
                TOUCH_TARGET,
                RoundLook::Quiet,
                Message::SonosTransport(TransportAction::Next),
                access,
            ),
        ]
        .spacing(space::L)
        .align_y(Alignment::Center),
    )
    .height(Length::Fixed(MINI_PLAYER_HEIGHT))
    .padding([0.0, space::L])
    .center_y(Length::Fixed(MINI_PLAYER_HEIGHT))
    .style(theme::elevated_subcard(access.high_contrast))
    .into()
}

/// A button with no surface of its own; what it holds is the whole of its look.
fn plain_button(_theme: &Theme, _status: button::Status) -> button::Style {
    button::Style {
        background: None,
        text_color: theme::TEXT_PRIMARY,
        ..button::Style::default()
    }
}

#[cfg(test)]
mod tests {
    use homeview_core::models::AudioSourceKind;

    use super::*;

    fn track(title: &str, artist: &str) -> SpotifyTrack {
        SpotifyTrack {
            id: title.to_lowercase(),
            title: title.into(),
            artist: artist.into(),
            album: "Album".into(),
            duration_secs: 200,
            uri: String::new(),
            accent_rgb: [80, 120, 200],
            image_url: None,
            art: None,
        }
    }

    fn catalog(query: &str, results: Vec<SpotifyTrack>, searching: bool) -> SpotifyCatalog {
        SpotifyCatalog {
            authenticated: true,
            search_query: query.into(),
            search_results: results,
            searching,
            ..SpotifyCatalog::signed_out()
        }
    }

    #[test]
    fn the_sheet_follows_the_sign_in_and_the_link() {
        let offline = LinkStatus::Offline("Spotify could not be reached.".into());
        assert_eq!(
            sheet_state(false, Some(&LinkStatus::Online), true),
            SheetState::NotSignedIn
        );
        assert_eq!(
            sheet_state(true, Some(&offline), true),
            SheetState::Offline("Spotify could not be reached.")
        );
        assert_eq!(
            sheet_state(true, Some(&LinkStatus::Connecting), false),
            SheetState::Connecting
        );
        assert_eq!(sheet_state(true, None, false), SheetState::Connecting);
        assert_eq!(
            sheet_state(true, Some(&LinkStatus::Online), true),
            SheetState::Ready
        );
        // The library that is already here stays usable while the link reconnects.
        assert_eq!(
            sheet_state(true, Some(&LinkStatus::Connecting), true),
            SheetState::Ready
        );
    }

    #[test]
    fn an_empty_search_field_shows_the_library() {
        let stale = catalog("city", vec![track("Midnight City", "M83")], false);
        assert!(matches!(browse_state("", &stale), Browse::Library));
        assert!(matches!(browse_state("   ", &stale), Browse::Library));
    }

    #[test]
    fn typed_text_shows_a_spinner_until_spotify_answers() {
        assert!(matches!(
            browse_state("midn", &catalog("", Vec::new(), true)),
            Browse::Searching
        ));
        // Not marked as searching yet, but nothing has been answered either.
        assert!(matches!(
            browse_state("midn", &catalog("", Vec::new(), false)),
            Browse::Searching
        ));
        assert!(matches!(
            browse_state("midn", &catalog("mid", Vec::new(), false)),
            Browse::Searching
        ));
    }

    #[test]
    fn answers_are_shown_under_the_query_they_belong_to() {
        let found = catalog("city", vec![track("Midnight City", "M83")], false);
        match browse_state(" city ", &found) {
            Browse::Results { query, tracks } => {
                assert_eq!(query, "city");
                assert_eq!(tracks.len(), 1);
            }
            other => panic!("{other:?}"),
        }
        // The answer to "cit" stays up, labelled "cit", while "city" has no answer yet.
        let earlier = catalog("cit", vec![track("Midnight City", "M83")], false);
        assert!(matches!(
            browse_state("city", &earlier),
            Browse::Results { query: "cit", .. }
        ));
        // An answer to something else entirely is not shown under new text.
        let unrelated = catalog("abba", vec![track("Waterloo", "ABBA")], false);
        assert!(matches!(
            browse_state("city", &unrelated),
            Browse::Searching
        ));
    }

    #[test]
    fn no_results_only_once_this_query_was_answered_empty() {
        assert!(matches!(
            browse_state("zzzz", &catalog("zzzz", Vec::new(), false)),
            Browse::NoResults
        ));
        assert!(matches!(
            browse_state("zzzz", &catalog("zzzz", Vec::new(), true)),
            Browse::Searching
        ));
    }

    #[test]
    fn the_current_track_is_matched_by_title_and_artist() {
        let player = SonosState {
            online: true,
            source: AudioSourceKind::Spotify,
            track_title: "Midnight City".into(),
            artist: "M83".into(),
            ..SonosState::idle()
        };
        assert!(is_current_track(&track("Midnight City", "M83"), &player));
        assert!(is_current_track(&track("midnight city ", "m83"), &player));
        assert!(!is_current_track(
            &track("Midnight City", "Someone Else"),
            &player
        ));
        assert!(!is_current_track(&track("Breathe", "M83"), &player));

        let unreachable = SonosState {
            online: false,
            ..player
        };
        assert!(!is_current_track(
            &track("Midnight City", "M83"),
            &unreachable
        ));
        // Two empty titles are not "the same track".
        assert!(!is_current_track(&track("", ""), &SonosState::idle()));
    }

    #[test]
    fn labels() {
        assert_eq!(song_count_label(0), "0 songs");
        assert_eq!(song_count_label(1), "1 song");
        assert_eq!(song_count_label(42), "42 songs");

        assert_eq!(
            account_line("Home Premium", "Living Room"),
            "Home Premium · Plays on Living Room"
        );
        assert_eq!(
            account_line("Home Premium", ""),
            "Home Premium · Plays on the Spotify device that is active"
        );
        assert_eq!(account_line(" ", "Kitchen"), "Plays on Kitchen");
    }

    #[test]
    fn five_playlist_tiles_fill_the_width_of_the_list() {
        let tile = PLAYLIST_COVER + 2.0 * PLAYLIST_PADDING;
        let used = tile * PLAYLIST_COLUMNS as f32 + PLAYLIST_GAP * (PLAYLIST_COLUMNS as f32 - 1.0);
        assert!(
            (used - (CONTENT_WIDTH - SCROLL_GUTTER)).abs() < 0.01,
            "{used}"
        );
    }
}
