//! The device hub.
//!
//! Owns the picture of the home that the screens draw, carries out commands from the screens on
//! the real devices, and keeps the picture up to date by asking the devices how they are.
//! All network work runs in background tasks that report back here, so one slow device never
//! holds up the rest.

mod audio;
mod cameras;
mod climate;
mod lights;
mod setup;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Local;
use homeview_core::accounts::{AccountStore, ConnectedAccount, IntegrationApp};
use homeview_core::config::HomeviewConfig;
use homeview_core::events::{EventBus, EventSink, HomeCommand, HomeEvent};
use homeview_core::models::{DoorbellAlert, HomeStateSnapshot};
use homeview_core::qr_portal::{
    build_pairing_session, detect_lan_ipv4, spawn_qr_portal_server, PairingRegistry, SharedPairing,
    DEFAULT_PORTAL_PORT,
};
use homeview_core::secrets::Secrets;
use homeview_core::setup::{LinkStatus, PortalRequest, SetupState};
use homeview_core::weather::{build_simulated_weather, SavedLocation};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

/// Where the hub keeps what it must remember between runs. `None` keeps everything in memory.
#[derive(Debug, Clone, Default)]
pub struct HubPaths {
    pub accounts: Option<PathBuf>,
    pub secrets: Option<PathBuf>,
}

/// Addresses of outside services. The defaults are the real ones; tests point them at local
/// stand-ins.
#[derive(Debug, Clone)]
pub struct HubEndpoints {
    pub hue_discovery_url: String,
    /// Used instead of `https://<bridge ip>` when set.
    pub hue_base_url: Option<String>,
    /// Used instead of `http://<speaker ip>:1400` when set.
    pub sonos_base_url: Option<String>,
    pub spotify_accounts_url: String,
    pub spotify_api_url: String,
    /// Port the phone setup page listens on.
    pub portal_port: u16,
    /// Where the search for WiZ lights is broadcast to.
    pub wiz_broadcast: String,
    /// Where the Eufy helper is looked for when no address has been typed.
    pub eufy_default_url: String,
}

impl Default for HubEndpoints {
    fn default() -> Self {
        Self {
            hue_discovery_url: homeview_lighting::hue::HUE_DISCOVERY_URL.to_string(),
            hue_base_url: None,
            sonos_base_url: None,
            spotify_accounts_url: "https://accounts.spotify.com".to_string(),
            spotify_api_url: "https://api.spotify.com".to_string(),
            portal_port: DEFAULT_PORTAL_PORT,
            wiz_broadcast: "255.255.255.255:38899".to_string(),
            eufy_default_url: setup::DEFAULT_EUFY_URL.to_string(),
        }
    }
}

/// Results coming back from background work.
pub(crate) enum HubMsg {
    Lights(lights::LightsMsg),
    Audio(audio::AudioMsg),
    Cameras(cameras::CamerasMsg),
    Climate(climate::ClimateMsg),
    Setup(setup::SetupMsg),
}

pub(crate) struct Hub {
    pub(crate) bus: EventSink,
    pub(crate) accounts: Arc<Mutex<AccountStore>>,
    pub(crate) secrets: Secrets,
    pub(crate) paths: HubPaths,
    pub(crate) endpoints: HubEndpoints,
    /// The display's address when the hub started.
    pub(crate) lan_ip: String,
    /// Write pairing links with the address the display has now rather than the one it
    /// started with: it may have joined a network since.
    pub(crate) follows_network: bool,
    pub(crate) state: HomeStateSnapshot,
    pub(crate) pairing: SharedPairing,
    pub(crate) portal_active: watch::Sender<bool>,
    pub(crate) tx: mpsc::UnboundedSender<HubMsg>,
    /// The search or connection attempt under way for each integration, so it can be cancelled.
    pub(crate) setup_tasks: HashMap<IntegrationApp, JoinHandle<()>>,
    pub(crate) lights: lights::Lights,
    pub(crate) audio: audio::Audio,
    pub(crate) cameras: cameras::Cameras,
    pub(crate) climate: climate::Climate,
    pub(crate) doorbell: Option<DoorbellAlert>,
    /// A connection attempt to the Eufy helper that has not been answered yet.
    pub(crate) eufy_setup: Option<setup::PendingEufy>,
    pub(crate) eufy_setup_url: String,
    /// Seconds since start, for spacing out the periodic checks.
    pub(crate) uptime_secs: u64,
}

