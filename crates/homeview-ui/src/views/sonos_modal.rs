//! The Now Playing sheet: what the speaker is playing, with transport and volume.
//!
//! The pieces the Spotify, camera and doorbell views share with it also live here: the sheet
//! header, capsule and round buttons, cover tiles, and text that stays on one line.

use homeview_core::accounts::{AccountStore, IntegrationApp};
use homeview_core::models::{
    AudioSourceKind, HomeStateSnapshot, SonosState, TransportAction, TransportState,
};
use homeview_core::setup::LinkStatus;
use iced::font::Weight;
use iced::widget::{button, canvas, column, container, image, row, text, Space};
use iced::{
    Alignment, Background, Border, Color, ContentFit, Element, Font, Length, Radians, Theme,
};

use crate::app::Message;
use crate::theme::{self, radius, space, type_scale, UiAccessSettings};
use crate::views::{empty_state, modal_sheet_frame};
use crate::widgets::icon::{icon, icon_badge, IconKind};
use crate::widgets::motion::pressable;
use crate::widgets::pill_slider::PillSlider;
use crate::widgets::spinner::spinner;

/// Smallest height of anything meant to be touched, for fingers on a wall panel.
pub(super) const TOUCH_TARGET: f32 = 52.0;
/// The padding `modal_sheet_frame` puts either side of a sheet's content.
pub(super) const SHEET_PADDING: f32 = 32.0;
/// Width of a sheet that only has something to say: not set up, not reachable, connecting.
pub(super) const STATUS_SHEET_WIDTH: f32 = 720.0;
/// Spotify's brand green, for its glyph and the track that is playing.
pub(super) const SPOTIFY_GREEN: Color = Color::from_rgb(0.118, 0.843, 0.376);

const SHEET_WIDTH: f32 = 1080.0;
const COVER_SIZE: f32 = 400.0;
const COLUMN_GAP: f32 = 40.0;
/// Width of the column beside the cover.
const DETAILS_WIDTH: f32 = SHEET_WIDTH - 2.0 * SHEET_PADDING - COVER_SIZE - COLUMN_GAP;
/// Height of a line of text as a multiple of its size (the toolkit's default).
const LINE_HEIGHT: f32 = 1.3;

/// What the Now Playing sheet has to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PlayerState<'a> {
    /// Neither a Sonos speaker nor Spotify is connected.
    NotSetUp,
    /// Set up, and the first answer has not arrived yet.
    Connecting,
    /// Set up but not answering. `app` is the integration to look at in Settings.
    Unreachable {
        app: IntegrationApp,
        reason: &'a str,
    },
    /// Signed in to Spotify with no speaker of our own, and nothing is open on any device.
    NoActiveDevice,
    /// The speaker answers and has nothing to play.
    Idle,
    /// The speaker is on its TV input.
    Tv,
    /// A track is playing or paused.
    Track,
}

/// Decides what the Now Playing sheet shows for this home.
pub(super) fn player_state<'a>(
    snapshot: &'a HomeStateSnapshot,
    accounts: &AccountStore,
) -> PlayerState<'a> {
    player_state_from(
        accounts.is_connected(IntegrationApp::Sonos),
        accounts.is_connected(IntegrationApp::Spotify),
        snapshot.links.get(&IntegrationApp::Sonos),
        snapshot.links.get(&IntegrationApp::Spotify),
        &snapshot.sonos,
    )
}

/// `player_state` from the facts it depends on. A missing link status means "not set up".
fn player_state_from<'a>(
    sonos_connected: bool,
    spotify_connected: bool,
    sonos_link: Option<&'a LinkStatus>,
    spotify_link: Option<&'a LinkStatus>,
    player: &SonosState,
) -> PlayerState<'a> {
    if !sonos_connected && !spotify_connected {
        return PlayerState::NotSetUp;
    }
    if player.online {
        return if player.has_track() {
            PlayerState::Track
        } else if player.source == AudioSourceKind::TvArc {
            PlayerState::Tv
        } else {
            PlayerState::Idle
        };
    }
    // Nothing answers. With a speaker set up it is the speaker that should have; without
    // one, playback is whatever Spotify reports.
    if sonos_connected {
        match sonos_link {
            Some(LinkStatus::Offline(reason)) => PlayerState::Unreachable {
                app: IntegrationApp::Sonos,
                reason,
            },
            Some(LinkStatus::Online) => PlayerState::Unreachable {
                app: IntegrationApp::Sonos,
                reason: "The speaker is not answering.",
            },
            Some(LinkStatus::Connecting | LinkStatus::NotSetUp) | None => PlayerState::Connecting,
        }
    } else {
        match spotify_link {
            Some(LinkStatus::Offline(reason)) => PlayerState::Unreachable {
                app: IntegrationApp::Spotify,
                reason,
            },
            Some(LinkStatus::Online) => PlayerState::NoActiveDevice,
            Some(LinkStatus::Connecting | LinkStatus::NotSetUp) | None => PlayerState::Connecting,
        }
    }
}

