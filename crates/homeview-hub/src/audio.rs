//! Sonos speaker and Spotify account.
//!
//! When a Sonos speaker is set up it is the source of truth for what is playing and how loud.
//! Without one, Spotify's own player state is shown and controlled instead.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use homeview_audio::sonos::{self, SonosLocalClient, SonosNowPlaying};
use homeview_audio::spotify::{
    SpotifyClient, SpotifyEndpoints, SpotifyPlayback, SpotifyProfile, SpotifyTokens,
};
use homeview_core::accounts::IntegrationApp;
use homeview_core::events::HomeEvent;
use homeview_core::models::{
    AudioSourceKind, RgbaFrame, SonosState, SpotifyCatalog, SpotifyPlaylist, SpotifyTrack,
    TransportAction, TransportState, NEUTRAL_PALETTE,
};
use homeview_core::secrets::OAuthTokens;
use homeview_core::setup::LinkStatus;
use homeview_i18n::{tr, trf};
use tokio::sync::Semaphore;

use crate::{plain, Hub, HubMsg};

const SONOS_POLL_SECS: u64 = 2;
const SPOTIFY_PLAYER_POLL_SECS: u64 = 3;
/// The playlists and recent tracks are read again this often.
const LIBRARY_REFRESH_SECS: u64 = 600;
/// What the speaker reports for volume is ignored this long after the slider moved.
const VOLUME_SETTLE: Duration = Duration::from_secs(2);
const TRANSPORT_SETTLE: Duration = Duration::from_millis(1500);
/// Typing must pause this long before a search is sent.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(350);
const NOW_PLAYING_COVER_PX: u32 = 360;
const LIST_COVER_PX: u32 = 128;
const MAX_CACHED_COVERS: usize = 240;

pub(crate) struct SonosPoll {
    now: SonosNowPlaying,
    volume: u8,
    muted: bool,
}

pub(crate) struct SpotifyLibrary {
    profile: SpotifyProfile,
    playlists: Vec<SpotifyPlaylist>,
    tracks: Vec<SpotifyTrack>,
}

pub(crate) enum AudioCommandKind {
    Mute,
    Seek,
    Play,
    Pause,
    Next,
    Previous,
}

impl AudioCommandKind {
    fn failure_title(self) -> &'static str {
        match self {
            Self::Mute => tr("Mute did not work"),
            Self::Seek => tr("Seek did not work"),
            Self::Play => tr("Play did not work"),
            Self::Pause => tr("Pause did not work"),
            Self::Next => tr("Next did not work"),
            Self::Previous => tr("Previous did not work"),
        }
    }
}

pub(crate) enum AudioMsg {
    SonosPolled(Result<SonosPoll, String>),
    /// The cover for what is playing arrived (or could not be loaded).
    NowPlayingCover {
        url: String,
        frame: Option<RgbaFrame>,
    },
    VolumeSent(Result<(), String>),
    /// A play, pause, skip, seek or mute finished.
    CommandDone {
        what: AudioCommandKind,
        result: Result<(), String>,
    },
    SpotifyLoaded {
        generation: u64,
        result: Result<SpotifyLibrary, String>,
    },
    ListCover {
        url: String,
        frame: RgbaFrame,
    },
    SpotifySearched {
        generation: u64,
        query: String,
        result: Result<Vec<SpotifyTrack>, String>,
    },
    SpotifyPlayerPolled(Result<Option<SpotifyPlayback>, String>),
}

/// A Spotify sign-in that has been started on the phone and not finished yet.
pub(crate) struct PendingLogin {
    pub(crate) client_id: String,
    pub(crate) verifier: String,
    pub(crate) state: String,
    pub(crate) authorize_url: String,
}

pub(crate) struct Audio {
    pub(crate) sonos: Option<Arc<SonosLocalClient>>,
    sonos_poll_running: bool,
    pending_volume: Option<u8>,
    volume_in_flight: bool,
    volume_settle_until: Option<Instant>,
    /// The cover address of the track on screen, to notice when it changes.
    cover_url: Option<String>,