/// Starts the hub. It runs until the command channel closes.
///
/// `lan_ip` is the display's address now. The links in pairing QR codes are written with
/// the address it has when each is made, because Wi-Fi can be set up after the start.
pub fn spawn_live_hub(
    cfg: HomeviewConfig,
    bus: EventBus,
    cmd_rx: mpsc::UnboundedReceiver<HomeCommand>,
    accounts: Arc<Mutex<AccountStore>>,
    paths: HubPaths,
    lan_ip: String,
) -> JoinHandle<()> {
    spawn_hub(
        cfg,
        bus,
        cmd_rx,
        accounts,
        paths,
        lan_ip,
        true,
        HubEndpoints::default(),
    )
}

/// As [`spawn_live_hub`], with the outside services' addresses given explicitly and
/// `lan_ip` used in every pairing link.
pub fn spawn_live_hub_with(
    cfg: HomeviewConfig,
    bus: EventBus,
    cmd_rx: mpsc::UnboundedReceiver<HomeCommand>,
    accounts: Arc<Mutex<AccountStore>>,
    paths: HubPaths,
    lan_ip: String,
    endpoints: HubEndpoints,
) -> JoinHandle<()> {
    spawn_hub(cfg, bus, cmd_rx, accounts, paths, lan_ip, false, endpoints)
}

#[allow(clippy::too_many_arguments)]
fn spawn_hub(
    cfg: HomeviewConfig,
    bus: EventBus,
    mut cmd_rx: mpsc::UnboundedReceiver<HomeCommand>,
    accounts: Arc<Mutex<AccountStore>>,
    paths: HubPaths,
    lan_ip: String,
    follows_network: bool,
    endpoints: HubEndpoints,
) -> JoinHandle<()> {
    let pairing: SharedPairing = Arc::new(Mutex::new(PairingRegistry::default()));
    let (portal_active, portal_active_rx) = watch::channel(false);
    let (portal_tx, mut portal_rx) = mpsc::unbounded_channel::<PortalRequest>();
    spawn_qr_portal_server(
        endpoints.portal_port,
        Arc::clone(&accounts),
        Arc::clone(&pairing),
        portal_active_rx,
        portal_tx,
    );

    // Keep only the publishing half: holding the whole bus would keep the command channel
    // open, and the hub would never notice that the application has gone.
    let bus = bus.sink();

    tokio::spawn(async move {
        let (tx, mut rx) = mpsc::unbounded_channel::<HubMsg>();
        let secrets = paths
            .secrets
            .as_deref()
            .map(Secrets::load)
            .unwrap_or_default();
        // The weather on screen comes from the weather service; this copy is never drawn.
        let presets = SavedLocation::default_presets();
        let weather = build_simulated_weather(&presets[0], &presets);
        let state = HomeStateSnapshot::empty(&cfg.climate, weather);

        let mut hub = Hub {
            lights: lights::Lights::default(),
            audio: audio::Audio::default(),
            cameras: cameras::Cameras::new(&cfg),
            climate: climate::Climate::new(&cfg),
            bus,
            accounts,
            secrets,
            paths,
            endpoints,
            lan_ip,
            follows_network,
            state,
            pairing,
            portal_active,
            tx,
            setup_tasks: HashMap::new(),
            doorbell: None,
            eufy_setup: None,
            eufy_setup_url: String::new(),
            uptime_secs: 0,
        };
        hub.start();

        let mut fast = tokio::time::interval(Duration::from_millis(100));
        let mut second = tokio::time::interval(Duration::from_secs(1));
        // After a busy moment carry on from now rather than firing every missed tick at once.
        fast.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        second.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                cmd = cmd_rx.recv() => {
                    let Some(cmd) = cmd else { break };
                    hub.handle_command(cmd);
                }
                Some(msg) = rx.recv() => hub.handle_msg(msg),
                Some(request) = portal_rx.recv() => hub.handle_portal_request(request),
                _ = fast.tick() => hub.on_fast_tick(),
                _ = second.tick() => hub.on_second(),
            }
        }
        hub.shutdown();
    })
}

impl Hub {
    /// Connects to everything that was set up before and publishes the first picture.
    fn start(&mut self) {
        for app in IntegrationApp::ALL {
            self.state.links.insert(app, LinkStatus::NotSetUp);
        }
        self.start_hue();
        self.start_wiz();
        self.start_sonos();
        self.start_spotify();
        self.start_cameras();
        self.start_climate();
        self.publish_snapshot();
    }

    fn shutdown(&mut self) {
        for (_, task) in self.setup_tasks.drain() {
            task.abort();
        }
        self.stop_cameras();
    }