/// Clock text for a length of time: `m:ss`, or `h:mm:ss` from an hour up.
pub(super) fn format_clock(secs: u32) -> String {
    let (hours, minutes, seconds) = (secs / 3600, secs / 60 % 60, secs % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Shortens `text` to at most `max_chars` characters, ending in an ellipsis when cut.
pub(super) fn ellipsize(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let kept: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// Width of a character of the interface typeface as a share of the text size. Estimated by
/// class of character, which is close enough to decide where a line has to be cut.
fn glyph_em(character: char) -> f32 {
    match character {
        'i' | 'j' | 'l' | 'I' | '.' | ',' | ':' | ';' | '\'' | '!' | '|' | ' ' | '·' => 0.28,
        'f' | 'r' | 't' | '(' | ')' | '[' | ']' | '-' | '"' | '“' | '”' | '/' => 0.38,
        'm' | 'w' | 'M' | '—' | '…' => 0.86,
        'W' | '@' => 1.0,
        'A'..='Z' => 0.69,
        '0'..='9' => 0.63,
        'a'..='z' => 0.57,
        _ => 0.66,
    }
}

/// How much wider than the sum of its characters a line is taken to be. Errs on the wide
/// side, more so for the heavier weights, which run wider.
fn width_margin(heavy: bool) -> f32 {
    if heavy {
        1.08
    } else {
        1.05
    }
}

/// Estimated width of one line of `text` at `px`.
pub(super) fn text_width(text: &str, px: f32, heavy: bool) -> f32 {
    text.chars().map(glyph_em).sum::<f32>() * px * width_margin(heavy)
}

/// Shortens `text` until it is estimated to fit `width` at `px`, ending in an ellipsis when
/// anything was cut.
pub(super) fn ellipsize_to_width(text: &str, width: f32, px: f32, heavy: bool) -> String {
    if text_width(text, px, heavy) <= width {
        return text.to_string();
    }
    // What is left for the text itself once the ellipsis has its place, in ems.
    let budget = width / (px * width_margin(heavy)) - glyph_em('…');
    let mut used = 0.0;
    let mut kept = 0;
    for (index, character) in text.char_indices() {
        used += glyph_em(character);
        if used > budget {
            break;
        }
        kept = index + character.len_utf8();
    }
    format!("{}…", text[..kept].trim_end())
}
/// "Artist — Album", or whichever of the two is known.
pub(super) fn artist_and_album(artist: &str, album: &str, separator: &str) -> String {
    match (artist.trim(), album.trim()) {
        ("", album) => album.to_string(),
        (artist, "") => artist.to_string(),
        (artist, album) => format!("{artist} {separator} {album}"),
    }
}

/// The animation clock for things that turn or pulse, or `None` when they should hold still.
pub(super) fn motion_phase(access: UiAccessSettings) -> Option<f32> {
    (!access.reduce_motion).then_some(access.phase)
}

/// One line of text that takes at most `width`, shortened with an ellipsis when it is too
/// long. The box is one line high and clipped, so even text the estimate lets through too
/// wide cannot push anything around: it loses its last word instead.
pub(super) fn single_line<'a>(
    content: &str,
    width: f32,
    px: f32,
    font: Font,
    color: Color,
) -> Element<'a, Message> {
    let heavy = matches!(
        font.weight,
        Weight::Semibold | Weight::Bold | Weight::ExtraBold | Weight::Black
    );
    container(
        text(ellipsize_to_width(content, width, px, heavy))
            .size(px)
            .font(font)
            .color(color),
    )
    .max_width(width)
    .height(Length::Fixed((px * LINE_HEIGHT).ceil()))
    .clip(true)
    .into()
}
/// How a capsule button presents itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum CapsuleLook {
    /// Filled with a colour: the main action of what is on screen.
    Primary(Color),
    /// A faint fill: everything else.
    Quiet,
}

/// A capsule button with a label and an optional glyph.
pub(super) struct Capsule<'a> {
    pub label: &'a str,
    pub glyph: Option<IconKind>,
    pub look: CapsuleLook,
    pub width: Length,
    pub height: f32,
}