    pub(crate) spotify: Option<Arc<SpotifyClient>>,
    pub(crate) login: Option<PendingLogin>,
    library_loading: bool,
    player_poll_running: bool,
    /// Counts searches. Shared with the waiting search jobs so a superseded one can give up
    /// before it asks Spotify.
    search_generation: Arc<AtomicU64>,
    /// Counts sign-ins, so a library that was being read for an earlier one is not shown.
    spotify_generation: u64,
    /// What the speaker reports for play and pause is ignored until this moment.
    transport_settle_until: Option<Instant>,
    /// Small covers by address, shared between playlists, recent tracks and search results.
    covers: HashMap<String, RgbaFrame>,
    cover_slots: Arc<Semaphore>,
    /// Covers arrived since the catalogue was last published.
    catalog_dirty: bool,
    /// Ask the speaker again at this moment, shortly after a command.
    recheck_at: Option<Instant>,
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            sonos: None,
            sonos_poll_running: false,
            pending_volume: None,
            volume_in_flight: false,
            volume_settle_until: None,
            cover_url: None,
            spotify: None,
            login: None,
            library_loading: false,
            player_poll_running: false,
            search_generation: Arc::new(AtomicU64::new(0)),
            spotify_generation: 0,
            transport_settle_until: None,
            covers: HashMap::new(),
            cover_slots: Arc::new(Semaphore::new(4)),
            catalog_dirty: false,
            recheck_at: None,
        }
    }
}

pub(crate) fn to_stored(tokens: &SpotifyTokens) -> OAuthTokens {
    OAuthTokens {
        access_token: tokens.access_token.clone(),
        refresh_token: tokens.refresh_token.clone(),
        expires_at_unix: tokens.expires_at_unix,
    }
}

fn from_stored(tokens: &OAuthTokens) -> SpotifyTokens {
    SpotifyTokens {
        access_token: tokens.access_token.clone(),
        refresh_token: tokens.refresh_token.clone(),
        expires_at_unix: tokens.expires_at_unix,
    }
}

impl Hub {
    pub(crate) fn spotify_endpoints(&self) -> SpotifyEndpoints {
        SpotifyEndpoints {
            accounts: self.endpoints.spotify_accounts_url.clone(),
            api: self.endpoints.spotify_api_url.clone(),
        }
    }

    // ---- Sonos ---------------------------------------------------------------------------

    pub(crate) fn start_sonos(&mut self) {
        let Some(account) = self.account(IntegrationApp::Sonos) else {
            return;
        };
        let client = match &self.endpoints.sonos_base_url {
            Some(base) => SonosLocalClient::with_base_url(base.clone()),
            None => SonosLocalClient::new(account.account_id.clone()),
        };
        self.audio.sonos = Some(Arc::new(client));
        self.state.sonos = SonosState {
            speaker_name: account.display_name.clone(),
            ..SonosState::idle()
        };
        self.state.spotify.target_speaker = account.display_name;
        self.set_link(IntegrationApp::Sonos, LinkStatus::Connecting);
        self.publish_sonos();
        self.publish_spotify();
        self.poll_sonos();
    }

    pub(crate) fn stop_sonos(&mut self) {
        self.audio.sonos = None;
        self.audio.cover_url = None;
        self.audio.pending_volume = None;
        self.state.sonos = SonosState::idle();
        self.state.spotify.target_speaker.clear();
        self.publish_sonos();
        self.publish_spotify();
    }

    fn poll_sonos(&mut self) {
        let Some(sonos) = self.audio.sonos.clone() else {
            return;
        };
        if self.audio.sonos_poll_running {
            return;
        }
        self.audio.sonos_poll_running = true;
        self.spawn_job(async move {
            let poll = async {
                let now = sonos.now_playing().await?;
                let volume = sonos.get_volume().await?;
                let muted = sonos.get_mute().await?;
                anyhow::Ok(SonosPoll { now, volume, muted })
            };
            HubMsg::Audio(AudioMsg::SonosPolled(poll.await.map_err(|e| plain(&e))))
        });
    }