    fn handle_command(&mut self, cmd: HomeCommand) {
        match cmd {
            HomeCommand::ToggleLight { id } => self.toggle_light(&id),
            HomeCommand::SetLightPower { id, on } => self.change_light(
                &id,
                homeview_core::models::LightChange {
                    on: Some(on),
                    ..Default::default()
                },
            ),
            HomeCommand::SetLightBrightness { id, brightness } => self.change_light(
                &id,
                homeview_core::models::LightChange {
                    brightness: Some(brightness.clamp(1, 100)),
                    ..Default::default()
                },
            ),
            HomeCommand::SetLightKelvin { id, kelvin } => self.change_light(
                &id,
                homeview_core::models::LightChange {
                    kelvin: Some(kelvin.clamp(2000, 6500)),
                    ..Default::default()
                },
            ),
            HomeCommand::SetLightRgb { id, rgb } => self.change_light(
                &id,
                homeview_core::models::LightChange {
                    rgb: Some(rgb),
                    ..Default::default()
                },
            ),
            HomeCommand::SetRoomPower { room, on } => self.set_room_power(&room, on),

            HomeCommand::SetSonosVolume { volume } => self.set_volume(volume),
            HomeCommand::SetSonosMute { muted } => self.set_mute(muted),
            HomeCommand::SeekSonosPosition { position_secs } => self.seek(position_secs),
            HomeCommand::SonosTransport(action) => self.transport(action),
            HomeCommand::PlaySpotifyPlaylist { playlist_id } => self.play_playlist(&playlist_id),
            HomeCommand::PlaySpotifyTrack { track_id } => self.play_track(&track_id),
            HomeCommand::SearchSpotify { query } => self.search_spotify(query),

            HomeCommand::SelectActiveCamera { camera_id } => self.watch_camera(camera_id),
            HomeCommand::SetCameraPreview(on) => {
                if !on {
                    self.watch_camera(None);
                }
            }
            HomeCommand::TestDoorbell => self.ring_doorbell(None),
            HomeCommand::MuteDoorbellChime => {
                if let Some(alert) = self.doorbell.as_mut() {
                    alert.chime_muted = true;
                    let alert = alert.clone();
                    self.publish(HomeEvent::DoorbellUpdated(Some(alert)));
                }
            }
            HomeCommand::DismissDoorbell => self.dismiss_doorbell(),

            HomeCommand::SetTargetTemperature { celsius } => self.set_target(celsius),
            HomeCommand::AdjustTargetTemperature { delta } => {
                self.set_target(self.state.climate.target_celsius + delta);
            }
            HomeCommand::SetHvacMode { mode } => self.set_hvac_mode(mode),

            HomeCommand::RequestSnapshot => {
                self.publish_snapshot();
                self.publish(HomeEvent::DoorbellUpdated(self.doorbell.clone()));
            }
            HomeCommand::SetPairingPortalActive(active) => {
                if !active {
                    // Leaving setup invalidates every code that was on screen.
                    self.pairing
                        .lock()
                        .expect("pairing registry poisoned")
                        .clear();
                }
                let _ = self.portal_active.send(active);
            }
            HomeCommand::RefreshPairingQr { app } => self.publish_pairing_qr(app),
            HomeCommand::StartDiscovery { app } => self.start_discovery(app),
            HomeCommand::ChooseFoundDevice { app, device } => self.choose_device(app, device),
            HomeCommand::CancelSetup { app } => self.cancel_setup(app),
            HomeCommand::SignOutApp { app } => self.sign_out(app),
            HomeCommand::ForgetEverything => self.forget_everything(),
        }
    }

    fn handle_msg(&mut self, msg: HubMsg) {
        match msg {
            HubMsg::Lights(msg) => self.on_lights_msg(msg),
            HubMsg::Audio(msg) => self.on_audio_msg(msg),
            HubMsg::Cameras(msg) => self.on_cameras_msg(msg),
            HubMsg::Climate(msg) => self.on_climate_msg(msg),
            HubMsg::Setup(msg) => self.on_setup_msg(msg),
        }
    }

    /// Ten times a second: send on whatever sliders have queued up.
    fn on_fast_tick(&mut self) {
        self.flush_lights();
        self.flush_audio();
    }

    fn on_second(&mut self) {
        self.uptime_secs += 1;
        self.tick_doorbell();
        self.tick_lights();
        self.tick_audio();
        self.tick_cameras();
        self.tick_climate();
    }

    // ---- Shared helpers ------------------------------------------------------------------

