use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use homeview_audio::chime::ChimePlayer;
use homeview_climate::weather_api::WeatherServiceHandle;
use homeview_core::accounts::{
    AccountStore, IntegrationApp, PairingSession, SystemPreferences, TempUnit,
};
use homeview_core::config::HomeviewConfig;
use homeview_core::events::{EventBus, HomeCommand, HomeEvent};
use homeview_core::models::{
    DoorbellAlert, HomeStateSnapshot, HvacMode, RgbaFrame, TransportAction, TransportState,
};
use homeview_core::prefs_store::PersistedPrefs;
use homeview_core::qr_portal::{detect_lan_ipv4, DEFAULT_PORTAL_PORT};
use homeview_core::secrets::Secrets;
use homeview_core::setup::{FoundDevice, LinkStatus, SetupState};
use homeview_core::simulator::{build_initial_snapshot, spawn_simulator};
use homeview_core::weather::{build_simulated_weather, build_simulated_weather_at, SavedLocation};
use homeview_hub::{spawn_live_hub, HubPaths};
use iced::keyboard;
use iced::widget::{container, image, mouse_area, shader, stack, Space};
use iced::{Background, Color, Element, Length, Subscription, Task, Theme, Vector};
use tokio::sync::broadcast;

use crate::backlight::BacklightController;
use crate::theme::UiAccessSettings;
use crate::views;
use crate::views::dashboard::WeatherAvailability;
use crate::views::keyboard::{KeyPress, KeyboardState, KeyboardTarget, KeyboardUi};
use crate::views::settings_screen::SettingsPane;
use crate::widgets::aura_background::HomePodAura;
use crate::widgets::motion::transformed;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ActiveScreen {
    #[default]
    Home,
    Weather,
    Settings,
}

#[derive(Debug, Clone)]
pub enum ActiveModal {
    None,
    LightsOverview,
    LightDetail(String),
    SonosDetail,
    SpotifyDrawer,
    Cameras,
}

#[derive(Debug, Clone)]
pub enum Message {
    NoOp,
    Tick(Instant),
    WindowResized(iced::Size),
    /// An event from the device hub, the weather service or the phone setup page.
    Home(HomeEvent),
    /// The event channel overflowed and dropped events.
    BusLagged,
    /// Any press anywhere; keeps the screen awake.
    UserActivity,
    /// A press on the dimmed screen; wakes it without activating what was underneath.
    WakeScreen,
    OpenKeyboard(KeyboardTarget),
    KeyboardKey(KeyPress),
    KeyPressed(keyboard::Key),
    EscapePressed,

    // Lighting
    OpenLightsOverview,
    ToggleLight(String),
    SetRoomPower(String, bool),
    OpenLightModal(String),
    SetLightBrightness(String, u8),
    SetLightKelvin(String, u16),
    SetLightRgb(String, [u8; 3]),

    // Sonos & Spotify
    OpenSonosModal,
    SetSonosVolume(u8),
    ToggleSonosMute(bool),
    SeekSonos(u32),
    SonosTransport(TransportAction),
    OpenSpotifyDrawer,
    SpotifySearchChanged(String),
    PlaySpotifyPlaylist(String),
    PlaySpotifyTrack(String),

    // Cameras & Doorbell
    OpenCameras,
    /// Shows one camera live, or goes back to the overview (`None`).
    WatchCamera(Option<String>),
    TestDoorbell,
    ToggleHoldDoorbell,
    MuteDoorbellChime,
    DismissDoorbell,

    // Climate & Thermostat
    SetTargetTemp(f32),
    AdjustTargetTemp(f32),
    SetHvacMode(HvacMode),

    // Fullscreen 1:1 Apple Weather App
    OpenWeatherApp,
    CloseWeatherApp,
    SelectWeatherCity(SavedLocation),
    RemoveWeatherCity(String),
    ToggleWeatherCityEdit,
    WeatherCitySearchChanged(String),

    // Fullscreen Apple iPadOS Settings & Accounts
    OpenSettings,
    OpenSettingsPane(SettingsPane),
    OpenAppSettings(IntegrationApp),
    CloseSettings,
    SelectSettingsPane(SettingsPane),
    SettingsSearchChanged(String),
    RefreshPairingQr(IntegrationApp),
    StartDiscovery(IntegrationApp),
    ChooseFoundDevice(IntegrationApp, FoundDevice),
    CancelSetup(IntegrationApp),
    RequestSignOut(IntegrationApp),
    CancelSignOut,
    ConfirmSignOut(IntegrationApp),

    // System Preferences & Quick Jumps from Settings
    ToggleUse24hTime,
    SetTempUnit(TempUnit),
    SetDisplayBrightness(u8),
    SetIdleDimSeconds(u64),
    ToggleChimeEnabled,
    SetChimeVolume(u8),
    PreviewChimeSound,
    ToggleReduceMotion,
    ToggleHighContrast,
    ToggleLargeText,
    OpenLightsFromSettings,
    OpenSpotifyFromSettings,
    OpenSonosFromSettings,
    OpenEufyFromSettings,

    CloseModal,
    DismissToast,
    ScreenshotCaptured(String, iced::window::Screenshot),
}

/// A short message shown at the top of the screen when something did not work.
#[derive(Debug, Clone)]
pub struct Toast {
    pub title: String,
    pub message: String,
    shown_at: Instant,
}

/// Command-line switches that change what the app shows.
#[derive(Debug, Clone, Default)]
pub struct RunFlags {
    /// `--capture FILE`: save one picture of the real screen after a few seconds and exit.
    pub capture: Option<String>,
    /// `--demo`: show a sample home instead of connecting to real devices. Nothing is saved.
    pub demo: bool,
    /// `--osk` / `--no-osk`: force the on-screen keyboard on or off. Unset means automatic.
    pub osk: Option<bool>,
    /// `--start-screen weather|settings`: open on that screen instead of Home.
    pub start_screen: Option<ActiveScreen>,
}

#[derive(Debug, Clone, Default)]
pub struct SmokeTestPlan {
    pub enabled: bool,
    pub output_dir: String,
    /// `--smoke-only TEXT`: capture only the stages whose names contain TEXT.
    pub only: Option<String>,
    pub stage: u8,
    pub wait_until_frame: u64,
    /// The first stage has been set up.
    pub started: bool,
    /// The stage put a doorbell alert on screen itself; the sample home must not clear it.
    pub holds_doorbell: bool,
}

pub struct HomeviewApp {
    bus: EventBus,
    /// Taken by the event subscription the first time it runs.
    bus_rx: Arc<Mutex<Option<broadcast::Receiver<HomeEvent>>>>,
    chime_player: ChimePlayer,
    backlight: BacklightController,
    weather_service: WeatherServiceHandle,

    snapshot: HomeStateSnapshot,
    album_art_handle: Option<image::Handle>,
    /// Small playlist and track covers, by the address they were loaded from.
    cover_handles: HashMap<String, image::Handle>,
    camera_handles: HashMap<String, image::Handle>,
    active_doorbell: Option<DoorbellAlert>,
    doorbell_timer_held: bool,

    active_screen: ActiveScreen,
    active_modal: ActiveModal,
    weather_search_query: String,
    weather_search_results: Vec<SavedLocation>,
    /// True from a keystroke in the city search until its results arrive.
    weather_search_pending: bool,
    /// True while the city pills on the Weather screen show their remove buttons.
    weather_editing_cities: bool,
    settings_pane: SettingsPane,
    settings_search: String,
    accounts: AccountStore,
    qr_sessions: HashMap<IntegrationApp, (PairingSession, image::Handle)>,
    /// The integration the phone setup page is open for; `None` means the page is closed.
    pairing_target: Option<IntegrationApp>,
    /// Where each integration's search or connection attempt has got to.
    setup: HashMap<IntegrationApp, SetupState>,
    /// The camera being watched live in the camera sheet; `None` shows the overview.
    watched_camera: Option<String>,
    toast: Option<Toast>,
    /// 0.0 (hidden) to 1.0 (shown) for the banner, before easing.
    toast_anim: f32,
    /// The screen being left, while the change of screen is animating.
    leaving_screen: Option<ActiveScreen>,
    /// 0.0 to 1.0 through the change of screen, before easing.
    screen_anim: f32,
    /// 0.0 to 1.0 as a newly chosen Settings pane settles into place, before easing.
    pane_anim: f32,
    confirm_sign_out: Option<IntegrationApp>,
    prefs: SystemPreferences,
    /// Last preferences written to disk, to detect changes worth saving.
    persisted: PersistedPrefs,
    /// False until the weather service has reported its city list for the first time.
    weather_synced: bool,
    flags: RunFlags,

    spotify_search: String,
    access: UiAccessSettings,

    /// 0.0 (closed) to 1.0 (open) for the sheet on screen, before easing.
    modal_anim: f32,
    /// The sheet is animating shut; it is removed when `modal_anim` reaches zero.
    modal_closing: bool,
    /// Whether the simulator has been asked to produce camera preview frames.
    camera_preview_on: bool,
    /// The on-screen keyboard is in use (default on Linux kiosks, or `--osk`).
    osk_enabled: bool,
    osk: KeyboardState,
    /// Current window size in logical pixels, for layouts that scale with the screen.
    viewport: iced::Size,
    last_tick: Instant,
    frame_count: u64,
    shader_time: f32,
    current_palette: [[f32; 3]; 3],
    alert_mix: f32,
    smoke_test: SmokeTestPlan,
    /// The sample home each screenshot stage starts from.
    smoke_base: Option<(HomeStateSnapshot, AccountStore, Option<image::Handle>)>,
}