impl<'a> Capsule<'a> {
    /// A quiet capsule as wide as its label and a finger high.
    pub(super) fn new(label: &'a str) -> Self {
        Self {
            label,
            glyph: None,
            look: CapsuleLook::Quiet,
            width: Length::Shrink,
            height: TOUCH_TARGET,
        }
    }

    /// Draws the capsule. Without `on_press` it is shown dimmed and does nothing.
    pub(super) fn view(
        self,
        on_press: Option<Message>,
        access: UiAccessSettings,
    ) -> Element<'a, Message> {
        let enabled = on_press.is_some();
        let foreground = match self.look {
            _ if !enabled => theme::TEXT_TERTIARY,
            CapsuleLook::Primary(fill) => readable_on(fill),
            CapsuleLook::Quiet => theme::TEXT_PRIMARY,
        };

        let mut content = row![].spacing(space::S).align_y(Alignment::Center);
        if let Some(glyph) = self.glyph {
            content = content.push(icon(glyph, 20.0, foreground));
        }
        content = content.push(
            text(self.label)
                .size(access.px(type_scale::BODY + 1.0))
                .font(theme::FONT_SEMIBOLD)
                .color(foreground),
        );

        let capsule = button(
            container(content)
                .center_x(self.width)
                .center_y(Length::Fill),
        )
        .width(self.width)
        .height(Length::Fixed(self.height))
        .padding([0.0, space::XL])
        .on_press_maybe(on_press);
        let capsule = match self.look {
            _ if !enabled => capsule.style(inert_capsule),
            CapsuleLook::Primary(fill) => capsule.style(theme::action_button(true, fill)),
            CapsuleLook::Quiet => capsule.style(theme::action_button(false, theme::SYSTEM_WHITE)),
        };
        pressable(capsule, enabled && !access.reduce_motion)
    }
}

/// Dark text on bright fills, white on the rest, the way `theme::action_button` chooses.
fn readable_on(fill: Color) -> Color {
    let luminance = 0.2126 * fill.r + 0.7152 * fill.g + 0.0722 * fill.b;
    if luminance > 0.48 {
        Color::from_rgb(0.05, 0.06, 0.09)
    } else {
        Color::WHITE
    }
}

/// A capsule that cannot be pressed: barely there, with dimmed text.
fn inert_capsule(_theme: &Theme, _status: button::Status) -> button::Style {
    button::Style {
        background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.04))),
        text_color: theme::TEXT_TERTIARY,
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.08),
            width: 1.0,
            radius: 999.0.into(),
        },
        ..button::Style::default()
    }
}

/// How a round glyph button presents itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RoundLook {
    /// White with a dark glyph: play and pause.
    Primary,
    /// A faint disc with a light glyph.
    Quiet,
    /// Red with a white glyph: something is switched off that is usually on.
    Alert,
}

/// A round button `diameter` across holding one glyph.
pub(super) fn round_button<'a>(
    glyph: IconKind,
    glyph_size: f32,
    diameter: f32,
    look: RoundLook,
    on_press: Message,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let foreground = match look {
        RoundLook::Primary => readable_on(theme::SYSTEM_WHITE),
        RoundLook::Quiet => theme::TEXT_PRIMARY,
        RoundLook::Alert => Color::WHITE,
    };
    let disc = button(container(icon(glyph, glyph_size, foreground)).center(Length::Fill))
        .width(Length::Fixed(diameter))
        .height(Length::Fixed(diameter))
        .padding(0)
        .on_press(on_press);
    let disc = match look {
        RoundLook::Primary => disc.style(theme::action_button(true, theme::SYSTEM_WHITE)),
        RoundLook::Quiet => disc.style(theme::circular_ghost_button),
        RoundLook::Alert => disc.style(theme::action_button(true, theme::SYSTEM_RED)),
    };
    pressable(disc, !access.reduce_motion)
}

/// The Done button that closes a sheet.
pub(super) fn done_button<'a>(access: UiAccessSettings) -> Element<'a, Message> {
    Capsule::new("Done").view(Some(Message::CloseModal), access)
}

