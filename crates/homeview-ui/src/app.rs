use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use homeview_audio::chime::ChimePlayer;
use homeview_climate::weather_api::WeatherServiceHandle;
use homeview_core::accounts::{
    AccountStore, GraphicsLevel, IntegrationApp, PairingSession, SystemPreferences, TempUnit,
    TextSize,
};
use homeview_core::config::HomeviewConfig;
use homeview_core::events::{EventBus, HomeCommand, HomeEvent};
use homeview_core::models::{
    DoorbellAlert, HomeStateSnapshot, HvacMode, RgbaFrame, TransportAction, TransportState,
};
use homeview_core::pictures::{self, WallClock};
use homeview_core::prefs_store::PersistedPrefs;
use homeview_core::qr_portal::{detect_lan_ipv4, DEFAULT_PORTAL_PORT};
use homeview_core::secrets::Secrets;
use homeview_core::setup::{FoundDevice, LinkStatus, SetupState};
use homeview_core::simulator::{build_initial_snapshot_at, spawn_simulator};
use homeview_core::weather::{build_simulated_weather, build_simulated_weather_at, SavedLocation};
use homeview_hub::{spawn_live_hub, HubPaths};
use homeview_i18n::tr;
use iced::keyboard;
use iced::widget::{image, shader, stack, Space};
use iced::{Element, Length, Subscription, Task, Theme};
use tokio::sync::{broadcast, Notify};

mod script;
mod setup;
mod system;

pub use script::{graphics_level, BenchPlan, ScriptKind};
use setup::opens_something_else;
pub use setup::{Page, Room, SetupAssistant, SetupMessage, SetupStep, TimeZone};
pub use system::{SystemMessage, SystemUi};

use crate::backlight::BacklightController;
use crate::motion::overlay::{self, Edge};
use crate::motion::stage::{Layer, LayerKey, Presentation, Stage};
use crate::motion::{clock, tuning};
use crate::theme::UiAccessSettings;
use crate::views;
use crate::views::dashboard::WeatherAvailability;
use crate::views::keyboard::{KeyPress, KeyboardState, KeyboardTarget, KeyboardUi};
use crate::views::settings_screen::SettingsPane;
use crate::widgets::aura_background::HomePodAura;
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
    /// Typing the password of a Wi-Fi network.
    WifiPassword,
    /// What is known about the connected network, and forgetting it.
    WifiDetails(String),
    /// The QR codes for setting Wi-Fi up from a phone.
    WifiPhone,
    /// "Restart?" or "Shut Down?".
    ConfirmPower(homeview_system::power::PowerAction),
    /// "A new version is ready: Update Now or Later".
    UpdatePrompt,
    /// "Continue Without Wi-Fi?", asked by the Setup Assistant.
    SetupSkipWifi,
    /// "Erase This Display?", asked before Erase All Content and Settings.
    ConfirmErase,
}

// Names of the layers on the stage. A layer keeps its name for as long as it is on screen,
// so the stage can tell an arriving card from one that was already there.
const HOME_LAYER: LayerKey = 1;
const WEATHER_LAYER: LayerKey = 2;
const SETTINGS_LAYER: LayerKey = 3;
const DOORBELL_LAYER: LayerKey = 4;
const SETUP_LAYER: LayerKey = 5;

impl ActiveScreen {
    fn layer_key(self) -> LayerKey {
        match self {
            Self::Home => HOME_LAYER,
            Self::Weather => WEATHER_LAYER,
            Self::Settings => SETTINGS_LAYER,
        }
    }
}