impl HomeviewApp {
    pub fn boot(
        cfg: HomeviewConfig,
        smoke_test: SmokeTestPlan,
        flags: RunFlags,
    ) -> (Self, Task<Message>) {
        let (bus, cmd_rx) = EventBus::new();
        let bus_rx = Arc::new(Mutex::new(Some(bus.subscribe())));
        let lan_ip = detect_lan_ipv4();
        let portal_port = DEFAULT_PORTAL_PORT;

        // Saved preferences win over the config file; the config only supplies first-run values.
        let prefs_path = Path::new(PersistedPrefs::DEFAULT_PATH);
        let has_saved_prefs = !smoke_test.enabled && prefs_path.exists();
        let persisted = if has_saved_prefs {
            PersistedPrefs::load(prefs_path)
        } else {
            PersistedPrefs::default()
        };
        let mut prefs = persisted.system.clone();
        if !has_saved_prefs {
            prefs.chime_enabled = cfg.audio.chime.enabled;
            prefs.chime_volume_percent =
                (cfg.audio.chime.volume.clamp(0.0, 1.0) * 100.0).round() as u8;
            prefs.idle_dim_seconds = cfg.display.idle_dim_seconds;
        }
        prefs.lan_ip = lan_ip.clone();
        prefs.portal_port = portal_port;

        let chime_player = ChimePlayer::spawn(cfg.audio.chime.clone());
        // Screenshot runs must stay silent.
        chime_player.set_enabled(prefs.chime_enabled && !smoke_test.enabled);
        chime_player.set_volume(prefs.chime_volume_percent as f32 / 100.0);

        let mut backlight =
            BacklightController::new(&cfg.display.backlight_sysfs_path, prefs.idle_dim_seconds);
        backlight.set_brightness_percent(prefs.brightness_percent);

        // The demo (and screenshot runs, which use it) never reads or writes the real setup.
        let demo = flags.demo || smoke_test.enabled;
        let accounts_path = Path::new(AccountStore::DEFAULT_PATH);
        let initial_accounts = if demo {
            let mut sample = AccountStore::default();
            sample.set_account(IntegrationApp::Spotify.sample_connected_account());
            sample.set_account(IntegrationApp::Sonos.sample_connected_account());
            sample.set_account(IntegrationApp::PhilipsHue.sample_connected_account());
            sample
        } else {
            AccountStore::load_or_seed(accounts_path, false)
        };

        let presets = SavedLocation::default_presets();
        let mut initial_snapshot = if demo {
            let mut sample = build_initial_snapshot(&cfg);
            for app in IntegrationApp::ALL {
                if initial_accounts.is_connected(app) {
                    sample.links.insert(app, LinkStatus::Online);
                }
            }
            sample
        } else {
            HomeStateSnapshot::empty(&cfg.climate, build_simulated_weather(&presets[0], &presets))
        };
        if smoke_test.enabled {
            initial_snapshot.weather =
                build_simulated_weather_at(&presets[0], &presets, smoke_clock(14, 10));
        }
        let initial_palette = initial_snapshot.sonos.palette;
        let album_art_handle = initial_snapshot
            .sonos
            .album_art
            .as_ref()
            .map(|f| rgba_to_rounded_handle(f, 22.0));

        let fullscreen = cfg.display.fullscreen;
        let viewport = iced::Size::new(cfg.display.width as f32, cfg.display.height as f32);
        let weather_service = WeatherServiceHandle::spawn(
            bus.clone(),
            !smoke_test.enabled,
            persisted.weather_cities.clone(),
            persisted.active_city.clone(),
        );
        let shared_accounts = Arc::new(Mutex::new(initial_accounts.clone()));
        if demo {
            spawn_simulator(cfg, bus.clone(), cmd_rx, shared_accounts, None, lan_ip);
        } else {
            let paths = HubPaths {
                accounts: Some(PathBuf::from(AccountStore::DEFAULT_PATH)),
                secrets: Some(PathBuf::from(Secrets::DEFAULT_PATH)),
            };
            spawn_live_hub(cfg, bus.clone(), cmd_rx, shared_accounts, paths, lan_ip);
        }

        let now = Instant::now();
        let app = Self {
            bus,
            bus_rx,
            chime_player,
            backlight,
            weather_service,
            snapshot: initial_snapshot,
            album_art_handle,
            cover_handles: HashMap::new(),
            camera_handles: HashMap::new(),
            active_doorbell: None,
            doorbell_timer_held: false,
            active_screen: flags.start_screen.unwrap_or(ActiveScreen::Home),
            active_modal: ActiveModal::None,
            weather_search_query: String::new(),
            weather_search_results: Vec::new(),
            weather_search_pending: false,
            weather_editing_cities: false,
            settings_pane: SettingsPane::General,
            settings_search: String::new(),
            accounts: initial_accounts,
            qr_sessions: HashMap::new(),
            pairing_target: None,
            setup: HashMap::new(),
            watched_camera: None,
            toast: None,
            toast_anim: 0.0,
            leaving_screen: None,
            screen_anim: 1.0,
            pane_anim: 1.0,
            confirm_sign_out: None,
            prefs,
            spotify_search: String::new(),
            access: UiAccessSettings {
                reduce_motion: persisted.reduce_motion,
                high_contrast: persisted.high_contrast,
                large_text: persisted.large_text,
                ..UiAccessSettings::default()
            },
            persisted,
            weather_synced: false,
            osk_enabled: flags.osk.unwrap_or(cfg!(target_os = "linux")),
            flags,
            modal_anim: 0.0,
            modal_closing: false,
            camera_preview_on: false,
            osk: KeyboardState::default(),
            viewport,
            last_tick: now,
            frame_count: 0,
            shader_time: 0.0,
            current_palette: initial_palette,
            alert_mix: 0.0,
            smoke_test,
            smoke_base: None,
        };

        let init_task = if fullscreen {
            iced::window::get_latest()
                .and_then(|id| iced::window::change_mode(id, iced::window::Mode::Fullscreen))
        } else {
            Task::none()
        };

        (app, init_task)
    }

    pub fn title(&self) -> String {
        "Homeview".to_string()
    }

    pub fn theme(&self) -> Theme {
        Theme::Dark
    }

    /// The sample home is showing: --demo, or a screenshot run.
    fn is_demo(&self) -> bool {
        self.flags.demo || self.smoke_test.enabled
    }

    /// Whether there is a real forecast to show.
    fn weather_availability(&self) -> WeatherAvailability {
        if self.is_demo() || self.snapshot.weather.live_from_network {
            WeatherAvailability::Ready
        } else if self.weather_synced {
            WeatherAvailability::Unavailable
        } else {
            WeatherAvailability::Loading
        }
    }

    /// True when animation should jump straight to its end state.
    fn motion_is_instant(&self) -> bool {
        self.access.reduce_motion || self.smoke_test.enabled
    }

    /// True while something on screen is mid-transition and needs full frame rate.
    fn is_transitioning(&self) -> bool {
        let modal_open = !matches!(self.active_modal, ActiveModal::None) && !self.modal_closing;
        let modal_target = if modal_open { 1.0 } else { 0.0 };
        let alert_target = if self.active_doorbell.is_some() {
            1.0
        } else {
            0.0
        };
        let palette_moving = self
            .current_palette
            .iter()
            .flatten()
            .zip(self.snapshot.sonos.palette.iter().flatten())
            .any(|(now, target)| (now - target).abs() >= SETTLED);

        let toast_target = if self.toast_is_showing() { 1.0 } else { 0.0 };

        (self.modal_anim - modal_target).abs() > f32::EPSILON
            || self.leaving_screen.is_some()
            || self.pane_anim < 1.0
            || (self.toast_anim - toast_target).abs() > f32::EPSILON
            || (self.alert_mix - alert_target).abs() >= SETTLED
            || palette_moving
    }

    /// True while a banner should be on screen (it hides itself after a few seconds).
    fn toast_is_showing(&self) -> bool {
        self.toast
            .as_ref()
            .is_some_and(|toast| toast.shown_at.elapsed() < TOAST_VISIBLE)
    }