/// The top row of a sheet: an optional leading element, a title over an optional subtitle
/// (each kept to one line of at most `text_width`), then `trailing` controls and Done.
pub(super) fn sheet_header<'a>(
    leading: Option<Element<'a, Message>>,
    title: &str,
    subtitle: Option<&str>,
    text_width: f32,
    trailing: Vec<Element<'a, Message>>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut titles = column![single_line(
        title,
        text_width,
        access.px(type_scale::TITLE - 4.0),
        theme::FONT_BOLD,
        theme::TEXT_PRIMARY,
    )]
    .spacing(2);
    if let Some(subtitle) = subtitle {
        titles = titles.push(single_line(
            subtitle,
            text_width,
            access.px(type_scale::BODY - 1.0),
            theme::FONT_REGULAR,
            theme::TEXT_SECONDARY,
        ));
    }

    let mut header = row![].spacing(space::L).align_y(Alignment::Center);
    if let Some(leading) = leading {
        header = header.push(leading);
    }
    header = header.push(titles).push(Space::with_width(Length::Fill));
    for control in trailing {
        header = header.push(control);
    }
    header.push(done_button(access)).into()
}

/// A spinner over a line saying what is being waited for, centred in the space it is given.
pub(super) fn waiting<'a>(
    label: String,
    detail: Option<&'a str>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let mut content = column![
        spinner(
            40.0,
            theme::TEXT_SECONDARY,
            motion_phase(access).unwrap_or(0.0)
        ),
        text(label)
            .size(access.px(type_scale::HEADLINE))
            .font(theme::FONT_SEMIBOLD)
            .color(theme::TEXT_PRIMARY)
            .align_x(Alignment::Center),
    ]
    .spacing(space::L)
    .align_x(Alignment::Center);
    if let Some(detail) = detail {
        content = content.push(
            text(detail)
                .size(access.px(type_scale::BODY))
                .color(theme::TEXT_SECONDARY)
                .align_x(Alignment::Center),
        );
    }
    container(content)
        .padding(space::XL)
        .center(Length::Fill)
        .into()
}

/// A sheet that only has something to say: a title row with Done over `content`.
pub(super) fn status_sheet<'a>(
    title: &str,
    content: Element<'a, Message>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let text_width = STATUS_SHEET_WIDTH - 2.0 * SHEET_PADDING - 160.0;
    let body = column![
        sheet_header(None, title, None, text_width, Vec::new(), access),
        content,
    ]
    .width(Length::Fill);
    modal_sheet_frame(body.into(), STATUS_SHEET_WIDTH, access, Message::CloseModal)
}

/// A square cover `size` across: the picture when there is one, otherwise a tile tinted
/// with `tint` holding `glyph`.
pub(super) fn cover_tile<'a>(
    art: Option<&image::Handle>,
    size: f32,
    tint: Color,
    glyph: IconKind,
    corner_radius: f32,
    high_contrast: bool,
) -> Element<'a, Message> {
    match art {
        Some(handle) => image(handle.clone())
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .content_fit(ContentFit::Cover)
            .into(),
        None => container(icon(
            glyph,
            size * 0.36,
            Color::from_rgba(1.0, 1.0, 1.0, 0.82),
        ))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .center(Length::Fixed(size))
        .style(placeholder_cover(tint, corner_radius, high_contrast))
        .into(),
    }
}

/// The tile shown where a cover would be: a soft diagonal wash of `tint`.
fn placeholder_cover(
    tint: Color,
    corner_radius: f32,
    high_contrast: bool,
) -> impl Fn(&Theme) -> container::Style {
    // Mixed towards the sheet's grey so no tint is too loud or too dark to see.
    let shade = move |strength: f32| {
        Color::from_rgb(
            0.10 + tint.r * strength,
            0.10 + tint.g * strength,
            0.11 + tint.b * strength,
        )
    };
    move |_theme: &Theme| container::Style {
        background: Some(if high_contrast {
            Background::Color(shade(0.38))
        } else {
            Background::Gradient(
                iced::gradient::Linear::new(Radians(std::f32::consts::PI * 0.75))
                    .add_stop(0.0, shade(0.62))
                    .add_stop(1.0, shade(0.24))
                    .into(),
            )
        }),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, if high_contrast { 0.36 } else { 0.10 }),
            width: 1.0,
            radius: corner_radius.into(),
        },
        ..container::Style::default()
    }
}