impl ActiveModal {
    /// The stage layer this card is drawn in; `None` when there is no card.
    fn layer_key(&self) -> Option<LayerKey> {
        match self {
            Self::None => None,
            Self::LightsOverview => Some(10),
            Self::SonosDetail => Some(11),
            Self::SpotifyDrawer => Some(12),
            Self::Cameras => Some(13),
            Self::WifiPassword => Some(14),
            Self::WifiDetails(_) => Some(15),
            Self::WifiPhone => Some(16),
            Self::ConfirmPower(_) => Some(17),
            Self::UpdatePrompt => Some(18),
            Self::SetupSkipWifi => Some(19),
            Self::ConfirmErase => Some(20),
            // One name per light (FNV-1a of its id), kept clear of the fixed names above.
            Self::LightDetail(id) => Some(
                id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                    (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
                }) | 1 << 63,
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    NoOp,
    Tick,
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
    SetGraphicsLevel(GraphicsLevel),
    /// Wi-Fi, software updates, power and the display's name.
    System(SystemMessage),
    ToggleChimeEnabled,
    SetChimeVolume(u8),
    PreviewChimeSound,
    ToggleReduceMotion,
    ToggleHighContrast,
    SetTextSize(TextSize),
    OpenLightsFromSettings,
    OpenSpotifyFromSettings,
    OpenSonosFromSettings,
    OpenEufyFromSettings,

    /// The Setup Assistant.
    Setup(SetupMessage),
    /// Settings > General > Language: speak this language from now on.
    SetLanguage(&'static str),
    /// Erase All Content and Settings was tapped: ask first.
    AskErase,
    /// Erase All Content and Settings, once it has been confirmed: every device family
    /// signed out, the settings of a new display, and the Setup Assistant from Hello.
    EraseAllContent,

    CloseModal,
    DismissToast,
    /// A layer that was leaving (a card, an app, the doorbell) is out of sight.
    LayerGone(LayerKey),
    /// The keyboard has slid out of sight.
    KeyboardGone,
    /// The banner has slid out of sight.
    ToastGone,
    /// Scripted runs (`--filmstrip`, `--bench`): a frame was drawn, a picture of one has
    /// arrived, and it is time for the next transition.
    ScriptFrame,
    ScriptShot(iced::window::Screenshot),
    ScriptBeat,
    ScreenshotCaptured(String, iced::window::Screenshot),
}

/// A short message shown at the top of the screen when something did not work.
#[derive(Debug, Clone)]
pub struct Toast {
    pub title: String,
    pub message: String,
    /// On the animation clock, so a scripted picture run (on the hand clock) sees the banner's
    /// time pass by its frames. On the real clock this is `Instant::now()`, as it always was.
    shown_at: Instant,
    /// Tapped away before its time was up.
    dismissed: bool,
}

impl Toast {
    /// A banner that has just appeared.
    fn new(title: String, message: String) -> Self {
        Self {
            title,
            message,
            shown_at: clock::instant(),
            dismissed: false,
        }
    }
}

/// How long the banner has been showing, on the same clock as its `shown_at`.
fn toast_age(toast: &Toast) -> Duration {
    clock::instant().saturating_duration_since(toast.shown_at)
}

/// Command-line switches that change what the app shows.
#[derive(Debug, Clone, Default)]
pub struct RunFlags {
    /// `--graphics full|balanced|reduced`: the graphics level for a screenshot, filmstrip or
    /// benchmark run, so pictures and timings can be made at the Pi's level on a desktop.
    /// Ignored without one of those: the real program uses the saved level.
    pub graphics: Option<GraphicsLevel>,
    /// `--capture FILE`: save one picture of the real screen after a few seconds and exit.
    pub capture: Option<String>,
    /// `--demo`: show a sample home instead of connecting to real devices. Nothing is saved.
    pub demo: bool,
    /// `--osk` / `--no-osk`: force the on-screen keyboard on or off. Unset means automatic.
    pub osk: Option<bool>,
    /// `--start-screen weather|settings`: open on that screen instead of Home.
    pub start_screen: Option<ActiveScreen>,
    /// `--filmstrip DIR` or `--bench FILE`: run every transition by script and exit.
    pub script: Option<ScriptKind>,
    /// `--only TEXT`: the scripted run keeps just the transitions whose names contain TEXT.
    pub script_only: Option<String>,
    /// `--setup`: show the Setup Assistant even on a display that has been set up.
    pub setup: bool,
    /// `--language CODE` was given; it wins over the language in the saved settings.
    pub language_given: bool,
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
    /// The window size the stage asked for: the picture waits until the app has been told the
    /// window has it (a resize arrives some frames later, and not always after the same number).
    pub wanted_size: Option<iced::Size>,
    /// The frame by which the size must have arrived; after it the picture is taken anyway.
    pub size_deadline: u64,
    /// The stage is ready and the hand clock has stopped: ticks left before the picture is
    /// asked for.
    pub freeze_left: Option<u32>,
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
    /// The last ring shown, kept so the card has something to show while it leaves.
    doorbell_shown: Option<DoorbellAlert>,
    doorbell_timer_held: bool,

    active_screen: ActiveScreen,
    /// Screens that are on their way out; each stays until the stage reports it gone.
    screens_leaving: Vec<ActiveScreen>,
    /// The card on top.
    active_modal: ActiveModal,
    /// The card underneath it: the list of lights while one light's card is open over it.
    modal_under: Option<ActiveModal>,
    /// Cards that are on their way out; each stays until the stage reports it gone.
    modals_leaving: Vec<ActiveModal>,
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
    confirm_sign_out: Option<IntegrationApp>,
    prefs: SystemPreferences,
    /// The graphics level in force: the chosen one, or what Automatic has settled on.
    graphics_in_force: GraphicsLevel,
    /// Wi-Fi, software updates and what the display runs on.
    sys: SystemUi,
    /// Last preferences written to disk, to detect changes worth saving.
    persisted: PersistedPrefs,
    /// Whether the Setup Assistant has been finished, exactly as loaded (`None` for a file
    /// from before the assistant). Kept here rather than read from `persisted`, which only
    /// records what was last written, so a change made here is noticed and saved.
    setup_done: Option<bool>,
    /// The chosen language code, exactly as loaded, kept here for the same reason.
    language: Option<String>,
    /// The Setup Assistant, while it is on screen (and while it falls away after Get Started).
    assistant: Option<SetupAssistant>,
    /// Get Started was tapped: the assistant is leaving and takes no more taps.
    assistant_leaving: bool,
    /// The settings a display starts with when it has none, for Erase All Content and Settings.
    new_display: PersistedPrefs,
    /// False until the weather service has reported its city list for the first time.
    weather_synced: bool,
    /// A city list the weather service has just been given (by setup or by erasing), and the
    /// city to show, until it reports that list. Until then this is what is saved, and
    /// reports still listing the old cities are left out.
    weather_expected: Option<(Vec<SavedLocation>, Option<String>)>,
    flags: RunFlags,

    spotify_search: String,
    access: UiAccessSettings,

    /// Whether the simulator has been asked to produce camera preview frames.
    camera_preview_on: bool,
    /// The on-screen keyboard is in use (default on Linux kiosks, or `--osk`).
    osk_enabled: bool,
    osk: KeyboardState,
    /// The field the keyboard was last typing into, kept while the keyboard slides away.
    osk_shown: Option<KeyboardTarget>,
    /// Current window size in logical pixels, for layouts that scale with the screen.
    viewport: iced::Size,
    started_at: Instant,
    /// Clock ticks so far. The clock is slow (once a second) except in screenshot runs.
    frame_count: u64,
    /// `--capture` has taken its picture.
    capture_taken: bool,
    smoke_test: SmokeTestPlan,
    /// Where the times on screen come from: the real clock, or the fixed moment of a scripted
    /// picture run.
    wall: WallClock,
    /// The scripted run in progress, if one was asked for.
    script: Option<script::ScriptRun>,
    /// The sample home each screenshot stage starts from.
    smoke_base: Option<(HomeStateSnapshot, AccountStore, Option<image::Handle>)>,
    /// Defers non-urgent ticks and background device updates while a stage transition plays.
    transition_gate: Arc<TransitionGate>,
}

impl HomeviewApp {
    pub fn boot(
        cfg: HomeviewConfig,
        smoke_test: SmokeTestPlan,
        flags: RunFlags,
    ) -> (Self, Task<Message>) {
        let (bus, cmd_rx) = EventBus::new();
        let bus_rx = Arc::new(Mutex::new(Some(bus.subscribe())));
        // Scripted picture runs (not the benchmark, which measures real time) must give the
        // same pictures every time: they show a fixed time, address and pairing code, and the
        // screenshot run moves its animations on a hand clock (the filmstrip sets its own).
        let picture_run =
            smoke_test.enabled || matches!(flags.script, Some(ScriptKind::Filmstrip(_)));
        let wall = WallClock::for_run(picture_run);
        if smoke_test.enabled {
            clock::use_manual_from(clock::SCRIPT_START);
        }
        let lan_ip = if picture_run {
            pictures::LAN_IP.to_string()
        } else {
            detect_lan_ipv4()
        };
        let portal_port = DEFAULT_PORTAL_PORT;

        // Saved preferences win over the config file; the config only supplies first-run values.
        let prefs_path = Path::new(PersistedPrefs::DEFAULT_PATH);
        // Screenshot and scripted runs use the sample home, stay silent and off the network,
        // and leave saved settings alone.
        let scripted = smoke_test.enabled || flags.script.is_some();
        let has_saved_prefs = !scripted && prefs_path.exists();
        let persisted = if has_saved_prefs {
            PersistedPrefs::load(prefs_path)
        } else {
            PersistedPrefs::default()
        };
        let mut prefs = persisted.system.clone();
        // What a display with no settings file starts with: the config file's chime and
        // dimming, everything else as it comes.
        let mut first_run = SystemPreferences::default();
        first_run.chime_enabled = cfg.audio.chime.enabled;
        first_run.chime_volume_percent =
            (cfg.audio.chime.volume.clamp(0.0, 1.0) * 100.0).round() as u8;
        first_run.idle_dim_seconds = cfg.display.idle_dim_seconds;
        let new_display = PersistedPrefs {
            system: first_run.clone(),
            ..PersistedPrefs::default()
        };
        if !has_saved_prefs {
            prefs = first_run;
        }
        prefs.lan_ip = lan_ip.clone();
        prefs.portal_port = portal_port;

        // The saved language, unless one was asked for on the command line.
        if !flags.language_given {
            if let Some(code) = &persisted.language {
                if !homeview_i18n::set_language(code) {
                    tracing::warn!("The saved language \"{code}\" is not known; using English");
                }
            }
        }

        if scripted {
            if let Some(level) = flags.graphics {
                prefs.graphics = level;
            }
        }
        let graphics_in_force = crate::graphics::resolve(prefs.graphics);
        crate::graphics::apply(graphics_in_force);

        let chime_player = ChimePlayer::spawn(cfg.audio.chime.clone());
        // Screenshot runs must stay silent.
        chime_player.set_enabled(prefs.chime_enabled && !scripted);
        chime_player.set_volume(prefs.chime_volume_percent as f32 / 100.0);

        let mut backlight =
            BacklightController::new(&cfg.display.backlight_sysfs_path, prefs.idle_dim_seconds);
        backlight.set_brightness_percent(prefs.brightness_percent);

        // The demo (and screenshot runs, which use it) never reads or writes the real setup.
        let demo = flags.demo || scripted;
        let accounts_path = Path::new(AccountStore::DEFAULT_PATH);
        let initial_accounts = if demo {
            let mut sample = AccountStore::default();
            for app in [
                IntegrationApp::Spotify,
                IntegrationApp::Sonos,
                IntegrationApp::PhilipsHue,
            ] {
                sample.set_account(app.sample_connected_account_at(wall.now()));
            }
            sample
        } else {
            AccountStore::load_or_seed(accounts_path, false)
        };

        let presets = SavedLocation::default_presets();
        let mut initial_snapshot = if demo {
            let mut sample = build_initial_snapshot_at(&cfg, wall);
            for app in IntegrationApp::ALL {
                if initial_accounts.is_connected(app) {
                    sample.links.insert(app, LinkStatus::Online);
                }
            }
            sample
        } else {
            HomeStateSnapshot::empty(&cfg.climate, build_simulated_weather(&presets[0], &presets))
        };
        if scripted {
            initial_snapshot.weather =
                build_simulated_weather_at(&presets[0], &presets, pictures::time_at(14, 10));
        }
        let album_art_handle = initial_snapshot
            .sonos
            .album_art
            .as_ref()
            .map(|f| rgba_to_rounded_handle(f, 22.0));

        // A temperature sensor chosen in Settings takes the place of the one found by itself.
        let mut cfg = cfg;
        if let Some(chosen) = &persisted.room_sensor {
            let found = homeview_system::device::temperature_sensors();
            if let Some(sensor) = found.iter().find(|sensor| sensor.id == *chosen) {
                cfg.climate.pi_sensor_path = sensor.path.to_string_lossy().to_string();
            }
        }

        // The task that looks after Wi-Fi, updates and power. In the sample home it works
        // on pretend networks and pretend releases and touches nothing real.
        let running = semver::Version::parse(env!("CARGO_PKG_VERSION"))
            .unwrap_or_else(|_| semver::Version::new(0, 0, 0));
        let update_settings = homeview_system::service::UpdateSettings::resolve(
            &cfg.updates.repository,
            &cfg.updates.public_key,
        );
        let updates = homeview_system::service::UpdateStatus::new(
            &running,
            &update_settings,
            demo || homeview_system::update::can_install_here(),
        );
        // Scripted runs (--smoke-test-dir, --filmstrip, --bench) drive update states themselves;
        // omit the repository from the background worker so its 60-second periodic check never
        // fires mid-run and pops the Settings update badge.
        let worker_update_settings = if scripted {
            homeview_system::service::UpdateSettings::default()
        } else {
            update_settings
        };
        let system_bus = bus.clone();
        let system_service = homeview_system::service::SystemService::spawn(
            homeview_system::wifi::Wifi::for_this_device(demo),
            worker_update_settings,
            running,
            demo,
            move |event| system_bus.publish_event(HomeEvent::System(event)),
        );
        let sys = SystemUi::new(
            system_service,
            updates,
            &persisted,
            cfg.updates.install_hour,
        );

        let fullscreen = cfg.display.fullscreen;
        let viewport = iced::Size::new(cfg.display.width as f32, cfg.display.height as f32);
        let weather_service = WeatherServiceHandle::spawn(
            bus.clone(),
            !scripted,
            persisted.weather_cities.clone(),
            persisted.active_city.clone(),
        );
        let shared_accounts = Arc::new(Mutex::new(initial_accounts.clone()));
        if demo {
            spawn_simulator(
                cfg,
                bus.clone(),
                cmd_rx,
                shared_accounts,
                None,
                lan_ip,
                picture_run,
            );
        } else {
            let paths = HubPaths {
                accounts: Some(PathBuf::from(AccountStore::DEFAULT_PATH)),
                secrets: Some(PathBuf::from(Secrets::DEFAULT_PATH)),
            };
            spawn_live_hub(cfg, bus.clone(), cmd_rx, shared_accounts, paths, lan_ip);
        }

        // The Setup Assistant: on a new display, on one whose setup was interrupted or erased,
        // or when asked for with --setup. The sample home shows it only when asked.
        let show_setup = if demo {
            flags.setup
        } else {
            setup::needs_setup(prefs_path.exists(), persisted.setup_done, flags.setup)
        };
        let mut setup_done = persisted.setup_done;
        if show_setup && !flags.setup {
            // Marked as not finished at once, so a display that loses power half-way starts
            // the assistant again, with what was already chosen kept.
            setup_done = Some(false);
        }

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
            doorbell_shown: None,
            doorbell_timer_held: false,
            active_screen: flags.start_screen.unwrap_or(ActiveScreen::Home),
            screens_leaving: Vec::new(),
            active_modal: ActiveModal::None,
            modal_under: None,
            modals_leaving: Vec::new(),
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
            confirm_sign_out: None,
            prefs,
            graphics_in_force,
            sys,
            spotify_search: String::new(),
            access: UiAccessSettings {
                reduce_motion: persisted.reduce_motion,
                high_contrast: persisted.high_contrast,
                text_size: persisted.text_size,
                ..UiAccessSettings::default()
            },
            setup_done,
            language: persisted.language.clone(),
            assistant: show_setup.then(|| SetupAssistant::new(clock::now())),
            assistant_leaving: false,
            new_display,
            persisted,
            weather_synced: false,
            weather_expected: None,
            osk_enabled: flags.osk.unwrap_or(cfg!(target_os = "linux")) || flags.script.is_some(),
            script: flags
                .script
                .clone()
                .map(|kind| script::ScriptRun::new(kind, flags.script_only.as_deref())),
            flags,
            camera_preview_on: false,
            osk: KeyboardState::default(),
            osk_shown: None,
            viewport,
            started_at: Instant::now(),
            frame_count: 0,
            capture_taken: false,
            smoke_test,
            wall,
            smoke_base: None,
            // Scripted picture runs (--smoke-test-dir / --filmstrip) drive their own clock and
            // must never defer ticks or events. Real Homeview and --bench hold them during moves.
            transition_gate: Arc::new(TransitionGate::new(!picture_run)),
        };

        let init_task = if fullscreen {
            iced::window::get_latest()
                .and_then(|id| iced::window::change_mode(id, iced::window::Mode::Fullscreen))
        } else if matches!(app.flags.script, Some(ScriptKind::Bench(_))) {
            // A window behind others is shown less often by the system, which would spoil
            // the timings: keep the benchmark's window in front while it runs.
            iced::window::get_latest()
                .and_then(|id| iced::window::change_level(id, iced::window::Level::AlwaysOnTop))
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

    /// The sample home is showing: --demo, or a screenshot or scripted run.
    fn is_demo(&self) -> bool {
        self.flags.demo || self.is_scripted()
    }

    /// A screenshot run or a scripted run: the app is driving itself.
    fn is_scripted(&self) -> bool {
        self.smoke_test.enabled || self.flags.script.is_some()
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

    /// True while a banner should be on screen (it hides itself after a few seconds).
    fn toast_is_showing(&self) -> bool {
        self.toast
            .as_ref()
            .is_some_and(|toast| !toast.dismissed && toast_age(toast) < TOAST_VISIBLE)
    }

    /// How often the clock ticks. Nothing that moves depends on it: transitions, spinners
    /// and backgrounds keep their own time and ask for frames themselves. The clock only
    /// notices the minute changing, the screen going idle and a banner's time being up.
    fn tick_interval(&self) -> Duration {
        let ms = if self.smoke_test.enabled {
            // Screenshot runs count ticks to pace themselves.
            16
        } else if self.toast.is_some() {
            250
        } else {
            1000
        };
        Duration::from_millis(ms)
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let interval = self.tick_interval();
        let picture_run =
            self.smoke_test.enabled || self.script.as_ref().is_some_and(|r| r.is_filmstrip());
        let frames = if picture_run {
            iced::time::every(interval).map(|_| Message::Tick)
        } else {
            // Defer clock ticks while a stage transition is playing so no view rebuild interrupts
            // a moving frame; apply immediately once the move settles.
            let gate = Arc::clone(&self.transition_gate);
            Subscription::run_with_id(
                ("homeview-tick", interval),
                iced::stream::channel(8, move |mut output| async move {
                    use iced::futures::SinkExt;
                    let mut ticker = tokio::time::interval(interval);
                    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                    ticker.tick().await;
                    loop {
                        ticker.tick().await;
                        gate.wait_until_settled().await;
                        if output.send(Message::Tick).await.is_err() {
                            break;
                        }
                    }
                }),
            )
        };
        let script = match &self.script {
            // The filmstrip moves on with every frame drawn; the benchmark on a slow beat
            // that leaves each transition time to finish.
            Some(run) if run.is_filmstrip() => iced::window::frames().map(|_| Message::ScriptFrame),
            Some(_) => iced::time::every(BENCH_BEAT).map(|_| Message::ScriptBeat),
            None => Subscription::none(),
        };
        let keys = keyboard::on_key_press(|key, _modifiers| Some(Message::KeyPressed(key)));
        let activity = iced::event::listen_with(|event, _status, _window| match event {
            iced::Event::Mouse(iced::mouse::Event::ButtonPressed(_))
            | iced::Event::Touch(iced::touch::Event::FingerPressed { .. }) => {
                // While the display is already awake, remember the touch without sending a
                // message: sending `UserActivity` on every finger-down forces a full
                // view+diff+layout rebuild and redraw right before the tap releases. When
                // dimmed, send `UserActivity` immediately so the screen wakes on first touch.
                TOUCH_SEEN.store(true, Ordering::Relaxed);
                if SCREEN_DIMMED.load(Ordering::Relaxed) {
                    Some(Message::UserActivity)
                } else {
                    None
                }
            }
            _ => None,
        });

        // Device, weather and pairing events arrive as messages the moment they are published,
        // except non-urgent background state updates are held briefly while a stage transition
        // plays and flushed in coalesced order as soon as the transition settles.
        let bus_rx = Arc::clone(&self.bus_rx);
        let bus_gate = Arc::clone(&self.transition_gate);
        let bus_events = Subscription::run_with_id(
            "homeview-bus",
            iced::stream::channel(256, move |mut output| async move {
                use iced::futures::SinkExt;
                let receiver = bus_rx.lock().ok().and_then(|mut slot| slot.take());
                if let Some(mut events) = receiver {
                    let mut deferred: Vec<HomeEvent> = Vec::new();
                    loop {
                        if deferred.is_empty() {
                            match events.recv().await {
                                Ok(event) => {
                                    if is_urgent_event(&event) || !bus_gate.is_holding() {
                                        if output.send(Message::Home(event)).await.is_err() {
                                            break;
                                        }
                                    } else {
                                        push_deferred_event(&mut deferred, event);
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
                        } else {
                            tokio::select! {
                                biased;
                                _ = bus_gate.wait_until_settled() => {
                                    let mut closed = false;
                                    for held in deferred.drain(..) {
                                        if output.send(Message::Home(held)).await.is_err() {
                                            closed = true;
                                            break;
                                        }
                                    }
                                    if closed {
                                        break;
                                    }
                                }
                                received = events.recv() => match received {
                                    Ok(event) => {
                                        if is_urgent_event(&event) {
                                            if output.send(Message::Home(event)).await.is_err() {
                                                break;
                                            }
                                        } else if !bus_gate.is_holding() {
                                            let mut closed = false;
                                            for held in deferred.drain(..) {
                                                if output.send(Message::Home(held)).await.is_err() {
                                                    closed = true;
                                                    break;
                                                }
                                            }
                                            if closed || output.send(Message::Home(event)).await.is_err() {
                                                break;
                                            }
                                        } else {
                                            push_deferred_event(&mut deferred, event);
                                        }
                                    }
                                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                                        tracing::warn!("UI missed {skipped} bus events; resyncing");
                                        deferred.clear();
                                        if output.send(Message::BusLagged).await.is_err() {
                                            break;
                                        }
                                    }
                                    Err(broadcast::error::RecvError::Closed) => break,
                                }
                            }
                        }
                    }
                }
                std::future::pending::<()>().await;
            }),
        );
        let resizes = iced::window::resize_events().map(|(_id, size)| Message::WindowResized(size));
        Subscription::batch([frames, script, keys, resizes, activity, bus_events])
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let is_tick = matches!(message, Message::Tick);
        let is_layer_gone = matches!(
            message,
            Message::LayerGone(_) | Message::KeyboardGone | Message::ToastGone
        );
        let screen_before = self.active_screen;
        let modal_before = self.active_modal.layer_key();
        let doorbell_before = self.active_doorbell.is_some();
        let setup_before = self.setup_page();
        let osk_before = self.osk.target.is_some();
        let toast_before = self.toast_is_showing();
        let task = self.handle_message(message);
        self.sync_pairing_portal();

        // A screen that was just left stays on the stage until it has shrunk out of sight;
        // so do the keyboard and the doorbell card.
        if self.active_screen != screen_before {
            if screen_before != ActiveScreen::Home && !self.screens_leaving.contains(&screen_before)
            {
                self.screens_leaving.push(screen_before);
            }
            let current = self.active_screen;
            self.screens_leaving.retain(|screen| *screen != current);
        }
        if let Some(alert) = &self.active_doorbell {
            self.doorbell_shown = Some(alert.clone());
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
                    }
                    KeyboardTarget::SettingsSearch => self.active_screen == ActiveScreen::Settings,
                    KeyboardTarget::WeatherCity => self.active_screen == ActiveScreen::Weather,
                    KeyboardTarget::DeviceName => {
                        self.active_screen == ActiveScreen::Settings
                            && self.settings_pane == SettingsPane::General
                    }
                    KeyboardTarget::WifiName | KeyboardTarget::WifiPassword => {
                        matches!(self.active_modal, ActiveModal::WifiPassword)
                    }
                    KeyboardTarget::SetupCity => {
                        self.setup_page() == Some(Page::Step(SetupStep::Location))
                    }
                    KeyboardTarget::SetupRoom => {
                        self.setup_page() == Some(Page::Step(SetupStep::Name))
                            && self
                                .assistant
                                .as_ref()
                                .is_some_and(|assistant| assistant.room == Some(Room::Other))
                    }
                };
            if !field_visible {
                self.osk.target = None;
            }
        }
        if let Some(target) = self.osk.target {
            self.osk_shown = Some(target);
        }

        // Hold back non-urgent ticks and background snapshots while a stage or overlay move
        // plays, and release them as soon as the closing layer reports it has settled.
        let setup_after = self.setup_page();
        let stage_changed = self.active_screen != screen_before
            || self.active_modal.layer_key() != modal_before
            || self.active_doorbell.is_some() != doorbell_before
            || setup_after != setup_before
            || self.osk.target.is_some() != osk_before
            || self.toast_is_showing() != toast_before;
        if stage_changed {
            let hold = if self.access.reduce_motion {
                TRANSITION_HOLD_REDUCED
            } else if setup_after != setup_before && setup_after.is_some() && setup_before.is_some()
            {
                TRANSITION_HOLD_PAGER
            } else {
                TRANSITION_HOLD
            };
            self.transition_gate.hold(hold);
        } else if is_layer_gone
            && self.screens_leaving.is_empty()
            && self.modals_leaving.is_empty()
            && !self.assistant_leaving
            && self.doorbell_shown.is_some() == self.active_doorbell.is_some()
        {
            self.transition_gate.release();
        }

        if is_tick && (!self.smoke_test.enabled || self.frame_count % 30 == 0) {
            self.save_prefs_if_changed();
        }
        SCREEN_DIMMED.store(self.backlight.is_dimmed(), Ordering::Relaxed);
        task
    }

    /// Opens the LAN pairing portal only while a setup screen is showing, and closes it
    /// (invalidating every code) as soon as the user leaves.
    fn sync_pairing_portal(&mut self) {
        let in_settings = match (self.active_screen, self.settings_pane) {
            (ActiveScreen::Settings, SettingsPane::App(app)) => Some(app),
            _ => None,
        };
        // A device family's own setup, opened from the Setup Assistant, needs it just as much.
        let in_assistant = match self.setup_page() {
            Some(Page::Device(app)) => Some(app),
            Some(_) => None,
            None => in_settings,
        };
        let desired = in_assistant.filter(|app| {
            // WiZ keeps its page after setup too: that is where lights are named.
            !self.accounts.is_connected(*app) || *app == IntegrationApp::Wiz
        });
        if desired == self.pairing_target {
            return;
        }

        let was_open = self.pairing_target.is_some();
        self.pairing_target = desired;
        match desired {
            Some(app) => {
                // Screenshot runs draw the QR but never open a network port.
                if !was_open && !self.is_scripted() {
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
        let (weather_cities, active_city) = self.weather_to_save();

        PersistedPrefs {
            system: self.prefs.clone(),
            reduce_motion: self.access.reduce_motion,
            high_contrast: self.access.high_contrast,
            text_size: self.access.text_size,
            weather_cities,
            active_city,
            automatic_updates: self.sys.automatic,
            update_first_seen: self.sys.first_seen.clone(),
            update_asked: self.sys.asked.clone(),
            room_sensor: self.sys.room_sensor.clone(),
            setup_done: self.setup_done,
            language: self.language.clone(),
        }
    }

    fn save_prefs_if_changed(&mut self) {
        // The sample home saves nothing: what happens there (a pretend update that has been
        // asked about, say) must not end up in the real settings.
        if self.is_demo() {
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

    /// Puts a card on screen. One light's card opens over the list of lights and returns to
    /// it; any other card replaces whatever was open.
    fn open_modal(&mut self, modal: ActiveModal) {
        let over_the_list = matches!(modal, ActiveModal::LightDetail(_))
            && matches!(self.active_modal, ActiveModal::LightsOverview);
        if over_the_list {
            self.modal_under = Some(ActiveModal::LightsOverview);
        } else {
            self.dismiss_cards();
        }
        // A card that was on its way out and is wanted again simply turns round.
        let key = modal.layer_key();
        self.modals_leaving
            .retain(|leaving| leaving.layer_key() != key);
        self.active_modal = modal;
    }

    /// Sends the top card away. The card under it, if there is one, is on top again.
    fn close_modal(&mut self) {
        let next = self.modal_under.take().unwrap_or(ActiveModal::None);
        let closed = std::mem::replace(&mut self.active_modal, next);
        self.leave(closed);
    }

    /// Sends every card away.
    fn dismiss_cards(&mut self) {
        if let Some(under) = self.modal_under.take() {
            self.leave(under);
        }
        let top = std::mem::replace(&mut self.active_modal, ActiveModal::None);
        self.leave(top);
    }

    /// Keeps a card that is no longer wanted until the stage has moved it out of sight.
    fn leave(&mut self, modal: ActiveModal) {
        let key = modal.layer_key();
        if key.is_some() && !self.modals_leaving.iter().any(|m| m.layer_key() == key) {
            self.modals_leaving.push(modal);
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
        // Place names come back in the language the display speaks ("Nederland").
        self.weather_service
            .search_city(query, homeview_i18n::current().code);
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
            KeyboardTarget::DeviceName => self.prefs.device_name.clone(),
            KeyboardTarget::WifiName => self.sys.entry.name.clone(),
            KeyboardTarget::WifiPassword => self.sys.entry.password.clone(),
            KeyboardTarget::SetupCity => self.weather_search_query.clone(),
            KeyboardTarget::SetupRoom => self
                .assistant
                .as_ref()
                .map(|assistant| assistant.typed_room.clone())
                .unwrap_or_default(),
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
                KeyboardTarget::DeviceName => self.prefs.device_name = text,
                KeyboardTarget::WifiName => self.sys.entry.name = text,
                KeyboardTarget::WifiPassword => self.sys.entry.typed(text),
                KeyboardTarget::SetupCity => self.set_weather_query(text),
                KeyboardTarget::SetupRoom => self.type_room(text),
            }
        }
        Task::none()
    }

    fn handle_message(&mut self, message: Message) -> Task<Message> {
        // While the Setup Assistant is on screen nothing else opens: no Settings, no apps, no
        // cards from the Home Screen. A device family's own setup has links to those.
        if self.setup_page().is_some() && opens_something_else(&message) {
            return Task::none();
        }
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
                    // Exactly as closing it by touch: a Wi-Fi card tidies up after itself.
                    self.system_card_closing();
                    self.close_modal();
                } else if self.setup_page().is_some() {
                    return self.handle_setup_message(SetupMessage::Back);
                } else if self.active_screen != ActiveScreen::Home {
                    self.confirm_sign_out = None;
                    self.weather_search_results.clear();
                    self.active_screen = ActiveScreen::Home;
                }
            }
            Message::ScriptFrame => return self.script_frame(),
            Message::ScriptShot(shot) => return self.script_shot(shot),
            Message::ScriptBeat => return self.script_beat(),
            Message::Tick => {
                if TOUCH_SEEN.swap(false, Ordering::Relaxed) {
                    self.backlight.record_activity();
                }
                self.backlight.poll_idle();
                // Automatic turns effects down when transitions keep coming out slow. It
                // never turns them back up by itself.
                if self.prefs.graphics == GraphicsLevel::Automatic
                    && !self.is_scripted()
                    && crate::graphics::step_down_wanted()
                {
                    if let Some(lower) = crate::graphics::lower(self.graphics_in_force) {
                        tracing::info!(
                            "Transitions are not smooth at {:?}; using {lower:?} from now on",
                            self.graphics_in_force
                        );
                        self.graphics_in_force = lower;
                        crate::graphics::apply(lower);
                    }
                }
                self.frame_count = self.frame_count.saturating_add(1);
                if self.smoke_test.enabled {
                    return self.advance_smoke_test();
                }
                if !self.is_scripted() {
                    self.system_tick();
                }
                if !self.capture_taken && self.started_at.elapsed() >= CAPTURE_AFTER {
                    if let Some(path) = self.flags.capture.clone() {
                        self.capture_taken = true;
                        return capture_window_png(path);
                    }
                }
            }
            Message::LayerGone(key) => {
                self.modals_leaving
                    .retain(|modal| modal.layer_key() != Some(key));
                self.screens_leaving
                    .retain(|screen| screen.layer_key() != key);
                if key == DOORBELL_LAYER && self.active_doorbell.is_none() {
                    self.doorbell_shown = None;
                }
                if key == SETUP_LAYER && self.assistant_leaving {
                    self.assistant = None;
                    self.assistant_leaving = false;
                }
            }
            Message::KeyboardGone => {
                if self.osk.target.is_none() {
                    self.osk_shown = None;
                }
            }
            Message::ToastGone => {
                if !self.toast_is_showing() {
                    self.toast = None;
                }
            }
            Message::Home(event) => self.apply_home_event(event),
            Message::BusLagged => {
                self.bus.send_command(HomeCommand::RequestSnapshot);
                self.weather_after_lost_events();
            }
            Message::UserActivity => self.backlight.record_activity(),
            Message::System(message) => self.handle_system_message(message),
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
                self.dismiss_cards();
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
                self.dismiss_cards();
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
                self.dismiss_cards();
                self.confirm_sign_out = None;
                self.active_screen = ActiveScreen::Settings;
            }
            Message::OpenAppSettings(app) => {
                return self.handle_message(Message::OpenSettingsPane(SettingsPane::App(app)));
            }
            Message::OpenSettingsPane(pane) => {
                self.backlight.record_activity();
                self.dismiss_cards();
                self.confirm_sign_out = None;
                self.settings_pane = pane;
                self.active_screen = ActiveScreen::Settings;
            }
            Message::CloseSettings => {
                self.backlight.record_activity();
                self.system_card_closing();
                self.dismiss_cards();
                self.confirm_sign_out = None;
                self.active_screen = ActiveScreen::Home;
            }
            Message::SelectSettingsPane(pane) => {
                self.backlight.record_activity();
                self.confirm_sign_out = None;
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
            Message::SetGraphicsLevel(level) => {
                self.backlight.record_activity();
                self.prefs.graphics = level;
                self.graphics_in_force = crate::graphics::resolve(level);
                crate::graphics::apply(self.graphics_in_force);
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
            Message::SetTextSize(size) => {
                self.backlight.record_activity();
                self.access.text_size = size;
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
            Message::Setup(message) => return self.handle_setup_message(message),
            Message::SetLanguage(code) => {
                self.backlight.record_activity();
                if homeview_i18n::set_language(code) {
                    self.language = Some(code.to_string());
                    self.language_changed();
                }
            }
            Message::AskErase => {
                self.backlight.record_activity();
                self.open_modal(ActiveModal::ConfirmErase);
            }
            Message::EraseAllContent => {
                self.backlight.record_activity();
                self.erase_all_content();
            }
            Message::CloseModal => {
                self.backlight.record_activity();
                if matches!(self.active_modal, ActiveModal::Cameras) {
                    self.watched_camera = None;
                    self.bus
                        .send_command(HomeCommand::SelectActiveCamera { camera_id: None });
                }
                self.system_card_closing();
                self.close_modal();
            }
            Message::DismissToast => {
                self.backlight.record_activity();
                if let Some(toast) = &mut self.toast {
                    toast.dismissed = true;
                }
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
        // Settings: Wi-Fi
        "settings_wifi_password",
        "settings_wifi_wrong_password",
        "settings_wifi_details",
        "settings_wifi_phone",
        "settings_wifi_phone_offline",
        "settings_wifi_off",
        "settings_wifi_on_a_computer",
        // Settings: Software Update, and power
        "settings_update_up_to_date",
        "settings_update_available",
        "settings_update_experimental",
        "settings_update_installing",
        "settings_update_failed",
        "settings_update_not_set_up",
        "settings_update_rolled_back",
        "settings_general_update_badge",
        "settings_restart_confirm",
        "settings_language",
        "settings_erase_confirm",
        "settings_general_end",
        "home_update_prompt",
        "home_update_waiting",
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
        // The Setup Assistant, at the panel's size (before the 1080p stages)
        "setup_hello",
        "setup_language",
        "setup_appearance",
        "setup_appearance_large",
        "setup_wifi",
        "setup_wifi_online",
        "setup_wifi_without",
        "setup_privacy",
        "setup_location",
        "setup_location_results",
        "setup_location_chosen",
        "setup_name",
        "setup_updates",
        "setup_devices_searching",
        "setup_devices_found",
        "setup_device_hue",
        "setup_welcome",
        // Another screen size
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
        // Everything that moves starts from the same moment in every run.
        clock::set(smoke_stage_start(self.smoke_test.stage));
        self.smoke_test.freeze_left = None;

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
        self.screens_leaving.clear();
        self.active_modal = ActiveModal::None;
        self.modal_under = None;
        self.modals_leaving.clear();
        self.doorbell_shown = None;
        self.osk_shown = None;
        self.sys.reset_for_pictures();
        self.prefs.device_name = SystemPreferences::default().device_name;
        self.prefs.temp_unit = TempUnit::Celsius;
        self.prefs.use_24h_time = true;
        self.prefs.lan_ip = "192.168.1.42".to_string();
        self.assistant = None;
        self.assistant_leaving = false;
        self.weather_search_query.clear();
        self.weather_search_results.clear();
        self.weather_search_pending = false;
        self.osk = KeyboardState::default();
        self.osk_enabled = false;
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
        let at = pictures::time_at;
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
                    .set_account(integration.sample_connected_account_at(app.wall.now()));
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
                self.toast = Some(Toast::new(
                    tr("Light did not respond").into(),
                    homeview_i18n::trf!(
                        "{name} could not be changed. {reason}",
                        name = "Kitchen Island",
                        reason = tr("The bulb did not answer.")
                    ),
                ));
            }
            "weather_day" => set_weather(self, 0, 14),
            "weather_rain" => set_weather(self, 3, 11),
            "weather_night" => set_weather(self, 4, 22),
            "settings_general" => settings(self, SettingsPane::General),
            "settings_wifi" => settings(self, SettingsPane::WifiNetwork),
            "settings_display" => settings(self, SettingsPane::DisplayBrightness),
            "settings_sounds" => settings(self, SettingsPane::SoundsChime),
            "settings_climate" => settings(self, SettingsPane::ClimateSensors),
            "settings_wifi_password" => {
                // As on the panel: the keyboard is up, and the last letter typed still shows.
                settings(self, SettingsPane::WifiNetwork);
                self.sys.entry.network = Some("Kuypers Guests".into());
                self.sys.entry.typed("welcome".into());
                self.open_modal(ActiveModal::WifiPassword);
                self.osk_enabled = true;
                self.osk = KeyboardState {
                    target: Some(KeyboardTarget::WifiPassword),
                    ..KeyboardState::default()
                };
            }
            "settings_wifi_wrong_password" => {
                settings(self, SettingsPane::WifiNetwork);
                self.sys.entry.network = Some("Kuypers Guests".into());
                self.sys.entry.password = "welcome-out".into();
                self.sys.entry.shown = true;
                self.sys.wifi_problem =
                    Some(homeview_system::wifi::WifiError::WrongPassword.to_string());
                self.open_modal(ActiveModal::WifiPassword);
            }
            "settings_wifi_details" => {
                settings(self, SettingsPane::WifiNetwork);
                self.open_modal(ActiveModal::WifiDetails("Kuypers Home".into()));
            }
            "settings_wifi_phone" => {
                // Already on a network: one code, straight to the page.
                settings(self, SettingsPane::WifiNetwork);
                self.sys.picture_phone_setup(false);
                self.open_modal(ActiveModal::WifiPhone);
            }
            "settings_wifi_phone_offline" => {
                settings(self, SettingsPane::WifiNetwork);
                self.prefs.lan_ip = "127.0.0.1".to_string();
                self.sys.picture_phone_setup(true);
                self.open_modal(ActiveModal::WifiPhone);
            }
            "settings_wifi_off" => {
                settings(self, SettingsPane::WifiNetwork);
                self.sys.wifi.enabled = false;
                self.sys.wifi.networks.clear();
                self.sys.wifi.address = None;
                self.sys.wifi.ethernet = true;
                // The Wi-Fi switch, on in the stage before, slides off; the picture shows it
                // once it has come to rest, as the owner sees it after turning Wi-Fi off.
                self.smoke_test.wait_until_frame = self.frame_count + 30;
            }
            "settings_wifi_on_a_computer" => {
                settings(self, SettingsPane::WifiNetwork);
                self.sys.wifi.manageable = false;
                self.sys.wifi.networks.truncate(1);
            }
            "settings_update_up_to_date" => settings(self, SettingsPane::SoftwareUpdate),
            "settings_update_available" => {
                settings(self, SettingsPane::SoftwareUpdate);
                self.sys.picture_offers();
            }
            "settings_update_experimental" => {
                settings(self, SettingsPane::SoftwareUpdate);
                self.sys.picture_offers();
                self.sys.tab = homeview_system::update::Channel::Experimental;
            }
            "settings_update_installing" => {
                settings(self, SettingsPane::SoftwareUpdate);
                self.sys.picture_installing();
            }
            "settings_update_failed" => {
                settings(self, SettingsPane::SoftwareUpdate);
                self.sys.picture_offers();
                self.sys.updates.problem =
                    Some(homeview_system::update::UpdateError::SignatureWrong.to_string());
            }
            "settings_update_not_set_up" => {
                settings(self, SettingsPane::SoftwareUpdate);
                self.sys.updates.set_up = false;
            }
            "settings_update_rolled_back" => {
                settings(self, SettingsPane::SoftwareUpdate);
                self.sys.updates.outcome = Some(
                    homeview_system::update::UpdateOutcome::RolledBack("0.2.0".into()),
                );
            }
            "settings_general_update_badge" => {
                settings(self, SettingsPane::General);
                self.sys.picture_offers();
            }
            "settings_restart_confirm" => {
                settings(self, SettingsPane::General);
                self.open_modal(ActiveModal::ConfirmPower(
                    homeview_system::power::PowerAction::Restart,
                ));
            }
            "settings_general_end" => {
                // The bottom of General, where Erase All Content and Settings is.
                settings(self, SettingsPane::General);
                return iced::advanced::widget::operate(ToTheEnd).discard();
            }
            "settings_language" => settings(self, SettingsPane::Language),
            "settings_erase_confirm" => {
                settings(self, SettingsPane::General);
                self.open_modal(ActiveModal::ConfirmErase);
            }
            "home_update_prompt" => {
                self.snapshot.climate.thermostat_available = false;
                self.sys.picture_offers();
                self.open_modal(ActiveModal::UpdatePrompt);
            }
            "home_update_waiting" => {
                // "Later" was tapped: the update waits behind a red dot on Settings.
                self.snapshot.climate.thermostat_available = false;
                self.sys.picture_offers();
            }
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
                    tr("The button on the Hue Bridge was not pressed in time. Try again.").into(),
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
                    LinkStatus::Offline(tr("The speaker did not answer.").into()),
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
                SetupState::Connecting(homeview_i18n::trf!(
                    "Looking for the helper at {url}",
                    url = "ws://127.0.0.1:3000"
                )),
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
                    LinkStatus::Offline(tr("The speaker did not answer.").into()),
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
                self.smoke_test.wait_until_frame = self.frame_count + 40;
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
                    tr("The camera ended the live view. Tap to start it again.").into(),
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
                self.smoke_test.holds_doorbell = true;
            }
            "home_large_text" => self.access.text_size = TextSize::Large,
            "weather_large_text" => {
                self.access.text_size = TextSize::Large;
                set_weather(self, 0, 14);
            }
            "home_high_contrast" => self.access.high_contrast = true,
            "weather_high_contrast" => {
                self.access.high_contrast = true;
                set_weather(self, 0, 14);
            }
            "home_1080p" => {
                let size = iced::Size::new(1920.0, 1080.0);
                self.smoke_test.wanted_size = Some(size);
                self.smoke_test.size_deadline = self.frame_count + SIZE_DEADLINE_FRAMES;
                return iced::window::get_latest()
                    .and_then(move |id| iced::window::resize(id, size));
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
            setup_stage if setup_stage.starts_with("setup_") => self.picture_setup(setup_stage),
            _ => {}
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
        // The picture has been asked for: the clock stays stopped until it has been written
        // and the next stage sets it.
        if self.smoke_test.wait_until_frame == u64::MAX {
            return Task::none();
        }
        if let Some(left) = self.smoke_test.freeze_left {
            if left > 0 {
                self.smoke_test.freeze_left = Some(left - 1);
                return Task::none();
            }
            self.smoke_test.freeze_left = None;
            // One capture per stage: do not ask again while this one is being written.
            self.smoke_test.wait_until_frame = u64::MAX;
            let dir = self.smoke_test.output_dir.clone();
            return match Self::SMOKE_STAGES.get(self.smoke_test.stage as usize) {
                Some(name) => capture_window_png(format!("{dir}/{name}.png")),
                None => Task::none(),
            };
        }
        // The hand clock moves one frame per tick while the stage settles, so what moves has
        // moved exactly as far in every run. It stands still while a new window size is
        // awaited: how many ticks that takes differs from run to run.
        if self.smoke_test.wanted_size.is_none() {
            clock::advance(clock::FRAME);
        }
        if self.frame_count < self.smoke_test.wait_until_frame {
            return Task::none();
        }
        if let Some(size) = self.smoke_test.wanted_size {
            // Within a pixel: on a scaled display the size reported can come back a fraction off.
            let arrived = (self.viewport.width - size.width).abs() <= 1.0
                && (self.viewport.height - size.height).abs() <= 1.0;
            if arrived {
                // The size has arrived: a few frames for the screen to be laid out and drawn
                // at it, then the picture.
                self.smoke_test.wanted_size = None;
                self.smoke_test.wait_until_frame = self.frame_count + SIZE_SETTLE_FRAMES;
                return Task::none();
            }
            if self.frame_count < self.smoke_test.size_deadline {
                return Task::none();
            }
            tracing::warn!(
                "The window did not reach {}x{} in time (it is {}x{}); taking the picture anyway",
                size.width,
                size.height,
                self.viewport.width,
                self.viewport.height
            );
            self.smoke_test.wanted_size = None;
        }
        // Ready: stop the clock, and let frames be drawn at that moment before the picture.
        self.smoke_test.freeze_left = Some(FREEZE_TICKS);
        Task::none()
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
        // A scripted run rings the doorbell and sets the forecast itself.
        if self.flags.script.is_some()
            && matches!(
                evt,
                HomeEvent::DoorbellRang(_)
                    | HomeEvent::DoorbellUpdated(_)
                    | HomeEvent::WeatherUpdated(_)
                    | HomeEvent::PlayLocalChime
            )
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
                // In a picture run the cameras send the same picture over and over. Each new
                // handle would be stored afresh in the image atlas, at a place that depends on
                // how many had arrived, and that can shift a sampled point by one step; one
                // picture per camera keeps the screen the same in every run.
                if self.wall == WallClock::Pictures && self.camera_handles.contains_key(&camera_id)
                {
                    return;
                }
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
                    // A report still listing the cities from before a new list was given is
                    // out of date: the one with the new list follows.
                    if let Some((expected, _)) = &self.weather_expected {
                        if !setup::lists_the_cities(expected, &report.saved_locations) {
                            return;
                        }
                        self.weather_expected = None;
                    }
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
            HomeEvent::System(event) => self.apply_system_event(event),
            HomeEvent::Notice { title, message } => {
                self.backlight.record_activity();
                self.toast = Some(Toast::new(title, message));
            }
        }
    }

    /// Puts everything on the stage: the Home Screen at the bottom, then whichever app is
    /// open, the cards, the doorbell, and above them all the keyboard, the banner and the
    /// veil over a sleeping screen. The stage moves them in and out.
    pub fn view(&self) -> Element<'_, Message> {
        let access = UiAccessSettings {
            keyboard: KeyboardUi {
                enabled: self.osk_enabled,
                target: self.osk.target,
            },
            ..self.access
        };
        // Screenshot runs photograph every screen at rest.
        let instant = self.smoke_test.enabled;
        // With Reduce Motion, things that slide simply appear.
        let no_slide = instant || self.access.reduce_motion;

        let mut stage = Stage::new(Message::LayerGone)
            .on_backdrop(|_| Message::CloseModal)
            .reduce_motion(self.access.reduce_motion)
            .instant(instant)
            .layer(Layer {
                key: HOME_LAYER,
                presentation: Presentation::Root,
                present: true,
                content: self.home_view(access),
            });

        for screen in [ActiveScreen::Weather, ActiveScreen::Settings] {
            let present = self.active_screen == screen;
            if !present && !self.screens_leaving.contains(&screen) {
                continue;
            }
            if let Some(content) = self.app_view(screen, access) {
                stage = stage.layer(Layer {
                    key: screen.layer_key(),
                    presentation: Presentation::App,
                    present,
                    content,
                });
            }
        }

        // The Setup Assistant covers everything but the cards it opens (a Wi-Fi password, a
        // question) and the doorbell. Get Started lets it fall away the way an app closes.
        if let Some(assistant) = &self.assistant {
            stage = stage.layer(Layer {
                key: SETUP_LAYER,
                presentation: Presentation::App,
                present: !self.assistant_leaving,
                content: views::setup::view(self.setup_context(assistant, access)),
            });
        }

        let cards = self
            .modal_under
            .iter()
            .chain(std::iter::once(&self.active_modal))
            .map(|modal| (modal, true))
            .chain(self.modals_leaving.iter().map(|modal| (modal, false)));
        for (modal, present) in cards {
            if let (Some(key), Some(content)) = (modal.layer_key(), self.card_view(modal, access)) {
                stage = stage.layer(Layer {
                    key,
                    presentation: Presentation::Card,
                    present,
                    content,
                });
            }
        }

        // A ring at the door takes over whatever is on screen.
        if let Some(alert) = self
            .active_doorbell
            .as_ref()
            .or(self.doorbell_shown.as_ref())
        {
            let camera = self
                .snapshot
                .cameras
                .iter()
                .find(|c| c.id == alert.camera_id);
            stage = stage.layer(Layer {
                key: DOORBELL_LAYER,
                presentation: Presentation::Alert,
                present: self.active_doorbell.is_some(),
                content: views::doorbell_takeover::view(
                    alert,
                    camera,
                    self.doorbell_timer_held,
                    &self.camera_handles,
                    access,
                ),
            });
        }

        // The three things above every layer always take the same three places, so each
        // keeps its own state however the others come and go.
        let nothing = || Element::from(Space::new(Length::Shrink, Length::Shrink));

        let keyboard = match self.osk.target.or(self.osk_shown) {
            Some(target) => {
                let (typed, placeholder) = match target {
                    KeyboardTarget::SpotifySearch => {
                        (self.spotify_search.clone(), tr("Search Spotify"))
                    }
                    KeyboardTarget::SettingsSearch => {
                        (self.settings_search.clone(), tr("Search Settings"))
                    }
                    KeyboardTarget::WeatherCity | KeyboardTarget::SetupCity => {
                        (self.weather_search_query.clone(), tr("Search for a city"))
                    }
                    KeyboardTarget::DeviceName => (self.prefs.device_name.clone(), tr("Name")),
                    KeyboardTarget::WifiName => (self.sys.entry.name.clone(), tr("Network Name")),
                    KeyboardTarget::SetupRoom => (
                        self.assistant
                            .as_ref()
                            .map(|assistant| assistant.typed_room.clone())
                            .unwrap_or_default(),
                        tr("Room Name"),
                    ),
                    // What is being typed is repeated above the keys; a password as dots.
                    KeyboardTarget::WifiPassword => (
                        views::keyboard::masked(
                            &self.sys.entry.password,
                            self.sys.entry.shown,
                            self.sys.entry.reveal_last(),
                        ),
                        tr("Password"),
                    ),
                };
                overlay::slide(
                    Edge::Bottom,
                    0.0,
                    self.osk.target.is_some(),
                    tuning::KEYBOARD,
                    no_slide,
                    Message::KeyboardGone,
                    views::keyboard::view(self.osk, typed, placeholder, access),
                )
            }
            None => nothing(),
        };

        let banner = match &self.toast {
            Some(toast) => overlay::slide(
                Edge::Top,
                crate::theme::space::XL,
                self.toast_is_showing(),
                tuning::BANNER,
                no_slide,
                Message::ToastGone,
                views::toast_banner(&toast.title, &toast.message, access),
            ),
            None => nothing(),
        };

        // Where the backlight cannot be driven (a desktop), darken the picture instead. Either
        // way the first touch on a sleeping screen only wakes it.
        let darkness = if self.backlight.has_hardware() {
            0.0
        } else {
            0.6
        };
        let veil = overlay::veil(
            self.backlight.is_dimmed(),
            darkness,
            tuning::WAKE,
            no_slide,
            Message::WakeScreen,
        );

        stage
            .overlay(keyboard)
            .overlay(banner)
            .overlay(veil)
            .overlay(crate::widgets::glyph_warmup::glyph_warmup(access))
            .into()
    }

    /// A full-screen app, or `None` when it has nothing to show.
    fn app_view(
        &self,
        screen: ActiveScreen,
        access: UiAccessSettings,
    ) -> Option<Element<'_, Message>> {
        match screen {
            ActiveScreen::Home => None,
            // Without a forecast there is nothing for the Weather screen to show.
            ActiveScreen::Weather if self.weather_availability() != WeatherAvailability::Ready => {
                None
            }
            ActiveScreen::Weather => Some(views::weather_screen::view(
                &self.snapshot.weather,
                self.prefs.temp_unit,
                &self.weather_search_query,
                &self.weather_search_results,
                self.weather_search_pending,
                self.weather_editing_cities,
                access,
            )),
            ActiveScreen::Settings => Some(views::settings_screen::view(
                views::settings_screen::Context {
                    pane: self.settings_pane,
                    search: &self.settings_search,
                    accounts: &self.accounts,
                    qr_sessions: &self.qr_sessions,
                    setup: &self.setup,
                    confirm_sign_out: self.confirm_sign_out,
                    prefs: &self.prefs,
                    snapshot: &self.snapshot,
                    demo: self.is_demo(),
                    system: &self.sys,
                    in_setup: false,
                    access,
                },
            )),
        }
    }

    /// The card for `modal`, or `None` when there is nothing to show for it.
    fn card_view<'a>(
        &'a self,
        modal: &'a ActiveModal,
        access: UiAccessSettings,
    ) -> Option<Element<'a, Message>> {
        match modal {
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
            ActiveModal::WifiPassword => {
                Some(views::system_cards::wifi_password(&self.sys, access))
            }
            ActiveModal::WifiDetails(name) => {
                Some(views::system_cards::wifi_details(&self.sys, name, access))
            }
            ActiveModal::WifiPhone => Some(views::system_cards::wifi_phone(&self.sys, access)),
            ActiveModal::ConfirmPower(action) => {
                Some(views::system_cards::confirm_power(*action, access))
            }
            ActiveModal::UpdatePrompt => views::system_cards::update_prompt(&self.sys, access),
            ActiveModal::SetupSkipWifi => Some(views::setup::panes::skip_wifi_card(access)),
            ActiveModal::ConfirmErase => Some(views::system_cards::confirm_erase(access)),
        }
    }

    /// The Home Screen: the glow, and the dashboard over it.
    fn home_view(&self, access: UiAccessSettings) -> Element<'_, Message> {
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
            energy,
            palette: self.snapshot.sonos.palette,
            alert: self.active_doorbell.is_some(),
            reduce_motion: access.reduce_motion,
            paused: self.backlight.is_dimmed(),
            instant: self.smoke_test.enabled,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into();

        let dashboard = views::dashboard::view(
            &self.snapshot,
            &self.prefs,
            self.viewport,
            self.weather_availability(),
            self.is_demo(),
            self.sys.badge(),
            self.wall.now(),
            access,
        );

        stack![aura, dashboard]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}

/// Rounds the corners of a picture (album art, a camera frame) with Apple's continuous curve,
/// the same one every panel and button is drawn with.
fn rgba_to_rounded_handle(frame: &RgbaFrame, radius: f32) -> image::Handle {
    let (w, h) = (frame.width, frame.height);
    let radius = radius.min(w.min(h) as f32 * 0.45);
    let mut bytes = frame.data.as_ref().clone();

    if radius >= 1.0 && w > 4 && h > 4 {
        let size = (w as f32, h as f32);
        // Only the corners need work: the curve never reaches further in than this.
        let reach = (radius * crate::theme::CORNER_EXTENT).ceil() as u32 + 1;
        for y in (0..h).filter(|y| *y < reach || *y >= h.saturating_sub(reach)) {
            for x in (0..w).filter(|x| *x < reach || *x >= w.saturating_sub(reach)) {
                let distance = crate::theme::continuous_corner_distance(
                    (x as f32 + 0.5, y as f32 + 0.5),
                    size,
                    radius,
                );
                let coverage = (0.5 - distance).clamp(0.0, 1.0);
                if coverage < 1.0 {
                    let alpha = ((y * w + x) * 4 + 3) as usize;
                    bytes[alpha] = (f32::from(bytes[alpha]) * coverage) as u8;
                }
            }
        }
    }

    image::Handle::from_rgba(w, h, bytes)
}

/// Moves every list on screen to its end, for a picture of the bottom of a long pane.
struct ToTheEnd;

impl iced::advanced::widget::Operation for ToTheEnd {
    fn container(
        &mut self,
        _id: Option<&iced::advanced::widget::Id>,
        _bounds: iced::Rectangle,
        operate_on_children: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation),
    ) {
        operate_on_children(self);
    }

    fn scrollable(
        &mut self,
        state: &mut dyn iced::advanced::widget::operation::Scrollable,
        _id: Option<&iced::advanced::widget::Id>,
        _bounds: iced::Rectangle,
        _content_bounds: iced::Rectangle,
        _translation: iced::Vector,
    ) {
        state.snap_to(iced::advanced::widget::operation::scrollable::RelativeOffset::END);
    }
}

/// `--capture` takes its picture this long after starting, once the first data has arrived.
const CAPTURE_AFTER: Duration = Duration::from_secs(5);
/// How long a banner stays before it lifts away by itself.
const TOAST_VISIBLE: Duration = Duration::from_secs(6);
/// `--bench` starts a transition this often: long enough for each to finish.
const BENCH_BEAT: Duration = Duration::from_millis(1400);

/// Screenshot runs: how many clock ticks a stage that resizes the window waits at most for the
/// new size to arrive, and how many it then gives the screen to be drawn at that size.
const SIZE_DEADLINE_FRAMES: u64 = 240;
const SIZE_SETTLE_FRAMES: u64 = 12;

/// Screenshot runs: how many ticks the hand clock stands still before the picture is asked for.
/// The picture is of the frame drawn last, so at least one frame must have been drawn at the
/// moment the clock stopped; frames come with every tick, and three leave room to spare.
const FREEZE_TICKS: u32 = 3;

/// Screenshot runs: the hand clock's time on entering a stage. Every stage starts at its own
/// fixed time, whatever the stages before it took, and later than any of them reached, so
/// nothing already moving is sent back in time.
fn smoke_stage_start(stage: u8) -> f64 {
    clock::SCRIPT_START + 60.0 * (f64::from(stage) + 1.0)
}

fn capture_window_png(path: String) -> Task<Message> {
    iced::window::get_latest().and_then(move |id| {
        let p = path.clone();
        iced::window::screenshot(id).map(move |shot| Message::ScreenshotCaptured(p.clone(), shot))
    })
}

/// Tracks whether a touch or click landed since the last tick (for the idle-dim timer) and
/// whether the screen is currently dimmed (so a touch wakes it immediately via `UserActivity`).
static TOUCH_SEEN: AtomicBool = AtomicBool::new(false);
static SCREEN_DIMMED: AtomicBool = AtomicBool::new(false);

/// How long non-urgent ticks and background events are held while a stage transition plays.
/// Matches the spring durations in `motion::tuning` (~0.40–0.42 s, or ~0.30 s with Reduce
/// Motion, or ~0.50 s for the Setup Assistant page push). Closing transitions release early
/// as soon as `LayerGone` arrives.
const TRANSITION_HOLD: Duration = Duration::from_millis(480);
const TRANSITION_HOLD_REDUCED: Duration = Duration::from_millis(350);
const TRANSITION_HOLD_PAGER: Duration = Duration::from_millis(550);

/// Holds non-urgent ticks and background device updates while a stage transition is playing so
/// no view rebuild interrupts a moving frame, then wakes listeners immediately once it settles.
struct TransitionGate {
    enabled: bool,
    until: Mutex<Option<Instant>>,
    notify: Notify,
}

impl TransitionGate {
    fn new(enabled: bool) -> Self {
        Self {
            enabled,
            until: Mutex::new(None),
            notify: Notify::new(),
        }
    }

    /// Holds non-urgent deliveries for at least `duration` from now.
    fn hold(&self, duration: Duration) {
        if !self.enabled {
            return;
        }
        let deadline = Instant::now() + duration;
        if let Ok(mut until) = self.until.lock() {
            *until = Some(match *until {
                Some(existing) if existing > deadline => existing,
                _ => deadline,
            });
        }
        self.notify.notify_waiters();
    }

    /// Releases any active hold immediately (e.g., when a closing layer reports `LayerGone`).
    fn release(&self) {
        if !self.enabled {
            return;
        }
        if let Ok(mut until) = self.until.lock() {
            *until = None;
        }
        self.notify.notify_waiters();
    }

    fn is_holding(&self) -> bool {
        if !self.enabled {
            return false;
        }
        self.until
            .lock()
            .ok()
            .and_then(|until| *until)
            .is_some_and(|deadline| deadline > Instant::now())
    }

    /// Waits until no transition hold is active.
    async fn wait_until_settled(&self) {
        if !self.enabled {
            return;
        }
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            // Register before reading `until` so a concurrent `release()` cannot be missed.
            notified.as_mut().enable();
            let deadline = self.until.lock().ok().and_then(|until| *until);
            match deadline {
                Some(deadline) if deadline > Instant::now() => {
                    tokio::select! {
                        _ = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {}
                        _ = notified => {}
                    }
                }
                _ => return,
            }
        }
    }
}

/// True for events that must be shown or heard immediately even during an active animation.
fn is_urgent_event(event: &HomeEvent) -> bool {
    match event {
        HomeEvent::DoorbellRang(_)
        | HomeEvent::DoorbellUpdated(_)
        | HomeEvent::PlayLocalChime
        | HomeEvent::AccountsUpdated(_)
        | HomeEvent::PairingSessionUpdated(_)
        | HomeEvent::WeatherSearchResults { .. }
        | HomeEvent::SetupUpdated { .. }
        | HomeEvent::System(_)
        | HomeEvent::Notice { .. } => true,
        HomeEvent::SnapshotReady(_)
        | HomeEvent::LightsUpdated(_)
        | HomeEvent::SonosUpdated(_)
        | HomeEvent::SpotifyUpdated(_)
        | HomeEvent::CamerasMetaUpdated(_)
        | HomeEvent::CameraFrame { .. }
        | HomeEvent::ClimateUpdated(_)
        | HomeEvent::WeatherUpdated(_)
        | HomeEvent::LinkStatusChanged { .. } => false,
    }
}

/// Queues a deferred background event, coalescing duplicates of the same kind so settling
/// triggers at most one update per subsystem.
fn push_deferred_event(queue: &mut Vec<HomeEvent>, event: HomeEvent) {
    queue.retain(|existing| !same_deferred_slot(existing, &event));
    queue.push(event);
}

fn same_deferred_slot(a: &HomeEvent, b: &HomeEvent) -> bool {
    match (a, b) {
        (HomeEvent::SnapshotReady(_), HomeEvent::SnapshotReady(_))
        | (HomeEvent::LightsUpdated(_), HomeEvent::LightsUpdated(_))
        | (HomeEvent::SonosUpdated(_), HomeEvent::SonosUpdated(_))
        | (HomeEvent::SpotifyUpdated(_), HomeEvent::SpotifyUpdated(_))
        | (HomeEvent::CamerasMetaUpdated(_), HomeEvent::CamerasMetaUpdated(_))
        | (HomeEvent::ClimateUpdated(_), HomeEvent::ClimateUpdated(_))
        | (HomeEvent::WeatherUpdated(_), HomeEvent::WeatherUpdated(_)) => true,
        (
            HomeEvent::CameraFrame {
                camera_id: id_a, ..
            },
            HomeEvent::CameraFrame {
                camera_id: id_b, ..
            },
        ) => id_a == id_b,
        (
            HomeEvent::LinkStatusChanged { app: app_a, .. },
            HomeEvent::LinkStatusChanged { app: app_b, .. },
        ) => app_a == app_b,
        _ => false,
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use homeview_core::models::SonosState;

    #[test]
    fn urgent_events_bypass_the_transition_gate_while_background_updates_are_coalesced() {
        assert!(is_urgent_event(&HomeEvent::PlayLocalChime));
        assert!(is_urgent_event(&HomeEvent::Notice {
            title: "Notice".into(),
            message: "Now".into(),
        }));
        assert!(!is_urgent_event(&HomeEvent::SonosUpdated(Box::new(
            SonosState::idle()
        ))));
        assert!(!is_urgent_event(&HomeEvent::LightsUpdated(Vec::new())));

        let mut queue = Vec::new();
        let mut first_sonos = SonosState::idle();
        first_sonos.track_title = "First".into();
        let mut second_sonos = SonosState::idle();
        second_sonos.track_title = "Second".into();

        push_deferred_event(&mut queue, HomeEvent::SonosUpdated(Box::new(first_sonos)));
        push_deferred_event(&mut queue, HomeEvent::LightsUpdated(Vec::new()));
        push_deferred_event(&mut queue, HomeEvent::SonosUpdated(Box::new(second_sonos)));

        assert_eq!(queue.len(), 2);
        assert!(matches!(queue[0], HomeEvent::LightsUpdated(_)));
        match &queue[1] {
            HomeEvent::SonosUpdated(state) => assert_eq!(state.track_title, "Second"),
            other => panic!("expected coalesced SonosUpdated, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn transition_gate_holds_until_released_and_never_holds_when_disabled() {
        let disabled = TransitionGate::new(false);
        disabled.hold(Duration::from_secs(5));
        assert!(!disabled.is_holding());
        disabled.wait_until_settled().await;

        let gate = Arc::new(TransitionGate::new(true));
        gate.hold(Duration::from_secs(5));
        assert!(gate.is_holding());

        let releaser = Arc::clone(&gate);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            releaser.release();
        });

        tokio::time::timeout(Duration::from_secs(1), gate.wait_until_settled())
            .await
            .expect("release wakes waiter promptly");
        assert!(!gate.is_holding());
    }
}
