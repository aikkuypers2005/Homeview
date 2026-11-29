use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use homeview_i18n::{tr, trf};
use tokio::sync::mpsc;

use crate::accounts::{AccountStore, IntegrationApp};
use crate::config::HomeviewConfig;
use crate::events::{EventBus, HomeCommand, HomeEvent};
use crate::models::{
    AudioSourceKind, CameraFeedInfo, ClimateSourceKind, ClimateState, ColorMode, DoorbellAlert,
    HomeStateSnapshot, HvacMode, LightBackend, LightDevice, RgbaFrame, SensorReading, SonosState,
    SpotifyCatalog, SpotifyPlaylist, SpotifyTrack, TransportAction, TransportState,
};
use crate::pictures::{self, WallClock};
use crate::qr_portal::{
    build_pairing_session, spawn_qr_portal_server, PairingRegistry, SharedPairing,
    DEFAULT_PORTAL_PORT,
};
use crate::setup::{LinkStatus, PortalReply, PortalRequest, SetupState};
use crate::weather::{build_simulated_weather, SavedLocation};

/// The sample home shown with `--demo`. Nothing in it is a real device.
pub fn build_initial_snapshot(cfg: &HomeviewConfig) -> HomeStateSnapshot {
    build_initial_snapshot_at(cfg, WallClock::Real)
}