    /// True while a spinner is turning somewhere on screen.
    fn spinner_is_visible(&self) -> bool {
        use homeview_core::models::FeedState;
        // The doorbell screen pulses, whatever screen it is covering.
        if self.active_doorbell.is_some() {
            return true;
        }
        match self.active_screen {
            ActiveScreen::Settings => {
                let connecting = IntegrationApp::ALL
                    .into_iter()
                    .any(|app| self.snapshot.link(app) == LinkStatus::Connecting);
                // The selected integration's QR code has been asked for and is on its way.
                let awaiting_code = self
                    .pairing_target
                    .is_some_and(|app| !self.qr_sessions.contains_key(&app));
                connecting || awaiting_code || self.setup.values().any(SetupState::is_busy)
            }
            ActiveScreen::Weather => self.weather_search_pending,
            ActiveScreen::Home => {
                let searching_music = matches!(self.active_modal, ActiveModal::SpotifyDrawer)
                    && self.snapshot.spotify.searching;
                let camera_waking = (matches!(self.active_modal, ActiveModal::Cameras)
                    || self.active_doorbell.is_some())
                    && self
                        .snapshot
                        .cameras
                        .iter()
                        .any(|c| c.feed == FeedState::Connecting);
                let forecast_loading = self.weather_availability() == WeatherAvailability::Loading;
                searching_music || camera_waking || forecast_loading
            }
        }
    }
    /// How often the frame clock ticks. Events from devices and touches redraw on their own,
    /// so the clock only has to be fast while something is animating.
    fn tick_interval(&self) -> Duration {
        let ms = if self.smoke_test.enabled || self.is_transitioning() {
            16
        } else if self.spinner_is_visible() {
            33
        } else if self.toast.is_some() {
            // Only needs to notice when the banner's time is up.
            250
        } else if self.backlight.is_dimmed() {
            1000
        } else if self.access.reduce_motion || self.active_screen == ActiveScreen::Settings {
            // Nothing moves here; the clock only needs to notice the minute changing.
            500
        } else {
            // Ambient sky and aura shaders.
            33
        };
        Duration::from_millis(ms)
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let frames = iced::time::every(self.tick_interval()).map(Message::Tick);
        let keys = keyboard::on_key_press(|key, _modifiers| Some(Message::KeyPressed(key)));
        let activity = iced::event::listen_with(|event, _status, _window| match event {
            iced::Event::Mouse(iced::mouse::Event::ButtonPressed(_))
            | iced::Event::Touch(iced::touch::Event::FingerPressed { .. }) => {
                Some(Message::UserActivity)
            }
            _ => None,
        });

        // Device, weather and pairing events arrive as messages the moment they are published.
        let bus_rx = Arc::clone(&self.bus_rx);
        let bus_events = Subscription::run_with_id(
            "homeview-bus",
            iced::stream::channel(256, move |mut output| async move {
                use iced::futures::SinkExt;
                let receiver = bus_rx.lock().ok().and_then(|mut slot| slot.take());
                if let Some(mut events) = receiver {
                    loop {
                        match events.recv().await {
                            Ok(event) => {
                                if output.send(Message::Home(event)).await.is_err() {
                                    break;
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                                // Some events were dropped; ask for the full state again.
                                tracing::warn!("UI missed {skipped} bus events; resyncing");
                                if output.send(Message::BusLagged).await.is_err() {
                                    break;
                                }
                            }
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
                std::future::pending::<()>().await;
            }),
        );
        let resizes = iced::window::resize_events().map(|(_id, size)| Message::WindowResized(size));
        Subscription::batch([frames, keys, resizes, activity, bus_events])
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let is_tick = matches!(message, Message::Tick(_));
        let screen_before = self.active_screen;
        let task = self.handle_message(message);
        self.sync_pairing_portal();

        if self.active_screen != screen_before && !self.motion_is_instant() {
            self.leaving_screen = Some(screen_before);
            self.screen_anim = 0.0;
        }

        // Camera preview frames are only generated while something is showing them.
        let wants_preview =
            matches!(self.active_modal, ActiveModal::Cameras) || self.active_doorbell.is_some();
        if wants_preview != self.camera_preview_on {
            self.camera_preview_on = wants_preview;
            self.bus
                .send_command(HomeCommand::SetCameraPreview(wants_preview));
        }

        // The keyboard goes away with the field it was typing into.
        if let Some(target) = self.osk.target {
            let field_visible = self.active_doorbell.is_none()
                && match target {
                    KeyboardTarget::SpotifySearch => {
                        self.active_screen == ActiveScreen::Home
                            && matches!(self.active_modal, ActiveModal::SpotifyDrawer)
                            && !self.modal_closing
                    }
                    KeyboardTarget::SettingsSearch => self.active_screen == ActiveScreen::Settings,
                    KeyboardTarget::WeatherCity => self.active_screen == ActiveScreen::Weather,
                };
            if !field_visible {
                self.osk.target = None;
            }
        }
        if is_tick && self.frame_count % 30 == 0 {
            self.save_prefs_if_changed();
        }
        task
    }

    /// Opens the LAN pairing portal only while a setup screen is showing, and closes it
    /// (invalidating every code) as soon as the user leaves.
    fn sync_pairing_portal(&mut self) {
        let desired = match (self.active_screen, self.settings_pane) {
            // WiZ keeps its page after setup too: that is where lights are named.
            (ActiveScreen::Settings, SettingsPane::App(app))
                if !self.accounts.is_connected(app) || app == IntegrationApp::Wiz =>
            {
                Some(app)
            }
            _ => None,
        };
        if desired == self.pairing_target {
            return;
        }

        let was_open = self.pairing_target.is_some();
        self.pairing_target = desired;
        match desired {
            Some(app) => {
                // Screenshot runs draw the QR but never open a network port.
                if !was_open && !self.smoke_test.enabled {
                    self.bus
                        .send_command(HomeCommand::SetPairingPortalActive(true));
                }
                self.bus.send_command(HomeCommand::RefreshPairingQr { app });
            }
            None => {
                self.bus
                    .send_command(HomeCommand::SetPairingPortalActive(false));
                self.qr_sessions.clear();
            }
        }
    }

    fn current_prefs(&self) -> PersistedPrefs {
        // Until the weather service has reported, keep the city list that was loaded from disk.
        let (weather_cities, active_city) = if self.weather_synced {
            (
                self.snapshot.weather.saved_locations.clone(),
                Some(self.snapshot.weather.location.name.clone()),
            )
        } else {
            (
                self.persisted.weather_cities.clone(),
                self.persisted.active_city.clone(),
            )
        };
        PersistedPrefs {
            system: self.prefs.clone(),
            reduce_motion: self.access.reduce_motion,
            high_contrast: self.access.high_contrast,
            large_text: self.access.large_text,
            weather_cities,
            active_city,
        }
    }

    fn save_prefs_if_changed(&mut self) {
        if self.smoke_test.enabled {
            return;
        }
        let current = self.current_prefs();
        if current == self.persisted {
            return;
        }
        // Remember the attempt either way, so a read-only disk logs once per change rather than
        // twice a second.
        if let Err(err) = current.save(Path::new(PersistedPrefs::DEFAULT_PATH)) {
            tracing::warn!("Could not save preferences: {err:#}");
        }
        self.persisted = current;
    }

    fn open_modal(&mut self, modal: ActiveModal) {
        self.modal_closing = false;
        self.active_modal = modal;
    }

    /// Starts the closing animation, or closes at once when motion is reduced.
    fn close_modal(&mut self) {
        if self.motion_is_instant() || self.modal_anim <= 0.0 {
            self.active_modal = ActiveModal::None;
            self.modal_closing = false;
        } else {
            self.modal_closing = true;
        }
    }

    fn set_spotify_query(&mut self, query: String) {
        self.bus.send_command(HomeCommand::SearchSpotify {
            query: query.clone(),
        });
        self.spotify_search = query;
    }

    fn set_weather_query(&mut self, query: String) {
        self.weather_search_results.clear();
        self.weather_search_pending = query.trim().chars().count() >= 2;
        self.weather_search_query = query.clone();
        self.weather_service.search_city(query);
    }

    /// Applies a key from the on-screen (or hardware) keyboard to the field being edited.
    fn type_key(&mut self, key: KeyPress) -> Task<Message> {
        let Some(target) = self.osk.target else {
            return Task::none();
        };
        let mut text = match target {
            KeyboardTarget::SpotifySearch => self.spotify_search.clone(),
            KeyboardTarget::SettingsSearch => self.settings_search.clone(),
            KeyboardTarget::WeatherCity => self.weather_search_query.clone(),
        };
        let before = text.clone();
        if views::keyboard::apply_key(&mut self.osk, &mut text, key) {
            self.osk.target = None;
        }
        if text != before {
            match target {
                KeyboardTarget::SpotifySearch => self.set_spotify_query(text),
                KeyboardTarget::SettingsSearch => self.settings_search = text,
                KeyboardTarget::WeatherCity => self.set_weather_query(text),
            }
        }
        Task::none()
    }

    fn handle_message(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::NoOp => {}
            Message::WindowResized(size) => self.viewport = size,
            Message::EscapePressed => {
                self.backlight.record_activity();
                if self.osk.target.is_some() {
                    self.osk.target = None;
                } else if self.active_doorbell.is_some() {
                    self.chime_player.stop();
                    self.doorbell_timer_held = false;
                    self.bus.send_command(HomeCommand::DismissDoorbell);
                } else if !matches!(self.active_modal, ActiveModal::None) {
                    self.active_modal = ActiveModal::None;
                } else if self.active_screen != ActiveScreen::Home {
                    self.confirm_sign_out = None;
                    self.weather_search_results.clear();
                    self.active_screen = ActiveScreen::Home;
                }
            }
            Message::Tick(now) => {
                let dt = now
                    .saturating_duration_since(self.last_tick)
                    .as_secs_f32()
                    .clamp(0.0, 0.1);
                self.last_tick = now;
                self.backlight.poll_idle();

                // The ambient shaders hold still while the screen is dimmed.
                if !self.backlight.is_dimmed() {
                    // Wrapped so the clock keeps its precision however long the display
                    // stays on; the background makes one small jump every six hours.
                    self.shader_time = (self.shader_time + dt) % SHADER_CLOCK_WRAP_SECS;
                }

                let instant = self.motion_is_instant();

                // Background palette follows the album art.
                let target = self.snapshot.sonos.palette;
                let lerp = if instant { 1.0 } else { (dt * 3.2).min(1.0) };
                for c in 0..3 {
                    for ch in 0..3 {
                        let delta = target[c][ch] - self.current_palette[c][ch];
                        self.current_palette[c][ch] = if delta.abs() < SETTLED {
                            target[c][ch]
                        } else {
                            self.current_palette[c][ch] + delta * lerp
                        };
                    }
                }

                // Doorbell glow.
                let alert_target = if self.active_doorbell.is_some() {
                    1.0
                } else {
                    0.0
                };
                let alert_delta = alert_target - self.alert_mix;
                self.alert_mix = if instant || alert_delta.abs() < SETTLED {
                    alert_target
                } else {
                    self.alert_mix + alert_delta * (dt * 6.0).min(1.0)
                };

                // Sheets rise in over SHEET_OPEN_SECS and drop away a little faster.
                if matches!(self.active_modal, ActiveModal::None) {
                    self.modal_anim = 0.0;
                    self.modal_closing = false;
                } else if self.modal_closing {
                    self.modal_anim = if instant {
                        0.0
                    } else {
                        (self.modal_anim - dt / SHEET_CLOSE_SECS).max(0.0)
                    };
                    if self.modal_anim <= 0.0 {
                        self.active_modal = ActiveModal::None;
                        self.modal_closing = false;
                    }
                } else {
                    self.modal_anim = if instant {
                        1.0
                    } else {
                        (self.modal_anim + dt / SHEET_OPEN_SECS).min(1.0)
                    };
                }

                // The new screen slides in over the old one.
                if self.leaving_screen.is_some() {
                    self.screen_anim = if instant {
                        1.0
                    } else {
                        (self.screen_anim + dt / SCREEN_PUSH_SECS).min(1.0)
                    };
                    if self.screen_anim >= 1.0 {
                        self.leaving_screen = None;
                    }
                }

                self.pane_anim = if instant {
                    1.0
                } else {
                    (self.pane_anim + dt / PANE_SETTLE_SECS).min(1.0)
                };

                // The banner drops in, stays a few seconds, and lifts away.
                let toast_target = if self.toast_is_showing() { 1.0 } else { 0.0 };
                self.toast_anim = if instant {
                    toast_target
                } else if toast_target > self.toast_anim {
                    (self.toast_anim + dt / TOAST_MOVE_SECS).min(1.0)
                } else {
                    (self.toast_anim - dt / TOAST_MOVE_SECS).max(0.0)
                };
                if self.toast_anim <= 0.0 && !self.toast_is_showing() {
                    self.toast = None;
                }

                self.frame_count = self.frame_count.saturating_add(1);
                if self.smoke_test.enabled {
                    return self.advance_smoke_test();
                }
                if self.frame_count == CAPTURE_AFTER_FRAMES {
                    if let Some(path) = self.flags.capture.clone() {
                        return capture_window_png(path);
                    }
                }
            }
            Message::Home(event) => self.apply_home_event(event),
            Message::BusLagged => self.bus.send_command(HomeCommand::RequestSnapshot),
            Message::UserActivity => self.backlight.record_activity(),
            Message::WakeScreen => self.backlight.wake_immediately(),
            Message::OpenKeyboard(target) => {
                self.backlight.record_activity();
                self.osk = KeyboardState {
                    target: Some(target),
                    ..KeyboardState::default()
                };
            }
            Message::KeyboardKey(key) => {
                self.backlight.record_activity();
                return self.type_key(key);
            }
            Message::KeyPressed(key) => {
                use keyboard::key::Named;
                match key {
                    keyboard::Key::Named(Named::Escape) => {
                        return self.handle_message(Message::EscapePressed);
                    }
                    // Hardware keys also drive the on-screen keyboard's field while it is open.
                    _ if self.osk.target.is_none() => {}
                    keyboard::Key::Named(Named::Backspace) => {
                        return self.type_key(KeyPress::Backspace);
                    }
                    keyboard::Key::Named(Named::Space) => return self.type_key(KeyPress::Space),
                    keyboard::Key::Named(Named::Enter) => return self.type_key(KeyPress::Done),
                    keyboard::Key::Character(text) => {
                        self.osk.shift = false;
                        let mut task = Task::none();
                        for c in text.chars().filter(|c| !c.is_control()) {
                            task = self.type_key(KeyPress::Char(c));
                        }
                        return task;
                    }
                    _ => {}
                }
            }
            Message::OpenLightsOverview => {
                self.backlight.record_activity();
                self.open_modal(ActiveModal::LightsOverview);
            }
            Message::ToggleLight(id) => {
                self.backlight.record_activity();
                self.bus.send_command(HomeCommand::ToggleLight { id });
            }
            Message::SetRoomPower(room, on) => {
                self.backlight.record_activity();
                self.bus
                    .send_command(HomeCommand::SetRoomPower { room, on });
            }
            Message::OpenLightModal(id) => {
                self.backlight.record_activity();
                self.open_modal(ActiveModal::LightDetail(id));
            }
            Message::SetLightBrightness(id, brightness) => {
                self.backlight.record_activity();
                self.bus
                    .send_command(HomeCommand::SetLightBrightness { id, brightness });
            }
            Message::SetLightKelvin(id, kelvin) => {
                self.backlight.record_activity();
                self.bus
                    .send_command(HomeCommand::SetLightKelvin { id, kelvin });
            }
            Message::SetLightRgb(id, rgb) => {
                self.backlight.record_activity();
                self.bus.send_command(HomeCommand::SetLightRgb { id, rgb });
            }
            Message::OpenSonosModal => {
                self.backlight.record_activity();
                self.open_modal(ActiveModal::SonosDetail);
            }
            Message::SetSonosVolume(volume) => {
                self.backlight.record_activity();
                self.bus
                    .send_command(HomeCommand::SetSonosVolume { volume });
            }
            Message::ToggleSonosMute(muted) => {
                self.backlight.record_activity();
                self.bus.send_command(HomeCommand::SetSonosMute { muted });
            }
            Message::SeekSonos(position_secs) => {
                self.backlight.record_activity();
                self.bus
                    .send_command(HomeCommand::SeekSonosPosition { position_secs });
            }
            Message::SonosTransport(action) => {
                self.backlight.record_activity();
                self.bus.send_command(HomeCommand::SonosTransport(action));
            }
            Message::OpenSpotifyDrawer => {
                self.backlight.record_activity();
                self.open_modal(ActiveModal::SpotifyDrawer);
            }
            Message::SpotifySearchChanged(q) => {
                self.backlight.record_activity();
                self.set_spotify_query(q);
            }
            Message::PlaySpotifyPlaylist(playlist_id) => {
                self.backlight.record_activity();
                self.bus
                    .send_command(HomeCommand::PlaySpotifyPlaylist { playlist_id });
            }
            Message::PlaySpotifyTrack(track_id) => {
                self.backlight.record_activity();
                self.bus
                    .send_command(HomeCommand::PlaySpotifyTrack { track_id });
            }
            Message::OpenCameras => {
                self.backlight.record_activity();
                self.watched_camera = None;
                self.open_modal(ActiveModal::Cameras);
            }
            Message::WatchCamera(camera_id) => {
                self.backlight.record_activity();
                self.watched_camera = camera_id.clone();
                self.bus
                    .send_command(HomeCommand::SelectActiveCamera { camera_id });
            }
            Message::TestDoorbell => {
                self.backlight.wake_immediately();
                self.doorbell_timer_held = false;
                self.active_modal = ActiveModal::None;
                self.bus.send_command(HomeCommand::TestDoorbell);
            }
            Message::ToggleHoldDoorbell => {
                self.backlight.record_activity();
                self.doorbell_timer_held = !self.doorbell_timer_held;
            }
            Message::MuteDoorbellChime => {
                self.backlight.record_activity();
                self.chime_player.stop();
                self.bus.send_command(HomeCommand::MuteDoorbellChime);
            }
            Message::DismissDoorbell => {
                self.backlight.record_activity();
                self.chime_player.stop();
                self.doorbell_timer_held = false;
                self.bus.send_command(HomeCommand::DismissDoorbell);
            }
            Message::SetTargetTemp(celsius) => {
                self.backlight.record_activity();
                self.bus
                    .send_command(HomeCommand::SetTargetTemperature { celsius });
            }
            Message::AdjustTargetTemp(delta) => {
                self.backlight.record_activity();
                self.bus
                    .send_command(HomeCommand::AdjustTargetTemperature { delta });
            }
            Message::SetHvacMode(mode) => {
                self.backlight.record_activity();
                self.bus.send_command(HomeCommand::SetHvacMode { mode });
            }
            Message::OpenWeatherApp => {
                self.backlight.record_activity();
                if self.weather_availability() != WeatherAvailability::Ready {
                    return Task::none();
                }
                self.active_modal = ActiveModal::None;
                self.weather_search_results.clear();
                self.active_screen = ActiveScreen::Weather;
            }
            Message::CloseWeatherApp => {
                self.backlight.record_activity();
                self.weather_search_query.clear();
                self.weather_search_pending = false;
                self.weather_editing_cities = false;
                self.weather_search_results.clear();
                self.active_screen = ActiveScreen::Home;
            }
            Message::SelectWeatherCity(loc) => {
                self.backlight.record_activity();
                self.weather_search_pending = false;
                self.weather_editing_cities = false;
                self.weather_search_query.clear();
                self.weather_search_results.clear();
                self.weather_service.select_city(loc);
            }
            Message::RemoveWeatherCity(name) => {
                self.backlight.record_activity();
                self.weather_service.remove_city(name);
            }
            Message::ToggleWeatherCityEdit => {
                self.backlight.record_activity();
                self.weather_editing_cities = !self.weather_editing_cities;
            }
            Message::WeatherCitySearchChanged(q) => {
                self.backlight.record_activity();
                self.set_weather_query(q);
            }
            Message::OpenSettings => {
                self.backlight.record_activity();
                self.active_modal = ActiveModal::None;
                self.confirm_sign_out = None;
                self.active_screen = ActiveScreen::Settings;
            }
            Message::OpenAppSettings(app) => {
                return self.handle_message(Message::OpenSettingsPane(SettingsPane::App(app)));
            }
            Message::OpenSettingsPane(pane) => {
                self.backlight.record_activity();
                self.active_modal = ActiveModal::None;
                self.confirm_sign_out = None;
                self.settings_pane = pane;
                self.active_screen = ActiveScreen::Settings;
            }
            Message::CloseSettings => {
                self.backlight.record_activity();
                self.confirm_sign_out = None;
                self.active_screen = ActiveScreen::Home;
            }
            Message::SelectSettingsPane(pane) => {
                self.backlight.record_activity();
                self.confirm_sign_out = None;
                if pane != self.settings_pane {
                    self.pane_anim = 0.0;
                }
                self.settings_pane = pane;
            }
            Message::SettingsSearchChanged(q) => {
                self.backlight.record_activity();
                self.settings_search = q;
            }
            Message::RefreshPairingQr(app) => {
                self.backlight.record_activity();
                self.bus.send_command(HomeCommand::RefreshPairingQr { app });
            }
            Message::StartDiscovery(app) => {
                self.backlight.record_activity();
                self.bus.send_command(HomeCommand::StartDiscovery { app });
            }
            Message::ChooseFoundDevice(app, device) => {
                self.backlight.record_activity();
                self.bus
                    .send_command(HomeCommand::ChooseFoundDevice { app, device });
            }
            Message::CancelSetup(app) => {
                self.backlight.record_activity();
                self.setup.remove(&app);
                self.bus.send_command(HomeCommand::CancelSetup { app });
            }
            Message::RequestSignOut(app) => {
                self.backlight.record_activity();
                self.confirm_sign_out = Some(app);
            }
            Message::CancelSignOut => {
                self.backlight.record_activity();
                self.confirm_sign_out = None;
            }
            Message::ConfirmSignOut(app) => {
                self.backlight.record_activity();
                self.confirm_sign_out = None;
                self.bus.send_command(HomeCommand::SignOutApp { app });
            }
            Message::ToggleUse24hTime => {
                self.backlight.record_activity();
                self.prefs.use_24h_time = !self.prefs.use_24h_time;
            }
            Message::SetTempUnit(unit) => {
                self.backlight.record_activity();
                self.prefs.temp_unit = unit;
            }
            Message::SetDisplayBrightness(pct) => {
                self.backlight.record_activity();
                let clamped = pct.clamp(10, 100);
                self.prefs.brightness_percent = clamped;
                self.backlight.set_brightness_percent(clamped);
            }
            Message::SetIdleDimSeconds(secs) => {
                self.backlight.record_activity();
                self.prefs.idle_dim_seconds = secs;
                self.backlight.set_idle_timeout_secs(secs);
            }
            Message::ToggleChimeEnabled => {
                self.backlight.record_activity();
                self.prefs.chime_enabled = !self.prefs.chime_enabled;
                self.chime_player.set_enabled(self.prefs.chime_enabled);
            }
            Message::SetChimeVolume(pct) => {
                self.backlight.record_activity();
                let clamped = pct.min(100);
                self.prefs.chime_volume_percent = clamped;
                self.chime_player.set_volume(clamped as f32 / 100.0);
            }
            Message::PreviewChimeSound => {
                self.backlight.record_activity();
                self.chime_player.play();
            }
            Message::ToggleReduceMotion => {
                self.backlight.record_activity();
                self.access.reduce_motion = !self.access.reduce_motion;
            }
            Message::ToggleHighContrast => {
                self.backlight.record_activity();
                self.access.high_contrast = !self.access.high_contrast;
            }
            Message::ToggleLargeText => {
                self.backlight.record_activity();
                self.access.large_text = !self.access.large_text;
            }
            Message::OpenLightsFromSettings => {
                self.backlight.record_activity();
                self.active_screen = ActiveScreen::Home;
                self.open_modal(ActiveModal::LightsOverview);
            }
            Message::OpenSpotifyFromSettings => {
                self.backlight.record_activity();
                self.active_screen = ActiveScreen::Home;
                self.open_modal(ActiveModal::SpotifyDrawer);
            }
            Message::OpenSonosFromSettings => {
                self.backlight.record_activity();
                self.active_screen = ActiveScreen::Home;
                self.open_modal(ActiveModal::SonosDetail);
            }
            Message::OpenEufyFromSettings => {
                self.backlight.record_activity();
                self.active_screen = ActiveScreen::Home;
                self.open_modal(ActiveModal::Cameras);
            }
            Message::CloseModal => {
                self.backlight.record_activity();
                if matches!(self.active_modal, ActiveModal::Cameras) {
                    self.watched_camera = None;
                    self.bus
                        .send_command(HomeCommand::SelectActiveCamera { camera_id: None });
                }
                self.close_modal();
            }
            Message::DismissToast => {
                self.backlight.record_activity();
                self.toast = None;
            }
            Message::ScreenshotCaptured(filename, shot) => {
                if let Err(err) = save_screenshot_png(&filename, &shot) {
                    tracing::warn!("Failed saving screenshot {}: {:#}", filename, err);
                } else {
                    tracing::info!("Saved UI screenshot to {}", filename);
                }
                if self.smoke_test.enabled {
                    self.smoke_test.stage += 1;
                    return self.enter_smoke_stage();
                }
                if self.flags.capture.is_some() {
                    return iced::exit();
                }
            }
        }
        Task::none()
    }

    /// Every screen, sheet, state and accessibility variant captured by `--smoke-test-dir`.
    const SMOKE_STAGES: &'static [&'static str] = &[
        // Home and Weather
        "home",
        "home_thermostat",
        "home_not_set_up",
        "home_toast",
        "weather_day",
        "weather_rain",
        "weather_night",
        // Settings: system panes
        "settings_general",
        "settings_wifi",
        "settings_display",
        "settings_sounds",
        "settings_climate",
        // Settings: integrations in each state of setup
        "settings_spotify_setup",
        "settings_spotify_connected",
        "settings_sign_out_confirm",
        "settings_hue_setup",
        "settings_hue_searching",
        "settings_hue_found",
        "settings_hue_waiting",
        "settings_hue_failed",
        "settings_hue_connected",
        "settings_sonos_found",
        "settings_sonos_nothing_found",
        "settings_sonos_offline",
        "settings_wiz_connected",
        "settings_eufy_setup",
        "settings_eufy_connecting",
        "settings_eufy_connected",
        // Sheets
        "sheet_sonos",
        "sheet_sonos_idle",
        "sheet_sonos_offline",
        "sheet_sonos_not_set_up",
        "sheet_spotify",
        "sheet_spotify_search",
        "sheet_spotify_searching",
        "sheet_spotify_not_set_up",
        "sheet_lights",
        "sheet_lights_not_set_up",
        "sheet_light_detail",
        "sheet_light_detail_white",
        "sheet_cameras",
        "sheet_camera_live",
        "sheet_camera_connecting",
        "sheet_camera_unavailable",
        "sheet_cameras_not_set_up",
        // Doorbell
        "doorbell",
        "doorbell_connecting",
        // Accessibility and other sizes
        "home_large_text",
        "weather_large_text",
        "home_high_contrast",
        "weather_high_contrast",
        "home_1080p",
        "weather_1080p",
        "keyboard_weather",
    ];

    /// Puts the app into the state the current smoke stage wants to photograph.
    fn enter_smoke_stage(&mut self) -> Task<Message> {
        use homeview_core::accounts::SavedWizBulb;
        use homeview_core::models::{FeedState, SpotifyCatalog};

        // `--smoke-only` leaves out the stages whose names do not contain the given text.
        if let Some(only) = &self.smoke_test.only {
            while Self::SMOKE_STAGES
                .get(self.smoke_test.stage as usize)
                .is_some_and(|name| !name.contains(only.as_str()))
            {
                self.smoke_test.stage += 1;
            }
        }
        let Some(name) = Self::SMOKE_STAGES.get(self.smoke_test.stage as usize) else {
            self.chime_player.stop();
            return iced::exit();
        };
        self.smoke_test.wait_until_frame = self.frame_count + 12;

        // Start every stage from the same sample home on a clean Home screen.
        let (base_snapshot, base_accounts, base_art) = self
            .smoke_base
            .get_or_insert_with(|| {
                (
                    self.snapshot.clone(),
                    self.accounts.clone(),
                    self.album_art_handle.clone(),
                )
            })
            .clone();
        self.snapshot = base_snapshot;
        self.accounts = base_accounts;
        self.album_art_handle = base_art;
        self.active_screen = ActiveScreen::Home;
        self.active_modal = ActiveModal::None;
        self.access = UiAccessSettings::default();
        self.confirm_sign_out = None;
        self.setup.clear();
        self.toast = None;
        self.watched_camera = None;
        self.smoke_test.holds_doorbell = false;
        self.spotify_search.clear();
        if self.active_doorbell.is_some() {
            self.active_doorbell = None;
            self.bus.send_command(HomeCommand::DismissDoorbell);
        }

        // Fixed clock times keep the captures comparable between runs.
        let presets = SavedLocation::default_presets();
        let at = smoke_clock;
        self.snapshot.weather = build_simulated_weather_at(&presets[0], &presets, at(14, 10));
        let set_weather = |app: &mut Self, idx: usize, hour: u32| {
            app.active_screen = ActiveScreen::Weather;
            app.snapshot.weather =
                build_simulated_weather_at(&presets[idx], &presets, at(hour, 10));
        };
        let settings = |app: &mut Self, pane: SettingsPane| {
            app.active_screen = ActiveScreen::Settings;
            app.settings_pane = pane;
        };
        // Opens an integration's pane as if it had never been set up, in the given setup state.
        let setting_up = |app: &mut Self, integration: IntegrationApp, state: SetupState| {
            app.accounts.sign_out(integration);
            app.snapshot.links.insert(integration, LinkStatus::NotSetUp);
            if state != SetupState::Idle {
                app.setup.insert(integration, state);
            }
            app.active_screen = ActiveScreen::Settings;
            app.settings_pane = SettingsPane::App(integration);
        };
        let connected = |app: &mut Self, integration: IntegrationApp| {
            if !app.accounts.is_connected(integration) {
                app.accounts
                    .set_account(integration.sample_connected_account());
            }
            app.snapshot.links.insert(integration, LinkStatus::Online);
            app.active_screen = ActiveScreen::Settings;
            app.settings_pane = SettingsPane::App(integration);
        };
        // A home where nothing has been set up yet.
        let nothing_set_up = |app: &mut Self| {
            app.accounts = AccountStore::default();
            app.snapshot = HomeStateSnapshot::empty(
                &homeview_core::config::ClimateConfig::default(),
                app.snapshot.weather.clone(),
            );
            app.album_art_handle = None;
        };
        let found = |id: &str, name: &str, address: &str, detail: &str| FoundDevice {
            id: id.into(),
            name: name.into(),
            address: address.into(),
            detail: detail.into(),
        };
        let set_feed = |app: &mut Self, feed: FeedState| {
            if let Some(camera) = app.snapshot.cameras.first_mut() {
                camera.feed = feed;
                app.watched_camera = Some(camera.id.clone());
            }
            app.camera_handles.clear();
            app.open_modal(ActiveModal::Cameras);
        };

        match *name {
            "home_thermostat" => {}
            "home" => {
                // The usual home has a room sensor and no thermostat.
                self.snapshot.climate.thermostat_available = false;
                self.snapshot.climate.external_sensors.clear();
            }
            "home_not_set_up" => nothing_set_up(self),
            "home_toast" => {
                self.snapshot.climate.thermostat_available = false;
                self.toast = Some(Toast {
                    title: "Light did not respond".into(),
                    message: "Kitchen Island could not be changed. The bulb did not answer.".into(),
                    shown_at: Instant::now(),
                });
                self.toast_anim = 1.0;
            }
            "weather_day" => set_weather(self, 0, 14),
            "weather_rain" => set_weather(self, 3, 11),
            "weather_night" => set_weather(self, 4, 22),
            "settings_general" => settings(self, SettingsPane::General),
            "settings_wifi" => settings(self, SettingsPane::WifiNetwork),
            "settings_display" => settings(self, SettingsPane::DisplayBrightness),
            "settings_sounds" => settings(self, SettingsPane::SoundsChime),
            "settings_climate" => settings(self, SettingsPane::ClimateSensors),
            "settings_spotify_setup" => {
                setting_up(self, IntegrationApp::Spotify, SetupState::Idle);
                self.snapshot.spotify = SpotifyCatalog::signed_out();
            }
            "settings_spotify_connected" => connected(self, IntegrationApp::Spotify),
            "settings_sign_out_confirm" => {
                connected(self, IntegrationApp::Spotify);
                self.confirm_sign_out = Some(IntegrationApp::Spotify);
            }
            "settings_hue_setup" => setting_up(self, IntegrationApp::PhilipsHue, SetupState::Idle),
            "settings_hue_searching" => {
                setting_up(self, IntegrationApp::PhilipsHue, SetupState::Searching);
            }
            "settings_hue_found" => setting_up(
                self,
                IntegrationApp::PhilipsHue,
                SetupState::Found(vec![found(
                    "001788fffe2a4b1c",
                    "Hue Bridge",
                    "192.168.1.50",
                    "192.168.1.50",
                )]),
            ),
            "settings_hue_waiting" => setting_up(
                self,
                IntegrationApp::PhilipsHue,
                SetupState::WaitingForLinkButton {
                    bridge_name: "Hue Bridge".into(),
                    seconds_left: 22,
                },
            ),
            "settings_hue_failed" => setting_up(
                self,
                IntegrationApp::PhilipsHue,
                SetupState::Failed(
                    "The button on the Hue Bridge was not pressed in time. Try again.".into(),
                ),
            ),
            "settings_hue_connected" => connected(self, IntegrationApp::PhilipsHue),
            "settings_sonos_found" => setting_up(
                self,
                IntegrationApp::Sonos,
                SetupState::Found(vec![
                    found("RINCON_1", "Living Room", "192.168.1.60", "Sonos Arc"),
                    found("RINCON_2", "Kitchen", "192.168.1.61", "Sonos One"),
                    found("RINCON_3", "Bedroom", "192.168.1.62", "Sonos Era 100"),
                ]),
            ),
            "settings_sonos_nothing_found" => {
                setting_up(self, IntegrationApp::Sonos, SetupState::NothingFound);
            }
            "settings_sonos_offline" => {
                connected(self, IntegrationApp::Sonos);
                self.snapshot.links.insert(
                    IntegrationApp::Sonos,
                    LinkStatus::Offline("The speaker did not answer.".into()),
                );
                self.snapshot.sonos.online = false;
            }
            "settings_wiz_connected" => {
                for (mac, ip, name, room) in [
                    ("a8bb50d4a1b2", "192.168.1.71", "Kitchen Island", "Kitchen"),
                    ("a8bb50d4c3d4", "192.168.1.72", "Dining Pendant", "Kitchen"),
                    ("a8bb50d4e5f6", "192.168.1.73", "WiZ Light E5F6", "Other"),
                ] {
                    self.accounts.wiz_bulbs.push(SavedWizBulb {
                        mac: mac.into(),
                        ip: ip.into(),
                        name: name.into(),
                        room: room.into(),
                        module_name: None,
                    });
                }
                connected(self, IntegrationApp::Wiz);
            }
            "settings_eufy_setup" => setting_up(self, IntegrationApp::Eufy, SetupState::Idle),
            "settings_eufy_connecting" => setting_up(
                self,
                IntegrationApp::Eufy,
                SetupState::Connecting("Looking for the helper at ws://127.0.0.1:3000".into()),
            ),
            "settings_eufy_connected" => connected(self, IntegrationApp::Eufy),
            "sheet_sonos" => self.open_modal(ActiveModal::SonosDetail),
            "sheet_sonos_idle" => {
                self.snapshot.sonos.clear_track();
                self.snapshot.sonos.transport = TransportState::Stopped;
                self.album_art_handle = None;
                self.open_modal(ActiveModal::SonosDetail);
            }
            "sheet_sonos_offline" => {
                self.snapshot.sonos.online = false;
                self.snapshot.links.insert(
                    IntegrationApp::Sonos,
                    LinkStatus::Offline("The speaker did not answer.".into()),
                );
                self.open_modal(ActiveModal::SonosDetail);
            }
            "sheet_sonos_not_set_up" => {
                nothing_set_up(self);
                self.open_modal(ActiveModal::SonosDetail);
            }
            "sheet_spotify" => self.open_modal(ActiveModal::SpotifyDrawer),
            "sheet_spotify_search" => {
                self.spotify_search = "city".into();
                self.snapshot.spotify.search_query = "city".into();
                self.snapshot.spotify.search_results = self
                    .snapshot
                    .spotify
                    .tracks
                    .iter()
                    .take(3)
                    .cloned()
                    .collect();
                self.open_modal(ActiveModal::SpotifyDrawer);
            }
            "sheet_spotify_searching" => {
                self.spotify_search = "midn".into();
                self.snapshot.spotify.searching = true;
                self.open_modal(ActiveModal::SpotifyDrawer);
            }
            "sheet_spotify_not_set_up" => {
                nothing_set_up(self);
                self.open_modal(ActiveModal::SpotifyDrawer);
            }
            "sheet_lights" => self.open_modal(ActiveModal::LightsOverview),
            "sheet_lights_not_set_up" => {
                nothing_set_up(self);
                self.open_modal(ActiveModal::LightsOverview);
            }
            "sheet_light_detail" => {
                self.open_modal(ActiveModal::LightDetail("hue_living_gradient".into()));
            }
            "sheet_light_detail_white" => {
                if let Some(light) = self
                    .snapshot
                    .lights
                    .iter_mut()
                    .find(|l| l.id == "hue_sofa_arc")
                {
                    light.supports_color = false;
                    light.supports_temperature = false;
                }
                self.open_modal(ActiveModal::LightDetail("hue_sofa_arc".into()));
            }
            "sheet_cameras" => {
                for camera in &mut self.snapshot.cameras {
                    camera.feed = FeedState::Idle;
                }
                self.camera_handles.clear();
                self.open_modal(ActiveModal::Cameras);
            }
            "sheet_camera_live" => {
                // The sample home's cameras produce pictures while the sheet is open.
                if let Some(camera) = self.snapshot.cameras.first() {
                    self.watched_camera = Some(camera.id.clone());
                }
                self.open_modal(ActiveModal::Cameras);
                self.smoke_test.wait_until_frame = self.frame_count + 40;
            }
            "sheet_camera_connecting" => set_feed(self, FeedState::Connecting),
            "sheet_camera_unavailable" => set_feed(
                self,
                FeedState::Unavailable(
                    "The camera ended the live view. Tap to start it again.".into(),
                ),
            ),
            "sheet_cameras_not_set_up" => {
                nothing_set_up(self);
                self.open_modal(ActiveModal::Cameras);
            }
            "doorbell" => {
                self.bus.send_command(HomeCommand::TestDoorbell);
                self.smoke_test.wait_until_frame = self.frame_count + 40;
            }
            "doorbell_connecting" => {
                self.camera_handles.clear();
                if let Some(camera) = self.snapshot.cameras.first_mut() {
                    camera.feed = FeedState::Connecting;
                    self.active_doorbell = Some(homeview_core::models::DoorbellAlert {
                        camera_id: camera.id.clone(),
                        camera_name: camera.name.clone(),
                        triggered_at: "14:10:07".into(),
                        chime_muted: false,
                        remaining_secs: 41,
                    });
                }
                self.alert_mix = 1.0;
                self.smoke_test.holds_doorbell = true;
            }
            "home_large_text" => self.access.large_text = true,
            "weather_large_text" => {
                self.access.large_text = true;
                set_weather(self, 0, 14);
            }
            "home_high_contrast" => self.access.high_contrast = true,
            "weather_high_contrast" => {
                self.access.high_contrast = true;
                set_weather(self, 0, 14);
            }
            "home_1080p" => {
                self.smoke_test.wait_until_frame = self.frame_count + 30;
                return iced::window::get_latest()
                    .and_then(|id| iced::window::resize(id, iced::Size::new(1920.0, 1080.0)));
            }
            "weather_1080p" => set_weather(self, 0, 14),
            "keyboard_weather" => {
                set_weather(self, 0, 14);
                self.osk_enabled = true;
                self.osk = KeyboardState {
                    target: Some(KeyboardTarget::WeatherCity),
                    ..KeyboardState::default()
                };
                self.set_weather_query("Rot".to_string());
                // Leave time for the debounced search to answer.
                self.smoke_test.wait_until_frame = self.frame_count + 45;
            }
            _ => {}
        }
        // Sheets are photographed fully open.
        if !matches!(self.active_modal, ActiveModal::None) {
            self.modal_anim = 1.0;
        }
        // An integration's pane asks for its QR code when it opens; give it time to arrive.
        if self.active_screen == ActiveScreen::Settings
            && matches!(self.settings_pane, SettingsPane::App(_))
        {
            self.smoke_test.wait_until_frame = self.frame_count + 40;
        }
        Task::none()
    }

    fn advance_smoke_test(&mut self) -> Task<Message> {
        if !self.smoke_test.started {
            // Give the sample home a moment to start listening before the first stage.
            if self.frame_count < 20 {
                return Task::none();
            }
            self.smoke_test.started = true;
            return self.enter_smoke_stage();
        }
        if self.frame_count < self.smoke_test.wait_until_frame {
            return Task::none();
        }
        // One capture per stage: do not ask again while this one is being written.
        self.smoke_test.wait_until_frame = u64::MAX;
        let dir = self.smoke_test.output_dir.clone();
        match Self::SMOKE_STAGES.get(self.smoke_test.stage as usize) {
            Some(name) => capture_window_png(format!("{dir}/{name}.png")),
            None => Task::none(),
        }
    }

    fn apply_home_event(&mut self, evt: HomeEvent) {
        // Screenshot stages set the state they want to show; the sample home's own updates
        // must not change it under them. Pictures, the doorbell and QR codes still come through.
        let held_doorbell =
            self.smoke_test.holds_doorbell && matches!(evt, HomeEvent::DoorbellUpdated(_));
        if self.smoke_test.enabled
            && (held_doorbell
                || !matches!(
                    evt,
                    HomeEvent::CameraFrame { .. }
                        | HomeEvent::DoorbellRang(_)
                        | HomeEvent::DoorbellUpdated(_)
                        | HomeEvent::PairingSessionUpdated(_)
                        | HomeEvent::WeatherSearchResults { .. }
                ))
        {
            return;
        }
        match evt {
            HomeEvent::SnapshotReady(snap) => {
                self.album_art_handle = snap
                    .sonos
                    .album_art
                    .as_ref()
                    .map(|f| rgba_to_rounded_handle(f, 22.0));
                // Weather belongs to the weather service, not the device simulator.
                let weather = self.snapshot.weather.clone();
                self.snapshot = *snap;
                self.snapshot.weather = weather;
            }
            HomeEvent::LightsUpdated(lights) => {
                self.snapshot.lights = lights;
            }
            HomeEvent::SonosUpdated(sonos) => {
                if sonos.track_title != self.snapshot.sonos.track_title
                    || self.album_art_handle.is_none()
                {
                    self.album_art_handle = sonos
                        .album_art
                        .as_ref()
                        .map(|f| rgba_to_rounded_handle(f, 22.0));
                }
                self.snapshot.sonos = *sonos;
            }
            HomeEvent::SpotifyUpdated(spotify) => {
                let covers = spotify
                    .playlists
                    .iter()
                    .map(|p| (&p.image_url, &p.art))
                    .chain(
                        spotify
                            .tracks
                            .iter()
                            .chain(spotify.search_results.iter())
                            .map(|t| (&t.image_url, &t.art)),
                    );
                for (url, art) in covers {
                    if let (Some(url), Some(art)) = (url, art) {
                        if !self.cover_handles.contains_key(url) {
                            self.cover_handles
                                .insert(url.clone(), rgba_to_rounded_handle(art, 8.0));
                        }
                    }
                }
                if !spotify.authenticated {
                    self.cover_handles.clear();
                }
                self.snapshot.spotify = *spotify;
            }
            HomeEvent::CamerasMetaUpdated(cameras) => {
                self.snapshot.cameras = cameras;
            }
            HomeEvent::CameraFrame { camera_id, frame } => {
                self.camera_handles
                    .insert(camera_id, rgba_to_rounded_handle(&frame, 12.0));
            }
            HomeEvent::DoorbellRang(alert) => {
                self.backlight.wake_immediately();
                self.doorbell_timer_held = false;
                self.active_doorbell = Some(alert);
            }
            HomeEvent::DoorbellUpdated(alert_opt) => {
                if self.doorbell_timer_held {
                    if let (Some(existing), Some(updated)) =
                        (self.active_doorbell.as_mut(), alert_opt)
                    {
                        existing.chime_muted = updated.chime_muted;
                    }
                } else {
                    self.active_doorbell = alert_opt;
                }
            }
            HomeEvent::PlayLocalChime => {
                self.chime_player.play();
            }
            HomeEvent::ClimateUpdated(climate) => {
                self.snapshot.climate = *climate;
            }
            HomeEvent::AccountsUpdated(store) => {
                self.accounts = store;
                self.confirm_sign_out = None;
            }
            HomeEvent::PairingSessionUpdated(session) => {
                let handle = image::Handle::from_rgba(
                    session.qr_frame.width,
                    session.qr_frame.height,
                    session.qr_frame.data.as_ref().clone(),
                );
                self.qr_sessions.insert(session.app, (session, handle));
            }
            HomeEvent::WeatherUpdated(report) => {
                // Keep smoke-test deterministic once past stage 0
                // Screenshot runs use their own fixed-time forecasts.
                if !self.smoke_test.enabled {
                    self.snapshot.weather = *report;
                    self.weather_synced = true;
                }
            }
            HomeEvent::WeatherSearchResults { query, results } => {
                // Ignore answers to a query the search box has already moved past.
                if query == self.weather_search_query.trim() {
                    self.weather_search_results = results;
                    self.weather_search_pending = false;
                }
            }
            HomeEvent::SetupUpdated { app, state } => {
                if state == SetupState::Idle {
                    self.setup.remove(&app);
                } else {
                    self.setup.insert(app, state);
                }
            }
            HomeEvent::LinkStatusChanged { app, status } => {
                self.snapshot.links.insert(app, status);
            }
            HomeEvent::Notice { title, message } => {
                self.backlight.record_activity();
                self.toast = Some(Toast {
                    title,
                    message,
                    shown_at: Instant::now(),
                });
            }
        }
    }

    /// Composes the current screen with the layers that sit above everything: the doorbell, the
    /// on-screen keyboard, the banner, and the wake layer while dimmed.
    pub fn view(&self) -> Element<'_, Message> {
        let access = UiAccessSettings {
            sheet_progress: ease_out_cubic(self.modal_anim),
            keyboard: KeyboardUi {
                enabled: self.osk_enabled,
                target: self.osk.target,
            },
            // Spinners and pulses stand still with Reduce Motion.
            phase: if self.access.reduce_motion {
                0.0
            } else {
                self.shader_time
            },
            ..self.access
        };

        let scrim = |alpha: f32| {
            container(Space::new(Length::Fill, Length::Fill))
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_theme| container::Style {
                    background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, alpha))),
                    ..container::Style::default()
                })
        };
        let slide = |x: f32| Vector::new(x * self.viewport.width, 0.0);

        // While changing screens both are drawn: the one going deeper slides over the other,
        // which drifts a little the same way and darkens.
        let current = self.screen_view(self.active_screen, access, true);
        let mut layers = stack![].width(Length::Fill).height(Length::Fill);
        match self.leaving_screen {
            Some(leaving) => {
                let progress = ease_out_quint(self.screen_anim);
                let old = self.screen_view(leaving, access, false);
                if self.active_screen == ActiveScreen::Home {
                    // Going back: the old screen leaves to the right and uncovers Home.
                    let covered = 1.0 - progress;
                    layers = layers
                        .push(transformed(current, slide(-PARALLAX * covered), 1.0))
                        .push(scrim(0.4 * covered))
                        .push(transformed(old, slide(progress), 1.0));
                } else {
                    layers = layers
                        .push(transformed(old, slide(-PARALLAX * progress), 1.0))
                        .push(scrim(0.4 * progress))
                        .push(transformed(current, slide(1.0 - progress), 1.0));
                }
            }
            None => {
                layers = layers.push(transformed(current, Vector::ZERO, 1.0));
            }
        }

        // A ring at the door takes over whatever is on screen.
        if let Some(alert) = &self.active_doorbell {
            let camera = self
                .snapshot
                .cameras
                .iter()
                .find(|c| c.id == alert.camera_id);
            layers = layers.push(views::doorbell_takeover::view(
                alert,
                camera,
                self.doorbell_timer_held,
                &self.camera_handles,
                UiAccessSettings {
                    sheet_progress: ease_out_cubic(self.alert_mix),
                    ..access
                },
            ));
        }

        if let Some(target) = self.osk.target {
            let (typed, placeholder) = match target {
                KeyboardTarget::SpotifySearch => (&self.spotify_search, "Search Spotify"),
                KeyboardTarget::SettingsSearch => (&self.settings_search, "Search Settings"),
                KeyboardTarget::WeatherCity => (&self.weather_search_query, "Search for a city"),
            };
            layers = layers.push(views::keyboard::view(self.osk, typed, placeholder, access));
        }

        if let Some(toast) = &self.toast {
            layers = layers.push(views::toast_banner(
                &toast.title,
                &toast.message,
                ease_out_cubic(self.toast_anim),
                access,
            ));
        }

        if self.backlight.is_dimmed() {
            // Where the backlight cannot be driven (a desktop), darken the picture instead.
            let alpha = if self.backlight.has_hardware() {
                0.0
            } else {
                0.6
            };
            // The first touch on a dimmed screen only wakes it.
            layers = layers.push(mouse_area(scrim(alpha)).on_press(Message::WakeScreen));
        }

        layers.into()
    }

    /// One whole screen. `with_sheet` is false for a screen that is only sliding out of view.
    fn screen_view(
        &self,
        screen: ActiveScreen,
        access: UiAccessSettings,
        with_sheet: bool,
    ) -> Element<'_, Message> {
        match screen {
            // Without a forecast there is nothing for the Weather screen to show.
            ActiveScreen::Weather if self.weather_availability() != WeatherAvailability::Ready => {
                self.home_view(access, with_sheet)
            }
            ActiveScreen::Weather => views::weather_screen::view(
                &self.snapshot.weather,
                self.prefs.temp_unit,
                &self.weather_search_query,
                &self.weather_search_results,
                self.weather_search_pending,
                self.weather_editing_cities,
                self.shader_time,
                access,
            ),
            ActiveScreen::Settings => {
                views::settings_screen::view(views::settings_screen::Context {
                    pane: self.settings_pane,
                    search: &self.settings_search,
                    accounts: &self.accounts,
                    qr_sessions: &self.qr_sessions,
                    setup: &self.setup,
                    confirm_sign_out: self.confirm_sign_out,
                    prefs: &self.prefs,
                    snapshot: &self.snapshot,
                    demo: self.is_demo(),
                    pane_progress: ease_out_cubic(self.pane_anim),
                    access,
                })
            }
            ActiveScreen::Home => self.home_view(access, with_sheet),
        }
    }

    fn home_view(&self, access: UiAccessSettings, with_sheet: bool) -> Element<'_, Message> {
        let energy = if self.active_doorbell.is_some() {
            1.0
        } else if self.backlight.is_dimmed() {
            0.08
        } else if self.snapshot.sonos.transport == TransportState::Playing {
            0.72
        } else {
            0.22
        };
        let aura: Element<'_, Message> = shader(HomePodAura {
            time: self.shader_time,
            energy,
            palette: self.current_palette,
            alert_mix: self.alert_mix,
            reduce_motion: access.reduce_motion,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into();

        let sheet: Option<Element<'_, Message>> = match &self.active_modal {
            _ if !with_sheet => None,
            ActiveModal::None => None,
            ActiveModal::LightsOverview => Some(views::lights_overview_modal::view(
                &self.snapshot,
                &self.accounts,
                access,
            )),
            ActiveModal::LightDetail(light_id) => self
                .snapshot
                .lights
                .iter()
                .find(|l| &l.id == light_id)
                .map(|light| views::light_modal::view(light, access)),
            ActiveModal::SonosDetail => Some(views::sonos_modal::view(
                &self.snapshot,
                &self.accounts,
                self.album_art_handle.as_ref(),
                access,
            )),
            ActiveModal::SpotifyDrawer => Some(views::spotify_sheet::view(
                &self.snapshot,
                &self.accounts,
                &self.cover_handles,
                &self.spotify_search,
                access,
            )),
            ActiveModal::Cameras => Some(views::camera_fullscreen::view(
                &self.snapshot,
                &self.accounts,
                self.watched_camera.as_deref(),
                &self.camera_handles,
                access,
            )),
        };

        // The Home Screen sinks back slightly while a sheet is in front of it.
        let depth = if sheet.is_some() {
            1.0 - HOME_RECEDE * access.sheet_progress
        } else {
            1.0
        };
        let dashboard = transformed(
            views::dashboard::view(
                &self.snapshot,
                &self.prefs,
                self.viewport,
                self.weather_availability(),
                self.is_demo(),
                access,
            ),
            Vector::ZERO,
            depth,
        );

        let mut layers = stack![aura, dashboard]
            .width(Length::Fill)
            .height(Length::Fill);
        if let Some(sheet) = sheet {
            layers = layers.push(sheet);
        }
        layers.into()
    }
}