    pub(crate) fn publish(&self, event: HomeEvent) {
        self.bus.publish_event(event);
    }

    /// Tells the person at the display that something did not work.
    pub(crate) fn notice(&self, title: &str, message: impl Into<String>) {
        let message = message.into();
        tracing::warn!("{title}: {message}");
        self.publish(HomeEvent::Notice {
            title: title.to_string(),
            message,
        });
    }

    pub(crate) fn publish_snapshot(&self) {
        self.publish(HomeEvent::SnapshotReady(Box::new(self.state.clone())));
        self.publish(HomeEvent::AccountsUpdated(self.accounts_snapshot()));
    }

    pub(crate) fn set_link(&mut self, app: IntegrationApp, status: LinkStatus) {
        if self.state.link(app) == status {
            return;
        }
        tracing::info!("{} is now {:?}", app.title(), status);
        self.state.links.insert(app, status.clone());
        self.publish(HomeEvent::LinkStatusChanged { app, status });
    }

    pub(crate) fn set_setup(&self, app: IntegrationApp, state: SetupState) {
        self.publish(HomeEvent::SetupUpdated { app, state });
    }

    pub(crate) fn accounts_snapshot(&self) -> AccountStore {
        self.accounts
            .lock()
            .expect("account store poisoned")
            .clone()
    }

    pub(crate) fn account(&self, app: IntegrationApp) -> Option<ConnectedAccount> {
        self.accounts
            .lock()
            .expect("account store poisoned")
            .get(app)
            .cloned()
    }

    /// Changes the saved setup details, writes them to disk and tells the screens.
    pub(crate) fn update_accounts(&self, change: impl FnOnce(&mut AccountStore)) {
        let snapshot = {
            let mut guard = self.accounts.lock().expect("account store poisoned");
            change(&mut guard);
            if let Some(path) = &self.paths.accounts {
                if let Err(err) = guard.save_to_path(path) {
                    tracing::warn!("Could not save {}: {:#}", path.display(), err);
                }
            }
            guard.clone()
        };
        self.publish(HomeEvent::AccountsUpdated(snapshot));
    }

    /// Records an integration as set up.
    pub(crate) fn save_account(
        &self,
        app: IntegrationApp,
        display_name: impl Into<String>,
        account_id: impl Into<String>,
        detail: impl Into<String>,
    ) {
        let account = ConnectedAccount {
            app,
            display_name: display_name.into(),
            account_id: account_id.into(),
            plan_or_detail: detail.into(),
            connected_at: homeview_i18n::date(
                homeview_i18n::DatePattern::ShortDateAndTime,
                Local::now().naive_local(),
            ),
        };
        self.update_accounts(|store| store.set_account(account));
    }

    /// Updates the secondary line of a saved integration (for example the number of lights).
    pub(crate) fn set_account_detail(&self, app: IntegrationApp, detail: String) {
        let unchanged = self
            .account(app)
            .map(|a| a.plan_or_detail == detail)
            .unwrap_or(true);
        if unchanged {
            return;
        }
        self.update_accounts(|store| {
            if let Some(account) = store.accounts.get_mut(&app) {
                account.plan_or_detail = detail;
            }
        });
    }

    pub(crate) fn save_secrets(&self) {
        if let Some(path) = &self.paths.secrets {
            if let Err(err) = self.secrets.save(path) {
                tracing::warn!("Could not save {}: {:#}", path.display(), err);
            }
        }
    }

    fn publish_pairing_qr(&self, app: IntegrationApp) {
        let code = self
            .pairing
            .lock()
            .expect("pairing registry poisoned")
            .issue(app);
        let lan_ip = if self.follows_network {
            detect_lan_ipv4()
        } else {
            self.lan_ip.clone()
        };
        let session = build_pairing_session(app, &lan_ip, self.endpoints.portal_port, &code);
        self.publish(HomeEvent::PairingSessionUpdated(session));
    }

    /// Runs `work` in the background and delivers its result back to the hub.
    pub(crate) fn spawn_job<F>(&self, work: F) -> JoinHandle<()>
    where
        F: std::future::Future<Output = HubMsg> + Send + 'static,
    {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let _ = tx.send(work.await);
        })
    }
}

/// Turns an error into one line short enough for a banner.
pub(crate) fn plain(err: &anyhow::Error) -> String {
    const LIMIT: usize = 180;
    let text = format!("{err:#}");
    if text.chars().count() > LIMIT {
        let cut: String = text.chars().take(LIMIT).collect();
        format!("{cut}…")
    } else {
        text
    }
}