/// The Now Playing sheet in whichever state the speaker and Spotify are in.
pub fn view<'a>(
    snapshot: &'a HomeStateSnapshot,
    accounts: &'a AccountStore,
    album_art: Option<&'a image::Handle>,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let player = &snapshot.sonos;
    let state = player_state(snapshot, accounts);
    match state {
        PlayerState::NotSetUp => status_sheet("Now Playing", not_set_up(access), access),
        PlayerState::Connecting => status_sheet("Now Playing", connecting(player, access), access),
        PlayerState::Unreachable { app, reason } => {
            status_sheet("Now Playing", unreachable(app, reason, access), access)
        }
        PlayerState::NoActiveDevice => {
            status_sheet("Now Playing", no_active_device(access), access)
        }
        PlayerState::Idle | PlayerState::Tv | PlayerState::Track => modal_sheet_frame(
            player_sheet(
                player,
                state,
                album_art,
                snapshot.spotify.authenticated,
                access,
            ),
            SHEET_WIDTH,
            access,
            Message::CloseModal,
        ),
    }
}

/// Nothing to play music with has been connected: says so and leads to Settings.
fn not_set_up<'a>(access: UiAccessSettings) -> Element<'a, Message> {
    empty_state(
        IconKind::HomePod,
        theme::TEXT_SECONDARY,
        "No Speaker Yet",
        "Connect a Sonos speaker or a Spotify account in Settings to see what is playing \
         and control it from here.",
        Some((
            "Open Sonos Settings",
            Message::OpenAppSettings(IntegrationApp::Sonos),
        )),
        access,
    )
}

/// The speaker or Spotify has been set up and has not answered yet: a spinner.
fn connecting<'a>(player: &SonosState, access: UiAccessSettings) -> Element<'a, Message> {
    let label = if player.speaker_name.is_empty() {
        "Connecting…".to_string()
    } else {
        format!("Connecting to {}…", ellipsize(&player.speaker_name, 32))
    };
    container(waiting(label, None, access))
        .width(Length::Fill)
        .height(Length::Fixed(280.0))
        .into()
}

/// The speaker or Spotify is set up but does not answer: the reason, and a way to Settings.
fn unreachable<'a>(
    app: IntegrationApp,
    reason: &'a str,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let (title, label) = if app == IntegrationApp::Sonos {
        ("Speaker Not Reachable", "Open Sonos Settings")
    } else {
        ("Spotify Not Reachable", "Open Spotify Settings")
    };
    empty_state(
        IconKind::Alert,
        theme::SYSTEM_ORANGE,
        title,
        reason,
        Some((label, Message::OpenAppSettings(app))),
        access,
    )
}

/// Spotify is signed in and nothing is open on any of its devices.
fn no_active_device<'a>(access: UiAccessSettings) -> Element<'a, Message> {
    empty_state(
        IconKind::MusicNote,
        SPOTIFY_GREEN,
        "Nothing Playing",
        "No Spotify device is active. Open Spotify on a phone, computer or speaker and what \
         it plays shows up here.",
        Some(("Browse Spotify", Message::OpenSpotifyDrawer)),
        access,
    )
}

/// The sheet for a speaker that answers: its name, the cover or a stand-in beside what is
/// playing, and the controls that mean something in `state`.
fn player_sheet<'a>(
    player: &'a SonosState,
    state: PlayerState<'a>,
    album_art: Option<&'a image::Handle>,
    can_browse: bool,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let speaker = if player.speaker_name.is_empty() {
        "Speaker"
    } else {
        &player.speaker_name
    };
    // An idle speaker has no source worth naming.
    let source = (state != PlayerState::Idle).then(|| player.source.label());
    // When nothing is playing, browsing is the main action and sits in the middle instead.
    let trailing = if can_browse && state != PlayerState::Idle {
        vec![browse_spotify_button(CapsuleLook::Quiet, access)]
    } else {
        Vec::new()
    };
    let header = sheet_header(
        Some(icon_badge(
            IconKind::HomePod,
            48.0,
            24.0,
            Color::WHITE,
            theme::SURFACE_RAISED,
        )),
        speaker,
        source,
        420.0,
        trailing,
        access,
    );

    let tint = Color::from_rgb(
        player.palette[0][0],
        player.palette[0][1],
        player.palette[0][2],
    );
    let (art, glyph) = match state {
        PlayerState::Track => (album_art, IconKind::MusicNote),
        PlayerState::Tv => (None, IconKind::Tv),
        _ => (None, IconKind::MusicNote),
    };
    let cover = cover_tile(
        art,
        COVER_SIZE,
        tint,
        glyph,
        radius::CARD,
        access.high_contrast,
    );

    let details = match state {
        PlayerState::Track => track_details(player, access),
        PlayerState::Tv => tv_details(player, access),
        _ => idle_details(player, speaker, can_browse, access),
    };

    column![
        header,
        row![
            cover,
            container(details)
                .width(Length::Fixed(DETAILS_WIDTH))
                .height(Length::Fixed(COVER_SIZE)),
        ]
        .spacing(COLUMN_GAP),
    ]
    .spacing(space::XL)
    .width(Length::Fill)
    .into()
}