fn rgba_to_rounded_handle(frame: &RgbaFrame, radius: f32) -> image::Handle {
    let w = frame.width;
    let h = frame.height;
    let r = radius.min(w.min(h) as f32 * 0.45);
    let mut bytes = frame.data.as_ref().clone();

    if r >= 1.0 && w > 4 && h > 4 {
        let wf = w as f32;
        let hf = h as f32;
        let r_ceil = r.ceil() as u32 + 1;

        for y in 0..h {
            let dy = if y < r_ceil {
                r - (y as f32 + 0.5)
            } else if y >= h - r_ceil {
                (y as f32 + 0.5) - (hf - r)
            } else {
                continue;
            };
            if dy <= 0.0 {
                continue;
            }

            for x in 0..w {
                let dx = if x < r_ceil {
                    r - (x as f32 + 0.5)
                } else if x >= w - r_ceil {
                    (x as f32 + 0.5) - (wf - r)
                } else {
                    continue;
                };
                if dx <= 0.0 {
                    continue;
                }

                let dist = (dx * dx + dy * dy).sqrt();
                let alpha = (r + 0.5 - dist).clamp(0.0, 1.0);
                let idx = ((y * w + x) * 4) as usize;
                bytes[idx + 3] = (bytes[idx + 3] as f32 * alpha) as u8;
            }
        }
    }

    image::Handle::from_rgba(w, h, bytes)
}