    fn apply_sonos_poll(&mut self, poll: SonosPoll) {
        let settling = self
            .audio
            .volume_settle_until
            .is_some_and(|until| until > Instant::now());
        let transport_settling = self
            .audio
            .transport_settle_until
            .is_some_and(|until| until > Instant::now());
        let before = self.state.sonos.clone();
        let player = &mut self.state.sonos;
        player.online = true;
        if !transport_settling {
            player.transport = poll.now.transport;
        }
        player.source = poll.now.source;
        player.track_title = poll.now.title;
        player.artist = poll.now.artist;
        player.album = poll.now.album;
        player.position_secs = poll.now.position_secs;
        player.duration_secs = poll.now.duration_secs;
        if !settling {
            player.volume = poll.volume;
            player.muted = poll.muted;
        }
        self.set_now_playing_cover(poll.now.art_url);
        self.set_link(IntegrationApp::Sonos, LinkStatus::Online);
        if self.state.sonos != before {
            self.publish_sonos();
        }
    }

    /// Starts loading the cover when the track's cover address changes.
    fn set_now_playing_cover(&mut self, url: Option<String>) {
        if url == self.audio.cover_url {
            return;
        }
        self.audio.cover_url = url.clone();
        match url {
            Some(url) => {
                self.spawn_job(async move {
                    let frame = sonos::fetch_cover(&url, NOW_PLAYING_COVER_PX).await.ok();
                    HubMsg::Audio(AudioMsg::NowPlayingCover { url, frame })
                });
            }
            None => {
                self.state.sonos.album_art = None;
                self.state.sonos.palette = NEUTRAL_PALETTE;
            }
        }
    }

    // ---- Commands from the screens -------------------------------------------------------

    pub(crate) fn set_volume(&mut self, volume: u8) {
        if !self.state.sonos.online {
            return;
        }
        let volume = volume.min(100);
        self.state.sonos.volume = volume;
        if volume > 0 {
            self.state.sonos.muted = false;
        }
        self.audio.pending_volume = Some(volume);
        self.audio.volume_settle_until = Some(Instant::now() + VOLUME_SETTLE);
        self.publish_sonos();
    }

    pub(crate) fn flush_audio(&mut self) {
        if let Some(at) = self.audio.recheck_at {
            if at <= Instant::now() {
                self.audio.recheck_at = None;
                self.poll_sonos();
                self.poll_spotify_player();
            }
        }
        if self.audio.catalog_dirty {
            self.audio.catalog_dirty = false;
            self.publish_spotify();
        }
        if self.audio.volume_in_flight {
            return;
        }
        let Some(volume) = self.audio.pending_volume.take() else {
            return;
        };
        if let Some(sonos) = self.audio.sonos.clone() {
            self.audio.volume_in_flight = true;
            self.spawn_job(async move {
                let result = sonos.set_volume(volume).await.map_err(|e| plain(&e));
                HubMsg::Audio(AudioMsg::VolumeSent(result))
            });
        } else if let Some(spotify) = self.audio.spotify.clone() {
            self.audio.volume_in_flight = true;
            self.spawn_job(async move {
                let result = spotify.set_volume(volume).await.map_err(|e| plain(&e));
                HubMsg::Audio(AudioMsg::VolumeSent(result))
            });
        }
    }

    pub(crate) fn set_mute(&mut self, muted: bool) {
        let Some(sonos) = self.audio.sonos.clone() else {
            return;
        };
        self.state.sonos.muted = muted;
        self.audio.volume_settle_until = Some(Instant::now() + VOLUME_SETTLE);
        self.publish_sonos();
        self.spawn_job(async move {
            let result = sonos.set_mute(muted).await.map_err(|e| plain(&e));
            HubMsg::Audio(AudioMsg::CommandDone {
                what: AudioCommandKind::Mute,
                result,
            })
        });
    }

    pub(crate) fn seek(&mut self, position_secs: u32) {
        let position_secs = position_secs.min(self.state.sonos.duration_secs);
        self.state.sonos.position_secs = position_secs;
        self.publish_sonos();
        if let Some(sonos) = self.audio.sonos.clone() {
            self.spawn_job(async move {
                let result = sonos.seek(position_secs).await.map_err(|e| plain(&e));
                HubMsg::Audio(AudioMsg::CommandDone {
                    what: AudioCommandKind::Seek,
                    result,
                })
            });
        } else if let Some(spotify) = self.audio.spotify.clone() {
            self.spawn_job(async move {
                let result = spotify.seek(position_secs).await.map_err(|e| plain(&e));
                HubMsg::Audio(AudioMsg::CommandDone {
                    what: AudioCommandKind::Seek,
                    result,
                })
            });
        }
    }