/// The sample home, with its sensor readings stamped by `clock`: picture runs pass the fixed
/// clock so the "updated" times read the same in every run.
pub fn build_initial_snapshot_at(cfg: &HomeviewConfig, clock: WallClock) -> HomeStateSnapshot {
    const DEMO_SPEAKER: &str = "Living Room";
    let lights = vec![
        LightDevice {
            id: "hue_living_gradient".into(),
            name: "TV Play Gradient".into(),
            room: "Living Room".into(),
            backend: LightBackend::PhilipsHue,
            on: true,
            brightness: 82,
            color_temp_kelvin: 2900,
            rgb: [255, 138, 76],
            color_mode: ColorMode::Rgb,
            reachable: true,
            supports_color: true,
            supports_temperature: true,
        },
        LightDevice {
            id: "hue_sofa_arc".into(),
            name: "Sofa Floor Lamp".into(),
            room: "Living Room".into(),
            backend: LightBackend::PhilipsHue,
            on: true,
            brightness: 68,
            color_temp_kelvin: 2700,
            rgb: [255, 190, 120],
            color_mode: ColorMode::Temperature,
            reachable: true,
            supports_color: true,
            supports_temperature: true,
        },
        LightDevice {
            id: "wiz_kitchen_island".into(),
            name: "Kitchen Island".into(),
            room: "Kitchen".into(),
            backend: LightBackend::Wiz,
            on: true,
            brightness: 90,
            color_temp_kelvin: 3600,
            rgb: [255, 224, 185],
            color_mode: ColorMode::Temperature,
            reachable: true,
            supports_color: true,
            supports_temperature: true,
        },
        LightDevice {
            id: "wiz_dining_pendant".into(),
            name: "Dining Pendant".into(),
            room: "Kitchen".into(),
            backend: LightBackend::Wiz,
            on: false,
            brightness: 55,
            color_temp_kelvin: 2500,
            rgb: [255, 168, 92],
            color_mode: ColorMode::Temperature,
            reachable: true,
            supports_color: true,
            supports_temperature: true,
        },
        LightDevice {
            id: "hue_bedroom_bloom".into(),
            name: "Bedside Aura".into(),
            room: "Bedroom".into(),
            backend: LightBackend::PhilipsHue,
            on: true,
            brightness: 42,
            color_temp_kelvin: 2300,
            rgb: [158, 108, 255],
            color_mode: ColorMode::Rgb,
            reachable: true,
            supports_color: true,
            supports_temperature: true,
        },
        LightDevice {
            id: "wiz_studio_desk".into(),
            name: "Studio Desk Bar".into(),
            room: "Studio".into(),
            backend: LightBackend::Wiz,
            on: false,
            brightness: 75,
            color_temp_kelvin: 4200,
            rgb: [72, 188, 255],
            color_mode: ColorMode::Rgb,
            reachable: true,
            supports_color: true,
            supports_temperature: true,
        },
    ];

    let tracks = vec![
        SpotifyTrack {
            id: "trk_midnight".into(),
            title: "Midnight City".into(),
            artist: "M83".into(),
            album: "Hurry Up, We're Dreaming".into(),
            duration_secs: 243,
            uri: "spotify:track:1eyzqe2QqGZUmfcPZtrIyt".into(),
            accent_rgb: [236, 72, 153],
            image_url: None,
            art: None,
        },
        SpotifyTrack {
            id: "trk_veridis".into(),
            title: "Veridis Quo".into(),
            artist: "Daft Punk".into(),
            album: "Discovery".into(),
            duration_secs: 345,
            uri: "spotify:track:2LD2gT7gwAurzdQDQtILds".into(),
            accent_rgb: [56, 189, 248],
            image_url: None,
            art: None,
        },
        SpotifyTrack {
            id: "trk_sunrise".into(),
            title: "Everything In Its Right Place".into(),
            artist: "Radiohead".into(),
            album: "Kid A".into(),
            duration_secs: 251,
            uri: "spotify:track:2kRFrWaLWiKq48YYVdGcm8".into(),
            accent_rgb: [245, 158, 11],
            image_url: None,
            art: None,
        },
        SpotifyTrack {
            id: "trk_innerbloom".into(),
            title: "Innerbloom".into(),
            artist: "RÜFÜS DU SOL".into(),
            album: "Bloom".into(),
            duration_secs: 578,
            uri: "spotify:track:5CG9Ps5lN8aH2vP0m8xJ3N".into(),
            accent_rgb: [168, 85, 247],
            image_url: None,
            art: None,
        },
        SpotifyTrack {
            id: "trk_Breathe".into(),
            title: "Breathe".into(),
            artist: "Télépopmusik".into(),
            album: "Genetic World".into(),
            duration_secs: 279,
            uri: "spotify:track:0uKrhHBDUQ4w5fv4qwOubP".into(),
            accent_rgb: [34, 211, 238],
            image_url: None,
            art: None,
        },
    ];

    let playlists = vec![
        SpotifyPlaylist {
            id: "pl_evening_glow".into(),
            name: "Evening HomePod Glow".into(),
            subtitle: "Warm electronic & ambient chill".into(),
            track_count: 48,
            uri: "spotify:playlist:37i9dQZF1DX4WYpdgoIcn6".into(),
            accent_rgb: [236, 72, 153],
            image_url: None,
            art: None,
        },
        SpotifyPlaylist {
            id: "pl_acoustic_sunday".into(),
            name: "Morning Coffee Acoustic".into(),
            subtitle: "Soft indie folk for the living room".into(),
            track_count: 62,
            uri: "spotify:playlist:37i9dQZF1DXdd3gw5QVjt9".into(),
            accent_rgb: [245, 158, 11],
            image_url: None,
            art: None,
        },
        SpotifyPlaylist {
            id: "pl_deep_focus".into(),
            name: "Architectural Deep House".into(),
            subtitle: "Melodic grooves on Sonos Arc".into(),
            track_count: 35,
            uri: "spotify:playlist:37i9dQZF1DX2TRYkJECvfC".into(),
            accent_rgb: [56, 189, 248],
            image_url: None,
            art: None,
        },
        SpotifyPlaylist {
            id: "pl_cinema".into(),
            name: "Dolby Atmos Soundtracks".into(),
            subtitle: "Hans Zimmer, Ludwig Göransson, Vangelis".into(),
            track_count: 29,
            uri: "spotify:playlist:37i9dQZF1DX1tz6EDao8it".into(),
            accent_rgb: [168, 85, 247],
            image_url: None,
            art: None,
        },
    ];

    let first_track = &tracks[0];
    let palette = palette_from_accent(first_track.accent_rgb);
    let album_art = Some(generate_album_art(first_track.accent_rgb, 180));

    let sonos = SonosState {
        speaker_name: DEMO_SPEAKER.into(),
        online: true,
        volume: 58,
        muted: false,
        transport: TransportState::Playing,
        source: AudioSourceKind::Spotify,
        track_title: first_track.title.clone(),
        artist: first_track.artist.clone(),
        album: first_track.album.clone(),
        position_secs: 74,
        duration_secs: first_track.duration_secs,
        palette,
        album_art,
    };

    let spotify = SpotifyCatalog {
        authenticated: true,
        account_label: "Home Premium".into(),
        target_speaker: DEMO_SPEAKER.into(),
        playlists,
        tracks,
        search_query: String::new(),
        search_results: Vec::new(),
        searching: false,
    };

    let cameras = [
        ("front_door", "Front Doorbell", true),
        ("garden", "Garden", false),
    ]
    .into_iter()
    .enumerate()
    .map(|(idx, (id, name, is_doorbell))| CameraFeedInfo {
        id: id.into(),
        name: name.into(),
        is_doorbell,
        online: true,
        battery_percent: if is_doorbell { Some(92) } else { Some(86) },
        motion_detected: idx == 0,
        resolution_label: "2K HDR · Eufy".into(),
        feed: crate::models::FeedState::Live,
    })
    .collect();

    let now_str = clock.now().format("%H:%M").to_string();
    let climate = ClimateState {
        target_celsius: cfg.climate.default_target_celsius,
        min_celsius: cfg.climate.min_target_celsius,
        max_celsius: cfg.climate.max_target_celsius,
        mode: HvacMode::Auto,
        pi_sensor: SensorReading {
            id: "pi_local_ds18b20".into(),
            label: cfg.climate.pi_sensor_label.clone(),
            source: ClimateSourceKind::RaspberryPiLocal,
            temperature_c: 20.4,
            humidity_percent: Some(46.0),
            is_outdoor: false,
            online: true,
            updated_at: now_str.clone(),
        },
        external_sensors: vec![
            SensorReading {
                id: "ext_living_room".into(),
                label: "Living Room Zone".into(),
                source: ClimateSourceKind::ExternalApi,
                temperature_c: 20.8,
                humidity_percent: Some(44.0),
                is_outdoor: false,
                online: true,
                updated_at: now_str.clone(),
            },
            SensorReading {
                id: "ext_outdoor".into(),
                label: "Outdoor Weather".into(),
                source: ClimateSourceKind::ExternalApi,
                temperature_c: 12.6,
                humidity_percent: Some(71.0),
                is_outdoor: true,
                online: true,
                updated_at: now_str,
            },
        ],
        history_24h: vec![
            19.2, 19.0, 18.8, 18.7, 18.9, 19.4, 20.1, 20.6, 20.8, 20.7, 20.5, 20.6,
        ],
        api_pending_sync: false,
        thermostat_available: true,
    };

    let presets = SavedLocation::default_presets();
    let weather = build_simulated_weather(&presets[0], &presets);

    HomeStateSnapshot {
        lights,
        sonos,
        spotify,
        cameras,
        climate,
        weather,
        links: HashMap::new(),
    }
}