/// Differences smaller than this count as "arrived" for eased values.
const SETTLED: f32 = 0.004;
const SHEET_OPEN_SECS: f32 = 0.25;
const SHEET_CLOSE_SECS: f32 = 0.18;
const SCREEN_PUSH_SECS: f32 = 0.42;
/// `--capture` takes its picture after this many frames, once the first data has arrived.
const CAPTURE_AFTER_FRAMES: u64 = 200;
const SHADER_CLOCK_WRAP_SECS: f32 = 21_600.0;
/// How much smaller the Home Screen is drawn behind an open sheet.
const HOME_RECEDE: f32 = 0.045;
const TOAST_MOVE_SECS: f32 = 0.30;
const PANE_SETTLE_SECS: f32 = 0.26;
/// How long a banner stays before it lifts away by itself.
const TOAST_VISIBLE: Duration = Duration::from_secs(6);
/// How far the screen underneath shifts sideways while another slides over it, as a share of
/// the width.
const PARALLAX: f32 = 0.28;

/// A strongly decelerating ease, close to the feel of an iOS navigation push.
fn ease_out_quint(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv * inv * inv
}

/// Decelerating ease used for sheets and fades.
fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// A fixed moment used for simulated weather in screenshot runs.
fn smoke_clock(hour: u32, minute: u32) -> chrono::NaiveDateTime {
    chrono::NaiveDate::from_ymd_opt(2026, 11, 18)
        .and_then(|d| d.and_hms_opt(hour, minute, 0))
        .expect("valid smoke-test time")
}

fn capture_window_png(path: String) -> Task<Message> {
    iced::window::get_latest().and_then(move |id| {
        let p = path.clone();
        iced::window::screenshot(id).map(move |shot| Message::ScreenshotCaptured(p.clone(), shot))
    })
}

fn save_screenshot_png(path: &str, shot: &iced::window::Screenshot) -> anyhow::Result<()> {
    if let Some(parent) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create(path)?;
    let writer = std::io::BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, shot.size.width, shot.size.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder.write_header()?;
    png_writer.write_image_data(&shot.bytes)?;
    Ok(())
}