/// The button that opens the Spotify browser.
fn browse_spotify_button<'a>(look: CapsuleLook, access: UiAccessSettings) -> Element<'a, Message> {
    Capsule {
        glyph: Some(IconKind::SpotifyWaves),
        look,
        ..Capsule::new("Browse Spotify")
    }
    .view(Some(Message::OpenSpotifyDrawer), access)
}

/// A large title over a line of secondary text, each kept to one line.
fn headline<'a>(title: &str, subtitle: &str, access: UiAccessSettings) -> Element<'a, Message> {
    column![
        single_line(
            title,
            DETAILS_WIDTH,
            access.px(type_scale::TITLE + 2.0),
            theme::FONT_BOLD,
            theme::TEXT_PRIMARY,
        ),
        single_line(
            subtitle,
            DETAILS_WIDTH,
            access.px(type_scale::HEADLINE - 2.0),
            theme::FONT_REGULAR,
            theme::TEXT_SECONDARY,
        ),
    ]
    .spacing(space::XS)
    .into()
}

/// Beside the cover while a track plays or is paused: title, artist and album, the scrubber
/// when the length is known, transport buttons and volume.
fn track_details<'a>(player: &'a SonosState, access: UiAccessSettings) -> Element<'a, Message> {
    let mut details = column![
        headline(
            &player.track_title,
            &artist_and_album(&player.artist, &player.album, "—"),
            access,
        ),
        Space::with_height(Length::Fill),
    ];
    if player.duration_secs > 0 {
        details = details
            .push(scrubber(player, access))
            .push(Space::with_height(Length::Fill));
    }
    details
        .push(transport_buttons(player.transport, access))
        .push(Space::with_height(Length::Fill))
        .push(volume_row(player, access))
        .into()
}

/// Beside the cover while the speaker is on its TV input: no track, no transport, only volume.
fn tv_details<'a>(player: &'a SonosState, access: UiAccessSettings) -> Element<'a, Message> {
    column![
        headline("TV", "The speaker is on its TV input.", access),
        Space::with_height(Length::Fill),
        volume_row(player, access),
    ]
    .into()
}

/// Beside the cover while nothing plays: says so, offers Spotify when it is signed in, and
/// keeps the volume within reach.
fn idle_details<'a>(
    player: &'a SonosState,
    speaker: &str,
    can_browse: bool,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let hint = if can_browse {
        format!("Choose something to play on {}.", ellipsize(speaker, 28))
    } else {
        "Music started from another app shows up here.".to_string()
    };
    let mut details = column![
        headline("Nothing Playing", &hint, access),
        Space::with_height(Length::Fill),
    ];
    if can_browse {
        details = details
            .push(browse_spotify_button(
                CapsuleLook::Primary(SPOTIFY_GREEN),
                access,
            ))
            .push(Space::with_height(Length::Fill));
    }
    details.push(volume_row(player, access)).into()
}

/// The position in the track: a bar to drag, with time played and time left underneath.
fn scrubber<'a>(player: &'a SonosState, access: UiAccessSettings) -> Element<'a, Message> {
    let position = player.position_secs.min(player.duration_secs);
    let time = |label: String| {
        text(label)
            .size(access.px(type_scale::CAPTION))
            .color(theme::TEXT_TERTIARY)
    };
    column![
        canvas(PillSlider::scrubber(
            position as f32,
            0.0,
            player.duration_secs as f32,
            theme::SYSTEM_WHITE,
            |secs| Message::SeekSonos(secs.round() as u32),
        ))
        .width(Length::Fill)
        .height(Length::Fixed(36.0)),
        row![
            time(format_clock(position)),
            Space::with_width(Length::Fill),
            time(format!(
                "−{}",
                format_clock(player.duration_secs - position)
            )),
        ],
    ]
    .into()
}