/// Runs the sample home. `picture_run` is true for scripted picture runs (`--smoke-test-dir`,
/// `--filmstrip`), whose pictures must come out the same every time: the sample home then
/// shows the fixed time, code and camera picture of [`crate::pictures`] and does not change
/// by itself as time passes. Every other run passes false and gets the living sample home.
pub fn spawn_simulator(
    cfg: HomeviewConfig,
    bus: EventBus,
    mut cmd_rx: mpsc::UnboundedReceiver<HomeCommand>,
    accounts: Arc<Mutex<AccountStore>>,
    accounts_path: Option<PathBuf>,
    lan_ip: String,
    picture_run: bool,
) {
    let clock = WallClock::for_run(picture_run);
    let pairing: SharedPairing = Arc::new(Mutex::new(PairingRegistry::default()));
    let (portal_active_tx, portal_active_rx) = tokio::sync::watch::channel(false);
    let (portal_tx, mut portal_rx) = mpsc::unbounded_channel::<PortalRequest>();
    spawn_qr_portal_server(
        DEFAULT_PORTAL_PORT,
        Arc::clone(&accounts),
        Arc::clone(&pairing),
        portal_active_rx,
        portal_tx,
    );

    tokio::spawn(async move {
        let mut state = build_initial_snapshot_at(&cfg, clock);
        {
            let guard = accounts.lock().expect("account store poisoned");
            sync_snapshot_with_accounts(&mut state, &guard);
        }
        let mut track_idx: usize = 0;
        let mut active_doorbell: Option<DoorbellAlert> = None;
        let mut frame_seq: u64 = 0;
        // Preview frames cost real CPU, so they are only drawn while a camera is on screen.
        let mut camera_preview = false;

        bus.publish_event(HomeEvent::SnapshotReady(Box::new(state.clone())));

        let mut video_tick = tokio::time::interval(Duration::from_millis(100));
        let mut second_tick = tokio::time::interval(Duration::from_secs(1));
        // After a pause (camera preview off, or a busy moment) carry on from now. The default
        // would fire every missed tick at once and flood the event channel.
        video_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        second_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                Some(cmd) = cmd_rx.recv() => {
                    handle_command(
                        cmd,
                        &cfg,
                        &bus,
                        &mut state,
                        &mut track_idx,
                        &mut active_doorbell,
                        &accounts,
                        accounts_path.as_deref(),
                        &lan_ip,
                        &pairing,
                        &portal_active_tx,
                        &mut camera_preview,
                        picture_run,
                    );
                }
                Some(request) = portal_rx.recv() => {
                    // The demo has nothing to connect to; setting up from the phone marks the
                    // integration as connected with sample details.
                    let app = request.app;
                    connect_sample(app, &bus, &mut state, &accounts, accounts_path.as_deref(), clock);
                    let _ = request.reply.send(PortalReply::Done {
                        heading: tr("Demo").into(),
                        detail: trf!("{app} is shown as connected with sample data.", app = app.title()),
                    });
                }
                _ = video_tick.tick(), if camera_preview || active_doorbell.is_some() => {
                    // A picture run shows the same camera picture whenever it is taken.
                    frame_seq = if picture_run {
                        pictures::CAMERA_FRAME
                    } else {
                        frame_seq.wrapping_add(1)
                    };
                    let visitor_present = active_doorbell.is_some();
                    for (idx, cam) in state.cameras.iter().enumerate() {
                        let frame = generate_camera_frame(
                            384,
                            216,
                            frame_seq,
                            idx == 0,
                            visitor_present && cam.is_doorbell,
                            &cam.name,
                        );
                        bus.publish_event(HomeEvent::CameraFrame {
                            camera_id: cam.id.clone(),
                            frame,
                        });
                    }
                }
                // Everything that changes by itself as seconds pass (the song playing on, the
                // doorbell counting down, the room temperature drifting) stays still in a
                // picture run: how far it had got would depend on how fast the run went.
                _ = second_tick.tick(), if !picture_run => {
                    if state.sonos.transport == TransportState::Playing {
                        state.sonos.position_secs += 1;
                        if state.sonos.position_secs >= state.sonos.duration_secs {
                            track_idx = (track_idx + 1) % state.spotify.tracks.len();
                            apply_track(&mut state.sonos, &state.spotify.tracks[track_idx]);
                        }
                        bus.publish_event(HomeEvent::SonosUpdated(Box::new(state.sonos.clone())));
                    }

                    if let Some(alert) = active_doorbell.as_mut() {
                        if alert.remaining_secs > 1 {
                            alert.remaining_secs -= 1;
                            bus.publish_event(HomeEvent::DoorbellUpdated(Some(alert.clone())));
                        } else {
                            active_doorbell = None;
                            bus.publish_event(HomeEvent::DoorbellUpdated(None));
                        }
                    }

                    // Gently drift simulated room temperature toward target setpoint when heating
                    let current = state.climate.pi_sensor.temperature_c;
                    let drift: f32 = if state.climate.is_actively_heating() {
                        0.02
                    } else if current > 18.5 {
                        -0.005
                    } else {
                        0.0
                    };
                    if drift.abs() > f32::EPSILON {
                        state.climate.pi_sensor.temperature_c =
                            ((current + drift) * 100.0).round() / 100.0;
                        state.climate.pi_sensor.updated_at = clock.now().format("%H:%M").to_string();
                        bus.publish_event(HomeEvent::ClimateUpdated(Box::new(state.climate.clone())));
                    }
                }
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn handle_command(
    cmd: HomeCommand,
    cfg: &HomeviewConfig,
    bus: &EventBus,
    state: &mut HomeStateSnapshot,
    track_idx: &mut usize,
    active_doorbell: &mut Option<DoorbellAlert>,
    accounts: &Arc<Mutex<AccountStore>>,
    accounts_path: Option<&std::path::Path>,
    lan_ip: &str,
    pairing: &SharedPairing,
    portal_active: &tokio::sync::watch::Sender<bool>,
    camera_preview: &mut bool,
    picture_run: bool,
) {
    let clock = WallClock::for_run(picture_run);
    match cmd {
        HomeCommand::ToggleLight { id } => {
            if let Some(light) = state.lights.iter_mut().find(|l| l.id == id) {
                light.on = !light.on;
                bus.publish_event(HomeEvent::LightsUpdated(state.lights.clone()));
            }
        }
        HomeCommand::SetLightPower { id, on } => {
            if let Some(light) = state.lights.iter_mut().find(|l| l.id == id) {
                light.on = on;
                bus.publish_event(HomeEvent::LightsUpdated(state.lights.clone()));
            }
        }
        HomeCommand::SetLightBrightness { id, brightness } => {
            if let Some(light) = state.lights.iter_mut().find(|l| l.id == id) {
                light.brightness = brightness.clamp(1, 100);
                light.on = true;
                bus.publish_event(HomeEvent::LightsUpdated(state.lights.clone()));
            }
        }
        HomeCommand::SetLightKelvin { id, kelvin } => {
            if let Some(light) = state.lights.iter_mut().find(|l| l.id == id) {
                light.color_temp_kelvin = kelvin.clamp(2000, 6500);
                light.color_mode = ColorMode::Temperature;
                light.on = true;
                bus.publish_event(HomeEvent::LightsUpdated(state.lights.clone()));
            }
        }
        HomeCommand::SetLightRgb { id, rgb } => {
            if let Some(light) = state.lights.iter_mut().find(|l| l.id == id) {
                light.rgb = rgb;
                light.color_mode = ColorMode::Rgb;
                light.on = true;
                bus.publish_event(HomeEvent::LightsUpdated(state.lights.clone()));
            }
        }
        HomeCommand::SetRoomPower { room, on } => {
            for light in state.lights.iter_mut() {
                if room == "All" || light.room == room {
                    light.on = on;
                }
            }
            bus.publish_event(HomeEvent::LightsUpdated(state.lights.clone()));
        }
        HomeCommand::SetSonosVolume { volume } => {
            state.sonos.volume = volume.min(100);
            if state.sonos.volume > 0 {
                state.sonos.muted = false;
            }
            bus.publish_event(HomeEvent::SonosUpdated(Box::new(state.sonos.clone())));
        }
        HomeCommand::SetSonosMute { muted } => {
            state.sonos.muted = muted;
            bus.publish_event(HomeEvent::SonosUpdated(Box::new(state.sonos.clone())));
        }
        HomeCommand::SeekSonosPosition { position_secs } => {
            state.sonos.position_secs = position_secs.min(state.sonos.duration_secs);
            bus.publish_event(HomeEvent::SonosUpdated(Box::new(state.sonos.clone())));
        }
        HomeCommand::SonosTransport(action) => {
            match action {
                TransportAction::Play => state.sonos.transport = TransportState::Playing,
                TransportAction::Pause | TransportAction::TogglePlayPause => {
                    state.sonos.transport = match state.sonos.transport {
                        TransportState::Playing => TransportState::Paused,
                        _ => TransportState::Playing,
                    };
                }
                TransportAction::Next => {
                    *track_idx = (*track_idx + 1) % state.spotify.tracks.len();
                    apply_track(&mut state.sonos, &state.spotify.tracks[*track_idx]);
                    state.sonos.transport = TransportState::Playing;
                }
                TransportAction::Previous => {
                    if state.sonos.position_secs > 5 {
                        state.sonos.position_secs = 0;
                    } else {
                        *track_idx = (*track_idx + state.spotify.tracks.len() - 1)
                            % state.spotify.tracks.len();
                        apply_track(&mut state.sonos, &state.spotify.tracks[*track_idx]);
                    }
                    state.sonos.transport = TransportState::Playing;
                }
            }
            bus.publish_event(HomeEvent::SonosUpdated(Box::new(state.sonos.clone())));
        }
        HomeCommand::PlaySpotifyPlaylist { playlist_id } => {
            if let Some((idx, pl)) = state
                .spotify
                .playlists
                .iter()
                .enumerate()
                .find(|(_, p)| p.id == playlist_id)
            {
                *track_idx = idx % state.spotify.tracks.len();
                let mut chosen = state.spotify.tracks[*track_idx].clone();
                chosen.accent_rgb = pl.accent_rgb;
                chosen.album = pl.name.clone();
                apply_track(&mut state.sonos, &chosen);
                state.sonos.source = AudioSourceKind::Spotify;
                state.sonos.transport = TransportState::Playing;
                bus.publish_event(HomeEvent::SonosUpdated(Box::new(state.sonos.clone())));
            }
        }
        HomeCommand::PlaySpotifyTrack { track_id } => {
            if let Some((idx, track)) = state
                .spotify
                .tracks
                .iter()
                .enumerate()
                .find(|(_, t)| t.id == track_id)
            {
                *track_idx = idx;
                apply_track(&mut state.sonos, track);
                state.sonos.source = AudioSourceKind::Spotify;
                state.sonos.transport = TransportState::Playing;
                bus.publish_event(HomeEvent::SonosUpdated(Box::new(state.sonos.clone())));
            }
        }
        HomeCommand::SelectActiveCamera { .. } => {}
        HomeCommand::SetCameraPreview(on) => *camera_preview = on,
        HomeCommand::RequestSnapshot => {
            bus.publish_event(HomeEvent::SnapshotReady(Box::new(state.clone())));
            bus.publish_event(HomeEvent::DoorbellUpdated(active_doorbell.clone()));
            let store = accounts.lock().expect("account store poisoned").clone();
            bus.publish_event(HomeEvent::AccountsUpdated(store));
        }
        HomeCommand::SearchSpotify { query } => {
            let needle = query.trim().to_lowercase();
            state.spotify.search_results = if needle.is_empty() {
                Vec::new()
            } else {
                state
                    .spotify
                    .tracks
                    .iter()
                    .filter(|t| {
                        t.title.to_lowercase().contains(&needle)
                            || t.artist.to_lowercase().contains(&needle)
                    })
                    .cloned()
                    .collect()
            };
            state.spotify.search_query = query.trim().to_string();
            state.spotify.searching = false;
            bus.publish_event(HomeEvent::SpotifyUpdated(Box::new(state.spotify.clone())));
        }
        HomeCommand::TestDoorbell => {
            let doorbell_cam = state
                .cameras
                .iter()
                .find(|c| c.is_doorbell)
                .or_else(|| state.cameras.first());
            let (cam_id, cam_name) = doorbell_cam
                .map(|c| (c.id.clone(), c.name.clone()))
                .unwrap_or_else(|| ("front_door".into(), "Front Doorbell".into()));

            let alert = DoorbellAlert {
                camera_id: cam_id,
                camera_name: cam_name,
                triggered_at: clock.now().format("%H:%M:%S").to_string(),
                chime_muted: false,
                remaining_secs: cfg.cameras.doorbell_auto_dismiss_secs.max(10),
            };
            *active_doorbell = Some(alert.clone());
            bus.publish_event(HomeEvent::DoorbellRang(alert));
            if cfg.audio.chime.enabled {
                bus.publish_event(HomeEvent::PlayLocalChime);
            }
        }
        HomeCommand::MuteDoorbellChime => {
            if let Some(alert) = active_doorbell.as_mut() {
                alert.chime_muted = true;
                bus.publish_event(HomeEvent::DoorbellUpdated(Some(alert.clone())));
            }
        }
        HomeCommand::DismissDoorbell => {
            *active_doorbell = None;
            bus.publish_event(HomeEvent::DoorbellUpdated(None));
        }
        HomeCommand::SetTargetTemperature { celsius } => {
            let clamped = celsius.clamp(state.climate.min_celsius, state.climate.max_celsius);
            state.climate.target_celsius = (clamped * 2.0).round() / 2.0;
            bus.publish_event(HomeEvent::ClimateUpdated(Box::new(state.climate.clone())));
        }
        HomeCommand::AdjustTargetTemperature { delta } => {
            let next = (state.climate.target_celsius + delta)
                .clamp(state.climate.min_celsius, state.climate.max_celsius);
            state.climate.target_celsius = (next * 2.0).round() / 2.0;
            bus.publish_event(HomeEvent::ClimateUpdated(Box::new(state.climate.clone())));
        }
        HomeCommand::SetHvacMode { mode } => {
            state.climate.mode = mode;
            bus.publish_event(HomeEvent::ClimateUpdated(Box::new(state.climate.clone())));
        }
        HomeCommand::SetPairingPortalActive(active) => {
            if !active {
                // Leaving setup invalidates every code that was on screen.
                pairing.lock().expect("pairing registry poisoned").clear();
            }
            let _ = portal_active.send(active);
        }
        HomeCommand::RefreshPairingQr { app } => {
            let code = {
                let mut registry = pairing.lock().expect("pairing registry poisoned");
                if picture_run {
                    registry.issue_for_pictures(app)
                } else {
                    registry.issue(app)
                }
            };
            let session = build_pairing_session(app, lan_ip, DEFAULT_PORTAL_PORT, &code);
            bus.publish_event(HomeEvent::PairingSessionUpdated(session));
        }
        HomeCommand::StartDiscovery { app } | HomeCommand::ChooseFoundDevice { app, .. } => {
            connect_sample(app, bus, state, accounts, accounts_path, clock);
        }
        HomeCommand::CancelSetup { app } => {
            bus.publish_event(HomeEvent::SetupUpdated {
                app,
                state: SetupState::Idle,
            });
        }
        HomeCommand::ForgetEverything => {
            // The sample home keeps no keys; signing every family out is all there is.
            for app in IntegrationApp::ALL {
                handle_command(
                    HomeCommand::SignOutApp { app },
                    cfg,
                    bus,
                    state,
                    track_idx,
                    active_doorbell,
                    accounts,
                    accounts_path,
                    lan_ip,
                    pairing,
                    portal_active,
                    camera_preview,
                    picture_run,
                );
            }
        }
        HomeCommand::SignOutApp { app } => {
            let store_snap = {
                let mut guard = accounts.lock().expect("account store poisoned");
                guard.sign_out(app);
                if let Some(path) = accounts_path {
                    let _ = guard.save_to_path(path);
                }
                guard.clone()
            };
            sync_snapshot_with_accounts(state, &store_snap);
            let code = pairing
                .lock()
                .expect("pairing registry poisoned")
                .issue(app);
            let fresh_qr = build_pairing_session(app, lan_ip, DEFAULT_PORTAL_PORT, &code);
            bus.publish_event(HomeEvent::PairingSessionUpdated(fresh_qr));
            publish_account_change(bus, state, store_snap);
        }
    }
}

/// Marks `app` as connected with sample details, as the demo's stand-in for real setup.
fn connect_sample(
    app: IntegrationApp,
    bus: &EventBus,
    state: &mut HomeStateSnapshot,
    accounts: &Arc<Mutex<AccountStore>>,
    accounts_path: Option<&std::path::Path>,
    clock: WallClock,
) {
    let store_snap = {
        let mut guard = accounts.lock().expect("account store poisoned");
        guard.set_account(app.sample_connected_account_at(clock.now()));
        if let Some(path) = accounts_path {
            let _ = guard.save_to_path(path);
        }
        guard.clone()
    };
    sync_snapshot_with_accounts(state, &store_snap);
    bus.publish_event(HomeEvent::SetupUpdated {
        app,
        state: SetupState::Idle,
    });
    publish_account_change(bus, state, store_snap);
}

fn publish_account_change(bus: &EventBus, state: &HomeStateSnapshot, store: AccountStore) {
    bus.publish_event(HomeEvent::AccountsUpdated(store));
    for app in IntegrationApp::ALL {
        bus.publish_event(HomeEvent::LinkStatusChanged {
            app,
            status: state.link(app),
        });
    }
    bus.publish_event(HomeEvent::SpotifyUpdated(Box::new(state.spotify.clone())));
    bus.publish_event(HomeEvent::SonosUpdated(Box::new(state.sonos.clone())));
}

fn sync_snapshot_with_accounts(state: &mut HomeStateSnapshot, store: &AccountStore) {
    for app in IntegrationApp::ALL {
        let status = if store.is_connected(app) {
            LinkStatus::Online
        } else {
            LinkStatus::NotSetUp
        };
        state.links.insert(app, status);
    }
    if let Some(sp) = store.get(IntegrationApp::Spotify) {
        state.spotify.authenticated = true;
        state.spotify.account_label = sp.display_name.clone();
    } else {
        state.spotify.authenticated = false;
        state.spotify.account_label = tr("Not Signed In").into();
    }

    if let Some(sn) = store.get(IntegrationApp::Sonos) {
        state.sonos.speaker_name = sn.display_name.clone();
        state.sonos.online = true;
        state.spotify.target_speaker = sn.display_name.clone();
    } else {
        state.sonos.online = false;
    }
}

fn apply_track(sonos: &mut SonosState, track: &SpotifyTrack) {
    sonos.track_title = track.title.clone();
    sonos.artist = track.artist.clone();
    sonos.album = track.album.clone();
    sonos.position_secs = 0;
    sonos.duration_secs = track.duration_secs;
    sonos.palette = palette_from_accent(track.accent_rgb);
    sonos.album_art = Some(generate_album_art(track.accent_rgb, 180));
}

pub fn palette_from_accent(rgb: [u8; 3]) -> [[f32; 3]; 3] {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;
    [
        [r, g, b],
        [
            (b * 0.8 + 0.15).min(1.0),
            (r * 0.5 + 0.1).min(1.0),
            (g * 0.9 + 0.2).min(1.0),
        ],
        [
            (g * 0.6 + 0.08).min(1.0),
            (b * 0.7 + 0.15).min(1.0),
            (r * 0.85 + 0.1).min(1.0),
        ],
    ]
}

pub fn generate_album_art(accent: [u8; 3], size: u32) -> RgbaFrame {
    let mut buf = vec![0u8; (size * size * 4) as usize];
    let center = size as f32 * 0.5;
    for y in 0..size {
        let ny = y as f32 / size as f32;
        for x in 0..size {
            let nx = x as f32 / size as f32;
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt() / center;

            let wave = ((nx * 5.2 + ny * 3.4).sin() * 0.5 + 0.5) * 0.45;
            let ring = if (dist - 0.58).abs() < 0.035 || (dist - 0.32).abs() < 0.02 {
                0.28
            } else {
                0.0
            };

            let r =
                (accent[0] as f32 * (0.35 + ny * 0.55 + wave) + ring * 220.0).clamp(18.0, 255.0);
            let g = (accent[1] as f32 * (0.30 + nx * 0.60 + wave * 0.7) + ring * 220.0)
                .clamp(18.0, 255.0);
            let b = (accent[2] as f32 * (0.45 + (1.0 - ny) * 0.5 + wave * 0.9) + ring * 240.0)
                .clamp(28.0, 255.0);

            let idx = ((y * size + x) * 4) as usize;
            buf[idx] = r as u8;
            buf[idx + 1] = g as u8;
            buf[idx + 2] = b as u8;
            buf[idx + 3] = 255;
        }
    }
    RgbaFrame::new(size, size, buf)
}

pub fn generate_camera_frame(
    width: u32,
    height: u32,
    seq: u64,
    is_front_door: bool,
    visitor_alert: bool,
    _label: &str,
) -> RgbaFrame {
    let mut buf = vec![0u8; (width * height * 4) as usize];
    let t = seq as f32 * 0.12;
    let aspect = width as f32 / height.max(1) as f32;

    for y in 0..height {
        let ny = y as f32 / height as f32;
        for x in 0..width {
            let nx = x as f32 / width as f32;

            let (mut r, mut g, mut b) = if is_front_door {
                // Warm architectural entryway / bedroom-style plaster wall + Edison lamp + oak console
                let wall_shade = 198.0 - nx * 36.0 - ny * 22.0;
                let mut cr = wall_shade + 8.0;
                let mut cg = wall_shade + 5.0;
                let mut cb = wall_shade + 2.0;

                if ny > 0.74 {
                    let floor_d = (ny - 0.74) / 0.26;
                    cr = 158.0 - floor_d * 28.0;
                    cg = 136.0 - floor_d * 26.0;
                    cb = 112.0 - floor_d * 24.0;
                }

                if nx > 0.66 && nx < 0.93 && ny > 0.56 && ny < 0.88 {
                    cr = 212.0;
                    cg = 205.0;
                    cb = 196.0;
                    if ny > 0.61 && ny < 0.72 && nx > 0.69 && nx < 0.90 {
                        cr = 192.0;
                        cg = 160.0;
                        cb = 126.0;
                    }
                }

                if nx < 0.52 && ny > 0.48 && ny < 0.82 {
                    cr = 52.0 + ny * 45.0;
                    cg = 78.0 + ny * 48.0;
                    cb = 114.0 + ny * 48.0;
                }
                if nx < 0.56 && ny > 0.64 {
                    cr = 228.0 - (ny - 0.64) * 40.0;
                    cg = 226.0 - (ny - 0.64) * 40.0;
                    cb = 224.0 - (ny - 0.64) * 38.0;
                }

                // Lamp stem + warm Edison bulb glow at (0.82, 0.34)
                if (nx - 0.85).abs() < 0.007 && ny > 0.26 && ny < 0.56 {
                    cr = 38.0;
                    cg = 36.0;
                    cb = 36.0;
                }
                let lx = (nx - 0.82) * aspect;
                let ly = ny - 0.34;
                let lamp_glow = (0.020 / (lx * lx + ly * ly + 0.012)).min(1.5);
                cr += lamp_glow * 78.0;
                cg += lamp_glow * 48.0;
                cb += lamp_glow * 12.0;

                (cr, cg, cb)
            } else {
                // Sunlit modern living room / garden view with light oak floor, sofa, & swaying plant
                let sunlight = (nx * 42.0 - ny * 18.0).max(-15.0);
                let mut cr = 206.0 + sunlight * 0.7;
                let mut cg = 205.0 + sunlight * 0.7;
                let mut cb = 198.0 + sunlight * 0.6;

                if ny > 0.70 {
                    let grain = ((ny * 90.0 + nx * 12.0).sin() * 4.0).abs();
                    cr = 204.0 - (ny - 0.70) * 35.0 - grain;
                    cg = 186.0 - (ny - 0.70) * 35.0 - grain;
                    cb = 158.0 - (ny - 0.70) * 32.0 - grain;
                }

                if nx > 0.28 && nx < 0.82 && ny > 0.44 && ny < 0.73 {
                    let shade = if ny < 0.58 { 136.0 } else { 118.0 };
                    cr = shade;
                    cg = shade + 3.0;
                    cb = shade + 10.0;
                }

                if nx > 0.42 && nx < 0.72 && ny > 0.66 && ny < 0.78 {
                    cr = if ny < 0.71 { 238.0 } else { 182.0 };
                    cg = if ny < 0.71 { 236.0 } else { 142.0 };
                    cb = if ny < 0.71 { 234.0 } else { 98.0 };
                }

                // Terracotta planter + radial green palm fronds on left
                if nx > 0.13 && nx < 0.20 && ny > 0.59 && ny < 0.72 {
                    cr = 178.0;
                    cg = 108.0;
                    cb = 72.0;
                }
                let sway = (t * 0.9 + ny * 4.0).sin() * 0.008;
                let pdx = (nx - (0.165 + sway)) * aspect;
                let pdy = ny - 0.58;
                let dist = (pdx * pdx + pdy * pdy).sqrt();
                if pdy < 0.02 && dist > 0.02 && dist < 0.36 {
                    let angle = pdy.atan2(pdx);
                    let frond = (angle * 11.0).sin();
                    if frond > 0.32 {
                        cr = 58.0 + dist * 45.0;
                        cg = 116.0 + dist * 55.0;
                        cb = 54.0 + dist * 30.0;
                    }
                }

                (cr, cg, cb)
            };

            if visitor_alert {
                let vx = 0.50 + (t * 0.7).sin() * 0.010;
                let head_dx = (nx - vx) * aspect;
                let head_dy = ny - 0.34;
                let body_dx = (nx - vx) * aspect * 0.68;
                let body_dy = (ny - 0.68) * 0.78;
                if (head_dx * head_dx + head_dy * head_dy) < 0.009
                    || (ny > 0.45 && (body_dx * body_dx + body_dy * body_dy) < 0.026)
                {
                    r = 54.0;
                    g = 68.0;
                    b = 88.0;
                }

                let pulse = (t * 3.2).sin() * 0.5 + 0.5;
                if x < 5 || x >= width - 5 || y < 5 || y >= height - 5 {
                    r = 50.0;
                    g = 215.0;
                    b = 75.0 + pulse * 45.0;
                }
            }

            let idx = ((y * width + x) * 4) as usize;
            buf[idx] = r.clamp(0.0, 255.0) as u8;
            buf[idx + 1] = g.clamp(0.0, 255.0) as u8;
            buf[idx + 2] = b.clamp(0.0, 255.0) as u8;
            buf[idx + 3] = 255;
        }
    }

    RgbaFrame::new(width, height, buf)
}