    pub(crate) fn transport(&mut self, action: TransportAction) {
        let playing = self.state.sonos.transport == TransportState::Playing;
        // Settle "toggle" into what it means right now.
        let action = match action {
            TransportAction::TogglePlayPause if playing => TransportAction::Pause,
            TransportAction::TogglePlayPause => TransportAction::Play,
            other => other,
        };
        let what = match action {
            TransportAction::Play => AudioCommandKind::Play,
            TransportAction::Pause => AudioCommandKind::Pause,
            TransportAction::Next => AudioCommandKind::Next,
            TransportAction::Previous => AudioCommandKind::Previous,
            TransportAction::TogglePlayPause => unreachable!("resolved above"),
        };

        if let Some(sonos) = self.audio.sonos.clone() {
            self.spawn_job(async move {
                let result = match action {
                    TransportAction::Play => sonos.play().await,
                    TransportAction::Pause => sonos.pause().await,
                    TransportAction::Next => sonos.next().await,
                    _ => sonos.previous().await,
                };
                HubMsg::Audio(AudioMsg::CommandDone {
                    what,
                    result: result.map_err(|e| plain(&e)),
                })
            });
        } else if let Some(spotify) = self.audio.spotify.clone() {
            self.spawn_job(async move {
                let result = match action {
                    TransportAction::Play => spotify.resume(None).await,
                    TransportAction::Pause => spotify.pause().await,
                    TransportAction::Next => spotify.next().await,
                    _ => spotify.previous().await,
                };
                HubMsg::Audio(AudioMsg::CommandDone {
                    what,
                    result: result.map_err(|e| plain(&e)),
                })
            });
        } else {
            return;
        }

        // Show play and pause at once. An answer the speaker gave just before the command
        // must not flip it back, so its reports are ignored for a moment.
        self.audio.transport_settle_until = Some(Instant::now() + TRANSPORT_SETTLE);
        match action {
            TransportAction::Play => self.state.sonos.transport = TransportState::Playing,
            TransportAction::Pause => self.state.sonos.transport = TransportState::Paused,
            _ => {}
        }
        self.publish_sonos();
    }

    // ---- Spotify -------------------------------------------------------------------------

    pub(crate) fn start_spotify(&mut self) {
        if self.account(IntegrationApp::Spotify).is_none() {
            return;
        }
        let (Some(client_id), Some(tokens)) = (
            self.secrets.spotify_client_id.clone(),
            self.secrets.spotify_tokens.clone(),
        ) else {
            self.set_link(
                IntegrationApp::Spotify,
                LinkStatus::Offline(tr("The Spotify sign-in is missing. Sign in again.").into()),
            );
            return;
        };
        let client = SpotifyClient::with_endpoints(
            client_id,
            from_stored(&tokens),
            self.spotify_endpoints(),
        );
        self.audio.spotify = Some(Arc::new(client));
        self.set_link(IntegrationApp::Spotify, LinkStatus::Connecting);
        self.load_spotify_library();
    }

    pub(crate) fn stop_spotify(&mut self) {
        self.audio.spotify = None;
        self.audio.spotify_generation += 1;
        self.audio.library_loading = false;
        self.audio.login = None;
        self.audio.covers.clear();
        self.state.spotify = SpotifyCatalog {
            target_speaker: self.state.spotify.target_speaker.clone(),
            ..SpotifyCatalog::signed_out()
        };
        self.publish_spotify();
        if self.audio.sonos.is_none() {
            self.state.sonos = SonosState::idle();
            self.audio.cover_url = None;
            self.publish_sonos();
        }
    }

    pub(crate) fn load_spotify_library(&mut self) {
        let Some(spotify) = self.audio.spotify.clone() else {
            return;
        };
        if self.audio.library_loading {
            return;
        }
        self.audio.library_loading = true;
        let generation = self.audio.spotify_generation;
        self.spawn_job(async move {
            let load = async {
                let profile = spotify.profile().await?;
                let playlists = spotify.playlists(40).await?;
                // Recent tracks are a convenience; an account with no history is still fine.
                let tracks = spotify.recent_tracks(30).await.unwrap_or_default();
                anyhow::Ok(SpotifyLibrary {
                    profile,
                    playlists,
                    tracks,
                })
            };
            HubMsg::Audio(AudioMsg::SpotifyLoaded {
                generation,
                result: load.await.map_err(|e| plain(&e)),
            })
        });
    }