/// Previous, play or pause, and next, with play the largest thing on the sheet.
fn transport_buttons<'a>(
    transport: TransportState,
    access: UiAccessSettings,
) -> Element<'a, Message> {
    let play_or_pause = if transport == TransportState::Playing {
        IconKind::Pause
    } else {
        IconKind::Play
    };
    let skip = |glyph, action| {
        round_button(
            glyph,
            26.0,
            64.0,
            RoundLook::Quiet,
            Message::SonosTransport(action),
            access,
        )
    };
    container(
        row![
            skip(IconKind::SkipBack, TransportAction::Previous),
            round_button(
                play_or_pause,
                38.0,
                88.0,
                RoundLook::Primary,
                Message::SonosTransport(TransportAction::TogglePlayPause),
                access,
            ),
            skip(IconKind::SkipForward, TransportAction::Next),
        ]
        .spacing(space::XXL)
        .align_y(Alignment::Center),
    )
    .center_x(Length::Fill)
    .into()
}

/// The speaker's volume: a mute toggle, the slider, a loud-speaker glyph and the level.
fn volume_row<'a>(player: &'a SonosState, access: UiAccessSettings) -> Element<'a, Message> {
    let (mute_glyph, mute_look) = if player.muted {
        (IconKind::SpeakerMute, RoundLook::Alert)
    } else {
        (IconKind::SpeakerLow, RoundLook::Quiet)
    };
    let level = if player.muted {
        "Muted".to_string()
    } else {
        format!("{}%", player.volume)
    };
    row![
        round_button(
            mute_glyph,
            24.0,
            TOUCH_TARGET,
            mute_look,
            Message::ToggleSonosMute(!player.muted),
            access,
        ),
        canvas(
            PillSlider::horizontal(
                player.volume as f32,
                0.0,
                100.0,
                theme::SYSTEM_WHITE,
                |volume| Message::SetSonosVolume(volume.round() as u8),
            )
            .muted(player.muted),
        )
        .width(Length::Fill)
        .height(Length::Fixed(TOUCH_TARGET)),
        icon(IconKind::SpeakerWave, 26.0, theme::TEXT_SECONDARY),
        text(level)
            .size(access.px(type_scale::BODY))
            .font(theme::FONT_SEMIBOLD)
            .color(theme::TEXT_SECONDARY)
            .width(Length::Fixed(64.0))
            .align_x(Alignment::End),
    ]
    .spacing(space::L)
    .align_y(Alignment::Center)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speaker(online: bool) -> SonosState {
        SonosState {
            speaker_name: "Living Room".into(),
            online,
            ..SonosState::idle()
        }
    }

    fn playing() -> SonosState {
        SonosState {
            track_title: "Midnight City".into(),
            source: AudioSourceKind::Spotify,
            transport: TransportState::Playing,
            ..speaker(true)
        }
    }

    #[test]
    fn nothing_connected_is_not_set_up_whatever_else_is_true() {
        assert_eq!(
            player_state_from(false, false, None, None, &playing()),
            PlayerState::NotSetUp
        );
    }

    #[test]
    fn an_answering_speaker_shows_what_it_is_doing() {
        let online = LinkStatus::Online;
        let state =
            |player: &SonosState| player_state_from(true, false, Some(&online), None, player);

        assert_eq!(state(&playing()), PlayerState::Track);
        assert_eq!(state(&speaker(true)), PlayerState::Idle);

        let tv = SonosState {
            source: AudioSourceKind::TvArc,
            ..speaker(true)
        };
        assert_eq!(state(&tv), PlayerState::Tv);

        // A title wins over the TV input: something with a name is playing.
        let named = SonosState {
            source: AudioSourceKind::TvArc,
            ..playing()
        };
        assert_eq!(state(&named), PlayerState::Track);
    }

    #[test]
    fn a_silent_speaker_is_connecting_or_unreachable() {
        let offline = LinkStatus::Offline("The speaker did not answer.".into());
        assert_eq!(
            player_state_from(
                true,
                true,
                Some(&offline),
                Some(&LinkStatus::Online),
                &speaker(false)
            ),
            PlayerState::Unreachable {
                app: IntegrationApp::Sonos,
                reason: "The speaker did not answer.",
            }
        );
        for link in [
            None,
            Some(&LinkStatus::Connecting),
            Some(&LinkStatus::NotSetUp),
        ] {
            assert_eq!(
                player_state_from(true, false, link, None, &speaker(false)),
                PlayerState::Connecting
            );
        }
        assert!(matches!(
            player_state_from(
                true,
                false,
                Some(&LinkStatus::Online),
                None,
                &speaker(false)
            ),
            PlayerState::Unreachable {
                app: IntegrationApp::Sonos,
                ..
            }
        ));
    }

    #[test]
    fn spotify_alone_follows_spotifys_own_player() {
        let idle = SonosState::idle();
        assert_eq!(
            player_state_from(false, true, None, Some(&LinkStatus::Online), &idle),
            PlayerState::NoActiveDevice
        );
        assert_eq!(
            player_state_from(false, true, None, Some(&LinkStatus::Connecting), &idle),
            PlayerState::Connecting
        );
        let offline = LinkStatus::Offline("Spotify could not be reached.".into());
        assert_eq!(
            player_state_from(false, true, None, Some(&offline), &idle),
            PlayerState::Unreachable {
                app: IntegrationApp::Spotify,
                reason: "Spotify could not be reached.",
            }
        );
        assert_eq!(
            player_state_from(false, true, None, Some(&LinkStatus::Online), &playing()),
            PlayerState::Track
        );
    }

    #[test]
    fn clock_text() {
        assert_eq!(format_clock(0), "0:00");
        assert_eq!(format_clock(74), "1:14");
        assert_eq!(format_clock(600), "10:00");
        assert_eq!(format_clock(3599), "59:59");
        assert_eq!(format_clock(3600), "1:00:00");
        assert_eq!(format_clock(3725), "1:02:05");
    }

    #[test]
    fn long_text_is_cut_with_an_ellipsis() {
        assert_eq!(ellipsize("Breathe", 7), "Breathe");
        assert_eq!(ellipsize("Breathe", 20), "Breathe");
        assert_eq!(
            ellipsize("Everything In Its Right Place", 12),
            "Everything…"
        );
        assert_eq!(ellipsize("Midnight City", 9), "Midnight…");
        // Counted in characters, not bytes.
        assert_eq!(ellipsize("Göransson é", 8), "Göranss…");
        assert_eq!(ellipsize("abc", 1), "…");
        assert_eq!(ellipsize("abc", 0), "…");
    }

    #[test]
    fn width_estimates_follow_the_text() {
        let narrow = text_width("illicit", 20.0, false);
        let wide = text_width("WWWWWWW", 20.0, false);
        assert!(wide > narrow * 2.5, "{narrow} {wide}");
        assert!(text_width("Midnight", 20.0, true) > text_width("Midnight", 20.0, false));
        assert_eq!(text_width("", 20.0, false), 0.0);
        // Measured on screen: this line is 536 pixels wide at 21 pixels, regular weight.
        let measured = text_width(
            "Radiohead and the London Contemporary Orchestra…",
            21.0,
            false,
        );
        assert!((536.0..600.0).contains(&measured), "{measured}");
    }

    #[test]
    fn text_is_cut_to_the_width_it_is_given() {
        let title = "Everything In Its Right Place (Live at the Wiltern Theatre)";
        assert_eq!(ellipsize_to_width("Breathe", 400.0, 20.0, true), "Breathe");
        for width in [60.0, 150.0, 300.0, 576.0] {
            let cut = ellipsize_to_width(title, width, 28.0, true);
            assert!(cut.ends_with('…'), "{cut}");
            assert!(text_width(&cut, 28.0, true) <= width, "{cut}");
            assert!(title.starts_with(cut.trim_end_matches('…')), "{cut}");
        }
        // More room keeps more of the text; no room at all leaves only the ellipsis.
        let short = ellipsize_to_width(title, 150.0, 28.0, true);
        let long = ellipsize_to_width(title, 576.0, 28.0, true);
        assert!(long.chars().count() > short.chars().count());
        assert_eq!(ellipsize_to_width(title, 0.0, 28.0, true), "…");
        // Wide letters are cut sooner than narrow ones.
        let wide = ellipsize_to_width("WWWWWWWWWWWWWWWWWWWW", 200.0, 20.0, false);
        let narrow = ellipsize_to_width("iiiiiiiiiiiiiiiiiiii", 200.0, 20.0, false);
        assert!(wide.chars().count() < narrow.chars().count());
    }
    #[test]
    fn artist_and_album_skip_what_is_unknown() {
        assert_eq!(artist_and_album("M83", "Hurry Up", "—"), "M83 — Hurry Up");
        assert_eq!(artist_and_album("M83", "", "—"), "M83");
        assert_eq!(artist_and_album(" ", "Hurry Up", "·"), "Hurry Up");
        assert_eq!(artist_and_album("", "", "·"), "");
    }

    #[test]
    fn reduce_motion_stops_the_clock() {
        let moving = UiAccessSettings {
            phase: 3.5,
            ..UiAccessSettings::default()
        };
        assert_eq!(motion_phase(moving), Some(3.5));
        let still = UiAccessSettings {
            reduce_motion: true,
            ..moving
        };
        assert_eq!(motion_phase(still), None);
    }
}