    /// Saves the Spotify tokens again when the client has renewed them.
    fn keep_spotify_tokens(&mut self) {
        let Some(spotify) = &self.audio.spotify else {
            return;
        };
        let current = to_stored(&spotify.tokens());
        if self.secrets.spotify_tokens.as_ref() != Some(&current) {
            self.secrets.spotify_tokens = Some(current);
            self.save_secrets();
        }
    }

    pub(crate) fn play_playlist(&mut self, playlist_id: &str) {
        let uri = self
            .state
            .spotify
            .playlists
            .iter()
            .find(|p| p.id == playlist_id)
            .map(|p| p.uri.clone());
        self.play_spotify_uri(uri);
    }

    pub(crate) fn play_track(&mut self, track_id: &str) {
        let catalog = &self.state.spotify;
        let uri = catalog
            .tracks
            .iter()
            .chain(catalog.search_results.iter())
            .find(|t| t.id == track_id)
            .map(|t| t.uri.clone());
        self.play_spotify_uri(uri);
    }

    fn play_spotify_uri(&mut self, uri: Option<String>) {
        let (Some(uri), Some(spotify)) = (uri, self.audio.spotify.clone()) else {
            return;
        };
        let speaker = self.state.sonos.speaker_name.clone();
        self.spawn_job(async move {
            let play = async {
                let devices = spotify.devices().await?;
                let wanted = speaker.trim().to_lowercase();
                let device = devices
                    .iter()
                    .find(|d| !wanted.is_empty() && d.name.trim().to_lowercase() == wanted)
                    .or_else(|| devices.iter().find(|d| d.is_active))
                    .or(if devices.len() == 1 {
                        devices.first()
                    } else {
                        None
                    });
                let Some(device) = device else {
                    anyhow::bail!(
                        "{}",
                        tr("Spotify cannot see a speaker to play on. Start any song on the speaker from the Spotify app once, then try again.")
                    );
                };
                spotify.play_uri(&device.id, &uri).await
            };
            HubMsg::Audio(AudioMsg::CommandDone {
                what: AudioCommandKind::Play,
                result: play.await.map_err(|e| plain(&e)),
            })
        });
    }

    pub(crate) fn search_spotify(&mut self, query: String) {
        let query = query.trim().to_string();
        let generation = self.audio.search_generation.fetch_add(1, Ordering::SeqCst) + 1;
        if query.is_empty() || self.audio.spotify.is_none() {
            self.state.spotify.search_query.clear();
            self.state.spotify.search_results.clear();
            self.state.spotify.searching = false;
            self.publish_spotify();
            return;
        }
        if !self.state.spotify.searching {
            self.state.spotify.searching = true;
            self.publish_spotify();
        }
        let Some(spotify) = self.audio.spotify.clone() else {
            return;
        };
        let latest = Arc::clone(&self.audio.search_generation);
        self.spawn_job(async move {
            tokio::time::sleep(SEARCH_DEBOUNCE).await;
            // A newer keystroke has bumped the count: leave Spotify alone. The empty answer
            // carries the old count and is dropped on arrival.
            let result = if latest.load(Ordering::SeqCst) == generation {
                spotify
                    .search_tracks(&query, 10)
                    .await
                    .map_err(|e| plain(&e))
            } else {
                Ok(Vec::new())
            };
            HubMsg::Audio(AudioMsg::SpotifySearched {
                generation,
                query,
                result,
            })
        });
    }

    fn poll_spotify_player(&mut self) {
        // Only when there is no Sonos speaker to ask instead.
        if self.audio.sonos.is_some() || self.audio.player_poll_running {
            return;
        }
        let Some(spotify) = self.audio.spotify.clone() else {
            return;
        };
        self.audio.player_poll_running = true;
        self.spawn_job(async move {
            let result = spotify.playback().await.map_err(|e| plain(&e));
            HubMsg::Audio(AudioMsg::SpotifyPlayerPolled(result))
        });
    }

    fn apply_spotify_player(&mut self, playback: Option<SpotifyPlayback>) {
        let settling = self
            .audio
            .volume_settle_until
            .is_some_and(|until| until > Instant::now());
        let Some(playback) = playback else {
            // Nothing is open on any Spotify device.
            if self.state.sonos.online {
                self.state.sonos = SonosState::idle();
                self.audio.cover_url = None;
                self.publish_sonos();
            }
            return;
        };
        let player = &mut self.state.sonos;
        player.online = true;
        player.source = AudioSourceKind::Spotify;
        player.transport = if playback.is_playing {
            TransportState::Playing
        } else {
            TransportState::Paused
        };
        if let Some(device) = &playback.device {
            player.speaker_name = device.name.clone();
            if !settling {
                player.volume = device.volume_percent.unwrap_or(player.volume);
            }
        }
        let cover = match &playback.track {
            Some(track) => {
                player.track_title = track.title.clone();
                player.artist = track.artist.clone();
                player.album = track.album.clone();
                player.duration_secs = track.duration_secs;
                player.position_secs = playback.progress_secs;
                track.image_url.clone()
            }
            None => {
                player.clear_track();
                None
            }
        };
        self.set_now_playing_cover(cover);
        self.publish_sonos();
    }

    /// Loads the small covers that are not cached yet and attaches the ones that are.
    fn attach_list_covers(&mut self) {
        let mut wanted: Vec<String> = Vec::new();
        {
            let covers = &self.audio.covers;
            let catalog = &mut self.state.spotify;
            let mut visit = |url: &Option<String>, art: &mut Option<RgbaFrame>| {
                let Some(url) = url else { return };
                match covers.get(url) {
                    Some(frame) => *art = Some(frame.clone()),
                    None if !wanted.contains(url) => wanted.push(url.clone()),
                    None => {}
                }
            };
            for playlist in &mut catalog.playlists {
                visit(&playlist.image_url, &mut playlist.art);
            }
            for track in catalog
                .tracks
                .iter_mut()
                .chain(catalog.search_results.iter_mut())
            {
                visit(&track.image_url, &mut track.art);
            }
        }
        for url in wanted {
            let slots = Arc::clone(&self.audio.cover_slots);
            let tx = self.tx.clone();
            tokio::spawn(async move {
                // A few at a time, so a long playlist list does not open dozens of connections.
                let Ok(_slot) = slots.acquire().await else {
                    return;
                };
                if let Ok(frame) = sonos::fetch_cover(&url, LIST_COVER_PX).await {
                    let _ = tx.send(HubMsg::Audio(AudioMsg::ListCover { url, frame }));
                }
            });
        }
    }

    // ---- Timers and results --------------------------------------------------------------

    pub(crate) fn tick_audio(&mut self) {
        // Between checks, move the progress bar along by the clock.
        let player = &mut self.state.sonos;
        if player.online
            && player.transport == TransportState::Playing
            && player.duration_secs > 0
            && player.position_secs < player.duration_secs
        {
            player.position_secs += 1;
            self.publish_sonos();
        }

        if self.uptime_secs % SONOS_POLL_SECS == 0 {
            self.poll_sonos();
        }
        if self.uptime_secs % SPOTIFY_PLAYER_POLL_SECS == 0 {
            self.poll_spotify_player();
        }
        if self.uptime_secs % LIBRARY_REFRESH_SECS == 0 {
            self.load_spotify_library();
        }
        if self.uptime_secs % 10 == 0 {
            self.keep_spotify_tokens();
        }
    }

    pub(crate) fn on_audio_msg(&mut self, msg: AudioMsg) {
        match msg {
            AudioMsg::SonosPolled(result) => {
                self.audio.sonos_poll_running = false;
                if self.audio.sonos.is_none() {
                    return;
                }
                match result {
                    Ok(poll) => self.apply_sonos_poll(poll),
                    Err(reason) => {
                        self.set_link(
                            IntegrationApp::Sonos,
                            LinkStatus::Offline(trf!(
                                "The speaker did not answer. {reason}",
                                reason = reason
                            )),
                        );
                        if self.state.sonos.online {
                            self.state.sonos.online = false;
                            self.publish_sonos();
                        }
                    }
                }
            }
            AudioMsg::NowPlayingCover { url, frame } => {
                // The track may have changed again while this cover was loading.
                if self.audio.cover_url.as_deref() != Some(url.as_str()) {
                    return;
                }
                match frame {
                    Some(frame) => {
                        self.state.sonos.palette = sonos::palette_from_cover(&frame);
                        self.state.sonos.album_art = Some(frame);
                    }
                    None => {
                        self.state.sonos.album_art = None;
                        self.state.sonos.palette = NEUTRAL_PALETTE;
                    }
                }
                self.publish_sonos();
            }
            AudioMsg::VolumeSent(result) => {
                self.audio.volume_in_flight = false;
                if let Err(reason) = result {
                    self.audio.volume_settle_until = None;
                    self.notice(tr("Volume did not change"), reason);
                }
            }
            AudioMsg::CommandDone { what, result } => {
                match result {
                    Ok(()) => {}
                    Err(reason) => self.notice(what.failure_title(), reason),
                }
                // Either way, find out what the speaker is doing now.
                self.audio.recheck_at = Some(Instant::now() + Duration::from_millis(600));
            }
            AudioMsg::SpotifyLoaded { generation, result } => {
                if generation != self.audio.spotify_generation || self.audio.spotify.is_none() {
                    return;
                }
                self.audio.library_loading = false;
                self.keep_spotify_tokens();
                match result {
                    Ok(library) => {
                        let plan = match library.profile.product.as_str() {
                            "premium" => "Premium".to_string(),
                            "free" => tr("Free").to_string(),
                            "" => tr("Unknown").to_string(),
                            other => {
                                let mut chars = other.chars();
                                match chars.next() {
                                    Some(first) => first.to_uppercase().chain(chars).collect(),
                                    None => String::new(),
                                }
                            }
                        };
                        self.set_account_detail(IntegrationApp::Spotify, plan);
                        let catalog = &mut self.state.spotify;
                        catalog.authenticated = true;
                        catalog.account_label = library.profile.display_name;
                        catalog.playlists = library.playlists;
                        catalog.tracks = library.tracks;
                        self.attach_list_covers();
                        self.set_link(IntegrationApp::Spotify, LinkStatus::Online);
                        self.publish_spotify();
                    }
                    Err(reason) => {
                        self.set_link(IntegrationApp::Spotify, LinkStatus::Offline(reason));
                    }
                }
            }
            AudioMsg::ListCover { url, frame } => {
                if self.audio.spotify.is_none() {
                    return;
                }
                if self.audio.covers.len() >= MAX_CACHED_COVERS {
                    self.audio.covers.clear();
                }
                self.audio.covers.insert(url, frame);
                self.attach_list_covers();
                self.audio.catalog_dirty = true;
            }
            AudioMsg::SpotifySearched {
                generation,
                query,
                result,
            } => {
                if generation != self.audio.search_generation.load(Ordering::SeqCst) {
                    return;
                }
                self.state.spotify.searching = false;
                self.state.spotify.search_query = query;
                match result {
                    Ok(tracks) => {
                        self.state.spotify.search_results = tracks;
                        self.attach_list_covers();
                    }
                    Err(reason) => {
                        self.state.spotify.search_results.clear();
                        self.notice(tr("Search did not work"), reason);
                    }
                }
                self.publish_spotify();
            }
            AudioMsg::SpotifyPlayerPolled(result) => {
                self.audio.player_poll_running = false;
                if self.audio.sonos.is_some() || self.audio.spotify.is_none() {
                    return;
                }
                match result {
                    Ok(playback) => {
                        self.set_link(IntegrationApp::Spotify, LinkStatus::Online);
                        self.apply_spotify_player(playback);
                    }
                    Err(reason) => {
                        self.set_link(IntegrationApp::Spotify, LinkStatus::Offline(reason));
                    }
                }
            }
        }
    }

    pub(crate) fn publish_sonos(&self) {
        self.publish(HomeEvent::SonosUpdated(Box::new(self.state.sonos.clone())));
    }

    pub(crate) fn publish_spotify(&self) {
        self.publish(HomeEvent::SpotifyUpdated(Box::new(
            self.state.spotify.clone(),
        )));
    }
}
