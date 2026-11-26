//! Shared pieces for the hub's end-to-end tests: a harness that starts a hub on temporary
//! files, an event recorder with clear failure messages, and local stand-ins for a Hue Bridge,
//! WiZ bulbs, a Sonos speaker, Spotify, the eufy-security-ws helper and a thermostat.
//! Nothing here touches the real network.

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use homeview_core::accounts::{AccountStore, ConnectedAccount, IntegrationApp, SavedWizBulb};
use homeview_core::config::HomeviewConfig;
use homeview_core::events::{EventBus, HomeCommand, HomeEvent};
use homeview_core::models::{
    CameraFeedInfo, ClimateState, LightDevice, SonosState, SpotifyCatalog,
};
use homeview_core::secrets::Secrets;
use homeview_core::setup::{LinkStatus, SetupState};
use homeview_hub::{spawn_live_hub_with, HubEndpoints, HubPaths};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

/// How long to wait for something the hub should do promptly. Only reached when a test fails.
pub const WAIT: Duration = Duration::from_secs(10);

/// An address nothing listens on, for endpoints a test does not use. Keeps a mistake in a test
/// from reaching a real service.
pub const NOWHERE: &str = "http://127.0.0.1:9";

// ---------------------------------------------------------------------------------------------
// Temporary files
// ---------------------------------------------------------------------------------------------

/// A directory under the system temp dir that is removed when dropped.
pub struct TempDir {
    pub path: PathBuf,
}

impl TempDir {
    pub fn new(test_name: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "homeview-hub-e2e-{}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst),
            test_name
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("could not create a temp dir for the test");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// A port that was free a moment ago on every interface, for the phone setup page.
pub fn free_port() -> u16 {
    std::net::TcpListener::bind("0.0.0.0:0")
        .expect("could not find a free port")
        .local_addr()
        .unwrap()
        .port()
}

/// A loopback port that refuses connections.
pub fn closed_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("could not find a free port")
        .local_addr()
        .unwrap()
        .port()
}

// ---------------------------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------------------------

/// One line per event, short enough to list in a failure message.
pub fn brief(event: &HomeEvent) -> String {
    match event {
        HomeEvent::SnapshotReady(snapshot) => format!(
            "SnapshotReady(lights={}, cameras={}, sonos_online={}, spotify_auth={})",
            snapshot.lights.len(),
            snapshot.cameras.len(),
            snapshot.sonos.online,
            snapshot.spotify.authenticated
        ),
        HomeEvent::LightsUpdated(lights) => {
            let each: Vec<String> = lights
                .iter()
                .map(|l| {
                    format!(
                        "{}={}{}{}",
                        l.name,
                        if l.on { "on" } else { "off" },
                        l.brightness,
                        if l.reachable { "" } else { "(unreachable)" }
                    )
                })
                .collect();
            format!("LightsUpdated[{}]", each.join(", "))
        }
        HomeEvent::SonosUpdated(s) => format!(
            "SonosUpdated(online={}, speaker={:?}, {:?}, vol={}, muted={}, title={:?}, pos={}, art={})",
            s.online,
            s.speaker_name,
            s.transport,
            s.volume,
            s.muted,
            s.track_title,
            s.position_secs,
            s.album_art.is_some()
        ),
        HomeEvent::SpotifyUpdated(c) => format!(
            "SpotifyUpdated(auth={}, label={:?}, playlists={}, tracks={}, query={:?}, results={}, searching={}, covers={})",
            c.authenticated,
            c.account_label,
            c.playlists.len(),
            c.tracks.len(),
            c.search_query,
            c.search_results.len(),
            c.searching,
            c.playlists.iter().filter(|p| p.art.is_some()).count()
                + c.tracks.iter().filter(|t| t.art.is_some()).count()
        ),
        HomeEvent::CamerasMetaUpdated(cameras) => {
            let each: Vec<String> = cameras
                .iter()
                .map(|c| format!("{}:{:?}{}", c.id, c.feed, if c.online { "" } else { "(offline)" }))
                .collect();
            format!("CamerasMetaUpdated[{}]", each.join(", "))
        }
        HomeEvent::CameraFrame { camera_id, frame } => {
            format!("CameraFrame({camera_id}, {}x{})", frame.width, frame.height)
        }
        HomeEvent::DoorbellRang(alert) => format!(
            "DoorbellRang(camera={:?}, remaining={})",
            alert.camera_id, alert.remaining_secs
        ),
        HomeEvent::DoorbellUpdated(alert) => match alert {
            Some(alert) => format!(
                "DoorbellUpdated(remaining={}, muted={})",
                alert.remaining_secs, alert.chime_muted
            ),
            None => "DoorbellUpdated(None)".to_string(),
        },
        HomeEvent::PlayLocalChime => "PlayLocalChime".to_string(),
        HomeEvent::ClimateUpdated(c) => format!(
            "ClimateUpdated(target={}, mode={:?}, pending={}, thermostat={}, pi={}@{}, external={}, history={})",
            c.target_celsius,
            c.mode,
            c.api_pending_sync,
            c.thermostat_available,
            if c.pi_sensor.online { "online" } else { "offline" },
            c.pi_sensor.temperature_c,
            c.external_sensors.len(),
            c.history_24h.len()
        ),
        HomeEvent::AccountsUpdated(store) => {
            let mut each: Vec<String> = store
                .accounts
                .values()
                .map(|a| format!("{:?}={:?}/{:?}", a.app, a.display_name, a.plan_or_detail))
                .collect();
            each.sort();
            format!("AccountsUpdated[{}; wiz_bulbs={}]", each.join(", "), store.wiz_bulbs.len())
        }
        HomeEvent::PairingSessionUpdated(session) => {
            format!("PairingSessionUpdated({:?})", session.app)
        }
        HomeEvent::WeatherUpdated(_) => "WeatherUpdated".to_string(),
        HomeEvent::WeatherSearchResults { query, .. } => format!("WeatherSearchResults({query:?})"),
        HomeEvent::SetupUpdated { app, state } => format!("SetupUpdated({app:?}, {state:?})"),
        HomeEvent::LinkStatusChanged { app, status } => {
            format!("LinkStatusChanged({app:?}, {status:?})")
        }
        HomeEvent::Notice { title, message } => format!("Notice({title:?}, {message:?})"),
        // Wi-Fi, updates and power: the hub never publishes these.
        HomeEvent::System(_) => "System".to_string(),
    }
}

/// Records every event the hub publishes.
///
/// Waiting looks at everything since the last [`Events::mark`], so within one step of a test the
/// order in which the hub happens to publish unrelated events does not matter. Call `mark` before
/// sending a command to look only at what follows it.
pub struct Events {
    rx: broadcast::Receiver<HomeEvent>,
    history: Vec<(Instant, HomeEvent)>,
    mark: usize,
    matched_at: Option<Instant>,
}

impl Events {
    pub fn new(rx: broadcast::Receiver<HomeEvent>) -> Self {
        Self {
            rx,
            history: Vec::new(),
            mark: 0,
            matched_at: None,
        }
    }

    fn record(&mut self, event: HomeEvent) {
        self.history.push((Instant::now(), event));
    }

    /// Takes in everything already published without waiting.
    pub fn pump(&mut self) {
        loop {
            match self.rx.try_recv() {
                Ok(event) => self.record(event),
                Err(TryRecvError::Lagged(_)) => continue,
                Err(TryRecvError::Empty) | Err(TryRecvError::Closed) => break,
            }
        }
    }

    /// Forgets everything published so far: later waits only see newer events.
    pub fn mark(&mut self) {
        self.pump();
        self.mark = self.history.len();
    }

    /// Receives one more event. False when `deadline` passes first.
    async fn pull(&mut self, deadline: tokio::time::Instant) -> bool {
        loop {
            match tokio::time::timeout_at(deadline, self.rx.recv()).await {
                Ok(Ok(event)) => {
                    self.record(event);
                    return true;
                }
                Ok(Err(RecvError::Lagged(_))) => continue,
                Ok(Err(RecvError::Closed)) => {
                    // The hub is gone; nothing more will come. Wait out the deadline so the
                    // caller reports what it was waiting for.
                    tokio::time::sleep_until(deadline).await;
                    return false;
                }
                Err(_) => return false,
            }
        }
    }

    fn describe_since_mark(&self) -> String {
        let events = &self.history[self.mark..];
        if events.is_empty() {
            return "  (none)".to_string();
        }
        let skip = events.len().saturating_sub(60);
        let mut lines: Vec<String> = Vec::new();
        if skip > 0 {
            lines.push(format!("  ... {skip} earlier events ..."));
        }
        let first = events[0].0;
        for (at, event) in &events[skip..] {
            lines.push(format!(
                "  +{:>6} ms  {}",
                at.duration_since(first).as_millis(),
                brief(event)
            ));
        }
        lines.join("\n")
    }

    /// Waits until an event since the mark satisfies `pick`. The mark stays where it is.
    pub async fn seen<T>(
        &mut self,
        what: &str,
        timeout: Duration,
        mut pick: impl FnMut(&HomeEvent) -> Option<T>,
    ) -> T {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut at = self.mark;
        loop {
            while at < self.history.len() {
                let (when, event) = &self.history[at];
                if let Some(found) = pick(event) {
                    self.matched_at = Some(*when);
                    return found;
                }
                at += 1;
            }
            if !self.pull(deadline).await {
                panic!(
                    "timed out after {timeout:?} waiting for {what}.\nEvents since the last mark:\n{}",
                    self.describe_since_mark()
                );
            }
        }
    }

    /// As [`Events::seen`], and moves the mark just past the event that matched, so the next
    /// wait only sees what came after it.
    pub async fn next<T>(
        &mut self,
        what: &str,
        timeout: Duration,
        mut pick: impl FnMut(&HomeEvent) -> Option<T>,
    ) -> T {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            while self.mark < self.history.len() {
                let (when, event) = &self.history[self.mark];
                let when = *when;
                let found = pick(event);
                self.mark += 1;
                if let Some(found) = found {
                    self.matched_at = Some(when);
                    return found;
                }
            }
            if !self.pull(deadline).await {
                panic!("timed out after {timeout:?} waiting for {what} (no matching event followed the previous step)");
            }
        }
    }

    /// When the event matched by the last `seen` / `next` was received.
    pub fn matched_at(&self) -> Instant {
        self.matched_at.expect("nothing has matched yet")
    }

    /// Fails if an event since the mark, or arriving within `window`, satisfies `bad`.
    pub async fn none_for(
        &mut self,
        what: &str,
        window: Duration,
        mut bad: impl FnMut(&HomeEvent) -> bool,
    ) {
        let deadline = tokio::time::Instant::now() + window;
        let mut at = self.mark;
        loop {
            while at < self.history.len() {
                if bad(&self.history[at].1) {
                    panic!(
                        "expected no {what}, but saw: {}\nEvents since the last mark:\n{}",
                        brief(&self.history[at].1),
                        self.describe_since_mark()
                    );
                }
                at += 1;
            }
            if !self.pull(deadline).await {
                return;
            }
        }
    }

    /// Everything since the mark, after waiting `window` for more to arrive.
    pub async fn collect_for(&mut self, window: Duration) -> Vec<HomeEvent> {
        let deadline = tokio::time::Instant::now() + window;
        while self.pull(deadline).await {}
        self.since_mark()
    }

    pub fn since_mark(&mut self) -> Vec<HomeEvent> {
        self.pump();
        self.history[self.mark..]
            .iter()
            .map(|(_, event)| event.clone())
            .collect()
    }

    /// Everything since the mark with the time each event was received.
    pub fn timed_since_mark(&mut self) -> Vec<(Instant, HomeEvent)> {
        self.pump();
        self.history[self.mark..].to_vec()
    }

    // ---- Typed shortcuts ------------------------------------------------------------------

    pub async fn lights(
        &mut self,
        what: &str,
        timeout: Duration,
        ok: impl Fn(&[LightDevice]) -> bool,
    ) -> Vec<LightDevice> {
        self.seen(what, timeout, |event| match event {
            HomeEvent::LightsUpdated(lights) if ok(lights) => Some(lights.clone()),
            _ => None,
        })
        .await
    }

    pub async fn sonos(
        &mut self,
        what: &str,
        timeout: Duration,
        ok: impl Fn(&SonosState) -> bool,
    ) -> SonosState {
        self.seen(what, timeout, |event| match event {
            HomeEvent::SonosUpdated(state) if ok(state) => Some((**state).clone()),
            _ => None,
        })
        .await
    }

    pub async fn spotify(
        &mut self,
        what: &str,
        timeout: Duration,
        ok: impl Fn(&SpotifyCatalog) -> bool,
    ) -> SpotifyCatalog {
        self.seen(what, timeout, |event| match event {
            HomeEvent::SpotifyUpdated(catalog) if ok(catalog) => Some((**catalog).clone()),
            _ => None,
        })
        .await
    }

    pub async fn cameras(
        &mut self,
        what: &str,
        timeout: Duration,
        ok: impl Fn(&[CameraFeedInfo]) -> bool,
    ) -> Vec<CameraFeedInfo> {
        self.seen(what, timeout, |event| match event {
            HomeEvent::CamerasMetaUpdated(cameras) if ok(cameras) => Some(cameras.clone()),
            _ => None,
        })
        .await
    }

    pub async fn climate(
        &mut self,
        what: &str,
        timeout: Duration,
        ok: impl Fn(&ClimateState) -> bool,
    ) -> ClimateState {
        self.seen(what, timeout, |event| match event {
            HomeEvent::ClimateUpdated(climate) if ok(climate) => Some((**climate).clone()),
            _ => None,
        })
        .await
    }

    pub async fn link(
        &mut self,
        app: IntegrationApp,
        what: &str,
        timeout: Duration,
        ok: impl Fn(&LinkStatus) -> bool,
    ) -> LinkStatus {
        self.seen(what, timeout, |event| match event {
            HomeEvent::LinkStatusChanged { app: a, status } if *a == app && ok(status) => {
                Some(status.clone())
            }
            _ => None,
        })
        .await
    }

    pub async fn online(&mut self, app: IntegrationApp) {
        self.link(
            app,
            &format!("LinkStatusChanged {{ {app:?}, Online }}"),
            WAIT,
            |status| *status == LinkStatus::Online,
        )
        .await;
    }

    pub async fn setup(
        &mut self,
        app: IntegrationApp,
        what: &str,
        timeout: Duration,
        ok: impl Fn(&SetupState) -> bool,
    ) -> SetupState {
        self.seen(what, timeout, |event| match event {
            HomeEvent::SetupUpdated { app: a, state } if *a == app && ok(state) => {
                Some(state.clone())
            }
            _ => None,
        })
        .await
    }

    pub async fn accounts(
        &mut self,
        what: &str,
        timeout: Duration,
        ok: impl Fn(&AccountStore) -> bool,
    ) -> AccountStore {
        self.seen(what, timeout, |event| match event {
            HomeEvent::AccountsUpdated(store) if ok(store) => Some(store.clone()),
            _ => None,
        })
        .await
    }

    /// Waits for a notice whose title contains `title_part`; returns its message.
    pub async fn notice(&mut self, title_part: &str, timeout: Duration) -> String {
        self.seen(
            &format!("a Notice whose title contains {title_part:?}"),
            timeout,
            |event| match event {
                HomeEvent::Notice { title, message } if title.contains(title_part) => {
                    Some(message.clone())
                }
                _ => None,
            },
        )
        .await
    }
}

/// The light with this id, or a failure naming the ids that were there.
pub fn light<'a>(lights: &'a [LightDevice], id: &str) -> &'a LightDevice {
    lights.iter().find(|l| l.id == id).unwrap_or_else(|| {
        panic!(
            "no light with id {id:?}; the list has {:?}",
            lights.iter().map(|l| l.id.as_str()).collect::<Vec<_>>()
        )
    })
}

pub fn is_on(lights: &[LightDevice], id: &str) -> Option<bool> {
    lights.iter().find(|l| l.id == id).map(|l| l.on)
}

pub fn feed_of(cameras: &[CameraFeedInfo], id: &str) -> Option<homeview_core::models::FeedState> {
    cameras.iter().find(|c| c.id == id).map(|c| c.feed.clone())
}

// ---------------------------------------------------------------------------------------------
// The hub under test
// ---------------------------------------------------------------------------------------------

/// What a hub is started with.
pub struct HubSetup {
    pub cfg: HomeviewConfig,
    pub store: AccountStore,
    pub secrets: Option<Secrets>,
    pub endpoints: HubEndpoints,
    pub dir: TempDir,
    pub paths: HubPaths,
}

impl HubSetup {
    /// A hub with nothing set up, its files in a fresh temp dir, and every outside address
    /// pointing nowhere.
    pub fn new(test_name: &str) -> Self {
        let dir = TempDir::new(test_name);
        let paths = HubPaths {
            accounts: Some(dir.path.join("accounts.json")),
            secrets: Some(dir.path.join("secrets.json")),
        };
        Self {
            cfg: HomeviewConfig::default(),
            store: AccountStore::default(),
            secrets: None,
            endpoints: HubEndpoints {
                hue_discovery_url: format!("{NOWHERE}/discovery"),
                hue_base_url: Some(NOWHERE.to_string()),
                sonos_base_url: Some(NOWHERE.to_string()),
                spotify_accounts_url: NOWHERE.to_string(),
                spotify_api_url: NOWHERE.to_string(),
                portal_port: free_port(),
                wiz_broadcast: "127.0.0.1:9".to_string(),
                eufy_default_url: "ws://127.0.0.1:9".to_string(),
            },
            dir,
            paths,
        }
    }

    /// Adds a saved integration, as an earlier setup would have left it.
    pub fn account(mut self, app: IntegrationApp, display_name: &str, account_id: &str) -> Self {
        self.store.set_account(ConnectedAccount {
            app,
            display_name: display_name.to_string(),
            account_id: account_id.to_string(),
            plan_or_detail: "Connected".to_string(),
            connected_at: "Nov 23, 2026 · 10:00".to_string(),
        });
        self
    }

    pub fn wiz_bulb(mut self, mac: &str, ip: &str, name: &str, room: &str) -> Self {
        self.store.wiz_bulbs.push(SavedWizBulb {
            mac: mac.to_string(),
            ip: ip.to_string(),
            name: name.to_string(),
            room: room.to_string(),
            module_name: Some("ESP01_SHRGB1C_31".to_string()),
        });
        self
    }

    /// Writes `secrets.json` before the hub starts.
    pub fn secrets(mut self, secrets: Secrets) -> Self {
        self.secrets = Some(secrets);
        self
    }

    pub fn endpoints(mut self, change: impl FnOnce(&mut HubEndpoints)) -> Self {
        change(&mut self.endpoints);
        self
    }

    pub fn cfg(mut self, change: impl FnOnce(&mut HomeviewConfig)) -> Self {
        change(&mut self.cfg);
        self
    }

    pub fn spawn(self) -> TestHub {
        if let (Some(secrets), Some(path)) = (&self.secrets, &self.paths.secrets) {
            secrets.save(path).expect("could not write secrets.json");
        }
        if let Some(path) = &self.paths.accounts {
            // As the app would have left it; the hub itself is handed the loaded store.
            if !self.store.accounts.is_empty() || !self.store.wiz_bulbs.is_empty() {
                self.store
                    .save_to_path(path)
                    .expect("could not write accounts.json");
            }
        }
        let (bus, cmd_rx) = EventBus::new();
        // Subscribed before the hub starts, so nothing it publishes while starting is missed.
        let events = Events::new(bus.subscribe());
        let accounts = Arc::new(Mutex::new(self.store));
        let portal_port = self.endpoints.portal_port;
        let task = spawn_live_hub_with(
            self.cfg,
            bus.clone(),
            cmd_rx,
            Arc::clone(&accounts),
            self.paths.clone(),
            "127.0.0.1".to_string(),
            self.endpoints,
        );
        TestHub {
            bus: Some(bus),
            events,
            accounts,
            dir: self.dir,
            paths: self.paths,
            task,
            portal_port,
        }
    }
}

pub struct TestHub {
    /// `None` once the test has dropped its command sender.
    pub bus: Option<EventBus>,
    pub events: Events,
    pub accounts: Arc<Mutex<AccountStore>>,
    pub dir: TempDir,
    pub paths: HubPaths,
    pub task: JoinHandle<()>,
    pub portal_port: u16,
}

impl TestHub {
    pub fn send(&self, command: HomeCommand) {
        self.bus
            .as_ref()
            .expect("the command sender was dropped")
            .send_command(command);
    }

    /// Marks the events, then sends: later waits see only what follows this command.
    pub fn send_marked(&mut self, command: HomeCommand) {
        self.events.mark();
        self.send(command);
    }

    pub fn store(&self) -> AccountStore {
        self.accounts.lock().unwrap().clone()
    }

    pub fn secrets_path(&self) -> &Path {
        self.paths.secrets.as_deref().expect("no secrets path")
    }

    pub fn accounts_path(&self) -> &Path {
        self.paths.accounts.as_deref().expect("no accounts path")
    }

    pub fn secrets_on_disk(&self) -> Secrets {
        Secrets::load(self.secrets_path())
    }

    /// The raw text of `accounts.json` ("" when it does not exist).
    pub fn accounts_file_text(&self) -> String {
        std::fs::read_to_string(self.accounts_path()).unwrap_or_default()
    }

    /// Polls `secrets.json` until `ok` holds.
    pub async fn wait_for_secrets(
        &self,
        what: &str,
        timeout: Duration,
        ok: impl Fn(&Secrets) -> bool,
    ) -> Secrets {
        let deadline = Instant::now() + timeout;
        loop {
            let secrets = self.secrets_on_disk();
            if ok(&secrets) {
                return secrets;
            }
            if Instant::now() >= deadline {
                panic!(
                    "timed out after {timeout:?} waiting for {what} in secrets.json; the file holds: hue key set = {}, client id = {:?}, tokens = {:?}",
                    secrets.hue_app_key.is_some(),
                    secrets.spotify_client_id,
                    secrets.spotify_tokens
                );
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    /// Asks for a snapshot and returns it, proving the hub still answers.
    pub async fn snapshot(&mut self) -> homeview_core::models::HomeStateSnapshot {
        self.send_marked(HomeCommand::RequestSnapshot);
        self.events
            .seen(
                "SnapshotReady after RequestSnapshot",
                WAIT,
                |event| match event {
                    HomeEvent::SnapshotReady(snapshot) => Some((**snapshot).clone()),
                    _ => None,
                },
            )
            .await
    }

    /// Opens the phone setup page for `app` and returns the code shown on the display.
    pub async fn open_portal(&mut self, app: IntegrationApp) -> String {
        self.events.mark();
        self.send(HomeCommand::SetPairingPortalActive(true));
        self.send(HomeCommand::RefreshPairingQr { app });
        let (code, url) = self
            .events
            .seen("PairingSessionUpdated", WAIT, |event| match event {
                HomeEvent::PairingSessionUpdated(session) if session.app == app => {
                    Some((session.code.clone(), session.pair_url.clone()))
                }
                _ => None,
            })
            .await;
        assert!(
            url.contains(&format!(
                ":{}/pair/{}?code={code}",
                self.portal_port,
                app.slug()
            )),
            "the pairing address should use the configured port and the code, got {url}"
        );
        wait_until_open(self.portal_port).await;
        code
    }
}

// ---------------------------------------------------------------------------------------------
// A small HTTP stand-in
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    /// Path including the query string.
    pub path: String,
    /// Header names are lower-cased.
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn path_only(&self) -> &str {
        self.path.split('?').next().unwrap_or_default()
    }

    pub fn query(&self) -> HashMap<String, String> {
        parse_form(
            self.path
                .split_once('?')
                .map(|(_, q)| q)
                .unwrap_or_default(),
        )
    }

    pub fn form(&self) -> HashMap<String, String> {
        parse_form(&self.body)
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|_| panic!("request body is not JSON: {:?}", self.body))
    }

    pub fn is(&self, method: &str, path: &str) -> bool {
        self.method == method && self.path_only() == path
    }
}

pub struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    delay: Duration,
    hang_up: bool,
}

impl Reply {
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
            delay: Duration::ZERO,
            hang_up: false,
        }
    }

    pub fn json(status: u16, body: &Value) -> Self {
        Self::new(status, body.to_string()).header("Content-Type", "application/json")
    }

    pub fn no_content() -> Self {
        Self::new(204, "")
    }

    /// Closes the connection without answering, as a device that has gone away would.
    pub fn hang_up() -> Self {
        Self {
            hang_up: true,
            ..Self::new(0, "")
        }
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    /// Answers only after `delay`, as a slow device would.
    pub fn after(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

#[derive(Debug, Clone)]
pub struct Recorded {
    pub request: Request,
    /// When the request had arrived in full.
    pub started: Instant,
    /// When the stand-in had finished working on it and began to answer. `None` while it is
    /// still being worked on.
    pub finished: Option<Instant>,
}

type Handler = dyn Fn(&Request) -> Reply + Send + Sync;

pub struct MockHttp {
    pub url: String,
    log: Arc<Mutex<Vec<Recorded>>>,
}

impl MockHttp {
    pub async fn start(handler: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Self {
        Self::start_knowing_url(move |request, _| handler(request)).await
    }

    /// As [`MockHttp::start`], also handing the handler the stand-in's own address, for
    /// answers that link back to it (cover images).
    pub async fn start_knowing_url(
        handler: impl Fn(&Request, &str) -> Reply + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let log: Arc<Mutex<Vec<Recorded>>> = Arc::new(Mutex::new(Vec::new()));
        let own = url.clone();
        let handler: Arc<Handler> = Arc::new(move |request: &Request| handler(request, &own));
        let recorded = log.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let handler = handler.clone();
                let recorded = recorded.clone();
                tokio::spawn(async move {
                    serve_one(stream, handler, recorded).await;
                });
            }
        });
        Self { url, log }
    }

    pub fn port(&self) -> u16 {
        self.url.rsplit(':').next().unwrap().parse().unwrap()
    }

    pub fn requests(&self) -> Vec<Recorded> {
        self.log.lock().unwrap().clone()
    }

    pub fn matching(&self, ok: impl Fn(&Request) -> bool) -> Vec<Recorded> {
        self.requests()
            .into_iter()
            .filter(|r| ok(&r.request))
            .collect()
    }

    pub fn count(&self, ok: impl Fn(&Request) -> bool) -> usize {
        self.matching(ok).len()
    }

    pub fn summary(&self) -> Vec<String> {
        self.requests()
            .iter()
            .map(|r| format!("{} {}", r.request.method, r.request.path))
            .collect()
    }

    /// Polls the record until `pick` returns something.
    pub async fn wait_for<T>(
        &self,
        what: &str,
        timeout: Duration,
        pick: impl Fn(&[Recorded]) -> Option<T>,
    ) -> T {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(found) = pick(&self.requests()) {
                return found;
            }
            if Instant::now() >= deadline {
                panic!(
                    "timed out after {timeout:?} waiting for the stand-in to receive {what}.\nIt received:\n  {}",
                    self.summary().join("\n  ")
                );
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Waits for a request that satisfies `ok` and has been answered.
    pub async fn wait_for_request(
        &self,
        what: &str,
        timeout: Duration,
        ok: impl Fn(&Request) -> bool,
    ) -> Recorded {
        self.wait_for(what, timeout, |all| {
            all.iter()
                .find(|r| r.finished.is_some() && ok(&r.request))
                .cloned()
        })
        .await
    }
}

async fn serve_one(mut stream: TcpStream, handler: Arc<Handler>, log: Arc<Mutex<Vec<Recorded>>>) {
    let Some(request) = read_request(&mut stream).await else {
        return;
    };
    let index = {
        let mut log = log.lock().unwrap();
        log.push(Recorded {
            request: request.clone(),
            started: Instant::now(),
            finished: None,
        });
        log.len() - 1
    };
    let reply = handler(&request);
    if !reply.delay.is_zero() {
        tokio::time::sleep(reply.delay).await;
    }
    // Stamped before the answer leaves, so a well-behaved caller's next request can never
    // appear to start before this one finished.
    log.lock().unwrap()[index].finished = Some(Instant::now());
    if reply.hang_up {
        return;
    }
    let mut head = format!(
        "HTTP/1.1 {} Stand-In\r\nConnection: close\r\n",
        reply.status
    );
    for (name, value) in &reply.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if reply.status != 204 {
        head.push_str(&format!("Content-Length: {}\r\n", reply.body.len()));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes()).await;
    if reply.status != 204 {
        let _ = stream.write_all(&reply.body).await;
    }
    let _ = stream.shutdown().await;
}

async fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut raw = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&raw[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next()?.split(' ');
    let method = request_line.next()?.to_string();
    let path = request_line.next()?.to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect();
    let length = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = raw[head_end + 4..].to_vec();
    while body.len() < length {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    Some(Request {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).to_string(),
    })
}

/// Fails unless each request in `requests` (in arrival order) was finished before the next
/// one arrived.
pub fn assert_one_at_a_time(what: &str, requests: &[Recorded]) {
    for pair in requests.windows(2) {
        let finished = pair[0]
            .finished
            .unwrap_or_else(|| panic!("{what}: a request was still unanswered"));
        assert!(
            pair[1].started >= finished,
            "{what}: two requests overlapped. The next one arrived {:?} before the previous one was answered.\n  previous: {} {} {}\n  next:     {} {} {}",
            finished.duration_since(pair[1].started),
            pair[0].request.method,
            pair[0].request.path,
            pair[0].request.body,
            pair[1].request.method,
            pair[1].request.path,
            pair[1].request.body,
        );
    }
}

// ---- URL encoding and raw HTTP for the phone setup page ---------------------------------------

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                match (hex_value(bytes[i + 1]), hex_value(bytes[i + 2])) {
                    (Some(hi), Some(lo)) => {
                        out.push((hi << 4) | lo);
                        i += 3;
                    }
                    _ => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

pub fn percent_encode(input: &str) -> String {
    let mut out = String::new();
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub fn parse_form(input: &str) -> HashMap<String, String> {
    input
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(key), percent_decode(value))
        })
        .collect()
}

pub fn form_body(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Sends one raw HTTP request to the phone setup page and returns the whole response.
async fn raw_http(port: u16, request: String) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap_or_else(|err| panic!("the phone setup page on port {port} refused: {err}"));
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    let read = tokio::time::timeout(Duration::from_secs(50), stream.read_to_end(&mut response));
    read.await
        .expect("the phone setup page did not answer within 50 s")
        .unwrap();
    String::from_utf8_lossy(&response).to_string()
}

pub async fn portal_get(port: u16, path: &str) -> String {
    raw_http(
        port,
        format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n"),
    )
    .await
}

pub async fn portal_post(port: u16, path: &str, fields: &[(&str, &str)]) -> String {
    let body = form_body(fields);
    raw_http(
        port,
        format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    )
    .await
}

pub async fn wait_until_open(port: u16) {
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        if TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the phone setup page never opened on port {port}");
}

/// Undoes the escaping the setup page applies to text it puts into HTML.
pub fn html_unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

// ---------------------------------------------------------------------------------------------
// Philips Hue Bridge stand-in (CLIP v2, the link button, and Philips' discovery list)
// ---------------------------------------------------------------------------------------------

pub const APP_KEY: &str = "test-app-key";
pub const SOFA: &str = "11111111-aaaa-4aaa-8aaa-000000000001";
pub const SPOT: &str = "11111111-aaaa-4aaa-8aaa-000000000002";
pub const READING: &str = "11111111-aaaa-4aaa-8aaa-000000000003";
pub const BRIDGE_ID: &str = "001788fffe123456";
pub const BRIDGE_IP: &str = "192.168.1.20";

pub fn hue_id(rid: &str) -> String {
    format!("hue:{rid}")
}

#[derive(Debug, Clone)]
pub struct BridgeLight {
    pub rid: String,
    pub device: String,
    pub name: String,
    pub room: Option<String>,
    pub on: bool,
    pub brightness: f64,
}

pub enum LinkButton {
    /// Answers "link button not pressed" this many times, then hands out a key.
    PressedAfter(u32),
    NeverPressed,
}

pub struct BridgeState {
    pub lights: Vec<BridgeLight>,
    /// Keys the bridge accepts; anything else gets "unauthorized user".
    pub accepted_keys: Vec<String>,
    /// Close every connection without answering.
    pub down: bool,
    /// Answer light changes with an error.
    pub reject_puts: bool,
    /// Whether an accepted change shows up in what the bridge reports afterwards.
    pub apply_puts: bool,
    pub put_delay: Duration,
    pub get_delay: Duration,
    pub link_button: LinkButton,
    /// The key handed out when the link button has been pressed.
    pub issued_key: String,
}

pub struct HueBridge {
    pub http: MockHttp,
    pub state: Arc<Mutex<BridgeState>>,
}

fn clip(data: Value) -> Reply {
    Reply::json(200, &json!({ "errors": [], "data": data }))
}

fn bridge_light(n: u8, name: &str, room: Option<&str>, on: bool, brightness: f64) -> BridgeLight {
    BridgeLight {
        rid: format!("11111111-aaaa-4aaa-8aaa-00000000000{n}"),
        device: format!("22222222-bbbb-4bbb-8bbb-00000000000{n}"),
        name: name.to_string(),
        room: room.map(str::to_string),
        on,
        brightness,
    }
}

impl HueBridge {
    /// A bridge with three lights: "Sofa lamp" (Living room, on, 59 %), "Hallway spot"
    /// (Hallway, off) and "Reading lamp" (in no room, on, 100 %).
    pub async fn start() -> Self {
        let state = Arc::new(Mutex::new(BridgeState {
            lights: vec![
                bridge_light(1, "Sofa lamp", Some("Living room"), true, 58.89),
                bridge_light(2, "Hallway spot", Some("Hallway"), false, 30.0),
                bridge_light(3, "Reading lamp", None, true, 100.0),
            ],
            accepted_keys: vec![APP_KEY.to_string()],
            down: false,
            reject_puts: false,
            apply_puts: true,
            put_delay: Duration::ZERO,
            get_delay: Duration::ZERO,
            link_button: LinkButton::PressedAfter(0),
            issued_key: "issued-key-abcDEF123".to_string(),
        }));
        let shared = state.clone();
        let http = MockHttp::start(move |request| {
            let mut state = shared.lock().unwrap();
            if state.down {
                return Reply::hang_up();
            }
            let path = request.path_only().to_string();
            if request.is("GET", "/discovery") {
                return Reply::json(
                    200,
                    &json!([{ "id": BRIDGE_ID, "internalipaddress": BRIDGE_IP, "port": 443 }]),
                );
            }
            if request.is("POST", "/api") {
                let pressed = match &mut state.link_button {
                    LinkButton::NeverPressed => false,
                    LinkButton::PressedAfter(0) => true,
                    LinkButton::PressedAfter(left) => {
                        *left -= 1;
                        false
                    }
                };
                return if pressed {
                    let key = state.issued_key.clone();
                    state.accepted_keys.push(key.clone());
                    Reply::json(
                        200,
                        &json!([{ "success": { "username": key, "clientkey": "0123456789ABCDEF" } }]),
                    )
                } else {
                    Reply::json(
                        200,
                        &json!([{ "error": { "type": 101, "address": "", "description": "link button not pressed" } }]),
                    )
                };
            }
            let key = request.header("hue-application-key").unwrap_or_default();
            if !state.accepted_keys.iter().any(|accepted| accepted == key) {
                return Reply::json(
                    403,
                    &json!({ "errors": [{ "description": "unauthorized user" }] }),
                );
            }
            match (request.method.as_str(), path.as_str()) {
                ("GET", "/clip/v2/resource/light") => {
                    let lights: Vec<Value> = state
                        .lights
                        .iter()
                        .map(|l| {
                            json!({
                                "id": l.rid,
                                "owner": { "rid": l.device, "rtype": "device" },
                                "metadata": { "name": l.name, "archetype": "sultan_bulb" },
                                "on": { "on": l.on },
                                "dimming": { "brightness": l.brightness, "min_dim_level": 0.2 },
                                "color_temperature": {
                                    "mirek": 366,
                                    "mirek_valid": true,
                                    "mirek_schema": { "mirek_minimum": 153, "mirek_maximum": 454 }
                                },
                                "dynamics": { "status": "none", "speed": 0.0 },
                                "mode": "normal",
                                "type": "light"
                            })
                        })
                        .collect();
                    clip(Value::Array(lights)).after(state.get_delay)
                }
                ("GET", "/clip/v2/resource/room") => {
                    let mut rooms: Vec<Value> = Vec::new();
                    for (n, light) in state.lights.iter().enumerate() {
                        if let Some(room) = &light.room {
                            rooms.push(json!({
                                "id": format!("33333333-cccc-4ccc-8ccc-00000000000{n}"),
                                "children": [{ "rid": light.device, "rtype": "device" }],
                                "services": [],
                                "metadata": { "name": room, "archetype": "living_room" },
                                "type": "room"
                            }));
                        }
                    }
                    clip(Value::Array(rooms)).after(state.get_delay)
                }
                ("GET", "/clip/v2/resource/device") => {
                    let devices: Vec<Value> = state
                        .lights
                        .iter()
                        .map(|l| {
                            json!({
                                "id": l.device,
                                "metadata": { "name": format!("{} device", l.name) },
                                "services": [{ "rid": l.rid, "rtype": "light" }]
                            })
                        })
                        .collect();
                    clip(Value::Array(devices)).after(state.get_delay)
                }
                ("GET", "/clip/v2/resource/zigbee_connectivity") => {
                    let links: Vec<Value> = state
                        .lights
                        .iter()
                        .enumerate()
                        .map(|(n, l)| {
                            json!({
                                "id": format!("55555555-eeee-4eee-8eee-00000000000{n}"),
                                "owner": { "rid": l.device, "rtype": "device" },
                                "status": "connected"
                            })
                        })
                        .collect();
                    clip(Value::Array(links)).after(state.get_delay)
                }
                ("PUT", p) if p.starts_with("/clip/v2/resource/light/") => {
                    let rid = p.trim_start_matches("/clip/v2/resource/light/").to_string();
                    let delay = state.put_delay;
                    if state.reject_puts {
                        return Reply::json(
                            207,
                            &json!({
                                "errors": [{ "description": "device (light) has communication issues, command (on) may not have effect" }],
                                "data": []
                            }),
                        )
                        .after(delay);
                    }
                    if state.apply_puts {
                        let body: Value = serde_json::from_str(&request.body).unwrap_or(Value::Null);
                        if let Some(light) = state.lights.iter_mut().find(|l| l.rid == rid) {
                            if let Some(on) = body["on"]["on"].as_bool() {
                                light.on = on;
                            }
                            if let Some(brightness) = body["dimming"]["brightness"].as_f64() {
                                light.brightness = brightness;
                            }
                        }
                    }
                    clip(json!([{ "rid": rid, "rtype": "light" }])).after(delay)
                }
                _ => Reply::json(404, &json!({ "errors": [{ "description": "Not Found" }] })),
            }
        })
        .await;
        Self { http, state }
    }

    pub fn url(&self) -> String {
        self.http.url.clone()
    }

    pub fn discovery_url(&self) -> String {
        format!("{}/discovery", self.http.url)
    }

    pub fn set(&self, change: impl FnOnce(&mut BridgeState)) {
        change(&mut self.state.lock().unwrap());
    }

    /// Every light change received, in arrival order.
    pub fn puts(&self) -> Vec<Recorded> {
        self.http.matching(|r| r.method == "PUT")
    }

    /// The light changes received for one light.
    pub fn puts_for(&self, rid: &str) -> Vec<Recorded> {
        let path = format!("/clip/v2/resource/light/{rid}");
        self.http
            .matching(move |r| r.method == "PUT" && r.path == path)
    }

    /// How many times the list of lights has been asked for and answered.
    pub fn polls(&self) -> usize {
        self.http
            .requests()
            .iter()
            .filter(|r| r.finished.is_some() && r.request.is("GET", "/clip/v2/resource/light"))
            .count()
    }

    pub fn link_attempts(&self) -> Vec<Recorded> {
        self.http.matching(|r| r.is("POST", "/api"))
    }

    /// Waits until the bridge has answered a change for `rid` whose body satisfies `ok`.
    pub async fn wait_for_put(
        &self,
        what: &str,
        rid: &str,
        ok: impl Fn(&Value) -> bool,
    ) -> Recorded {
        let path = format!("/clip/v2/resource/light/{rid}");
        self.http
            .wait_for_request(what, WAIT, |r| {
                r.method == "PUT" && r.path == path && ok(&r.json())
            })
            .await
    }
}

/// Starts a hub that was linked to `bridge` earlier.
pub fn hub_with_hue(test_name: &str, bridge: &HueBridge) -> HubSetup {
    let url = bridge.url();
    HubSetup::new(test_name)
        .account(IntegrationApp::PhilipsHue, "Home Bridge", BRIDGE_IP)
        .secrets(Secrets {
            hue_app_key: Some(APP_KEY.to_string()),
            ..Default::default()
        })
        .endpoints(|e| e.hue_base_url = Some(url))
}

// ---------------------------------------------------------------------------------------------
// WiZ bulb stand-in (UDP)
// ---------------------------------------------------------------------------------------------

pub struct FakeBulb {
    pub ip: String,
    pub mac: String,
    received: Arc<Mutex<Vec<Value>>>,
    silent: Arc<AtomicBool>,
}

impl FakeBulb {
    /// Listens on `ip`:38899, the only port the hub uses for WiZ. Each test uses its own
    /// loopback address (127.0.0.x) so several bulbs can exist at once.
    pub async fn start(ip: &str, mac: &str) -> std::io::Result<Self> {
        let socket = UdpSocket::bind((ip, homeview_lighting::wiz::WIZ_UDP_PORT)).await?;
        let received = Arc::new(Mutex::new(Vec::new()));
        let silent = Arc::new(AtomicBool::new(false));
        let log = received.clone();
        let quiet = silent.clone();
        let own_mac = mac.to_string();
        tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            let mut on = true;
            let mut dimming = 72u64;
            loop {
                let Ok((len, peer)) = socket.recv_from(&mut buf).await else {
                    continue;
                };
                let Ok(request) = serde_json::from_slice::<Value>(&buf[..len]) else {
                    continue;
                };
                log.lock().unwrap().push(request.clone());
                if quiet.load(Ordering::SeqCst) {
                    continue;
                }
                let reply = match request["method"].as_str() {
                    Some("getPilot") => json!({
                        "method": "getPilot", "env": "pro",
                        "result": {
                            "mac": own_mac, "rssi": -58, "src": "", "state": on, "sceneId": 0,
                            "temp": 3000, "dimming": dimming
                        }
                    }),
                    Some("getSystemConfig") => json!({
                        "method": "getSystemConfig", "env": "pro",
                        "result": { "mac": own_mac, "moduleName": "ESP01_SHRGB1C_31", "fwVersion": "1.31.0" }
                    }),
                    Some("setPilot") => {
                        if let Some(state) = request["params"]["state"].as_bool() {
                            on = state;
                        }
                        if let Some(value) = request["params"]["dimming"].as_u64() {
                            dimming = value;
                        }
                        json!({ "method": "setPilot", "env": "pro", "result": { "success": true } })
                    }
                    _ => continue,
                };
                let _ = socket.send_to(reply.to_string().as_bytes(), peer).await;
            }
        });
        Ok(Self {
            ip: ip.to_string(),
            mac: mac.to_string(),
            received,
            silent,
        })
    }

    /// Stops answering (the requests are still recorded).
    pub fn go_silent(&self) {
        self.silent.store(true, Ordering::SeqCst);
    }

    pub fn received(&self, method: &str) -> Vec<Value> {
        self.received
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r["method"] == method)
            .cloned()
            .collect()
    }

    /// Waits until the bulb has received `method` at least `times` times (answered or not).
    pub async fn wait_for_count(&self, method: &str, times: usize, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        while self.received(method).len() < times {
            if Instant::now() >= deadline {
                panic!(
                    "timed out after {timeout:?} waiting for the bulb to receive {method} {times} times; it received {:?}",
                    self.received.lock().unwrap()
                );
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    pub async fn wait_for(
        &self,
        what: &str,
        timeout: Duration,
        ok: impl Fn(&Value) -> bool,
    ) -> Value {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(found) = self.received.lock().unwrap().iter().find(|r| ok(r)) {
                return found.clone();
            }
            if Instant::now() >= deadline {
                panic!(
                    "timed out after {timeout:?} waiting for the bulb to receive {what}; it received {:?}",
                    self.received.lock().unwrap()
                );
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Sonos speaker stand-in (UPnP/SOAP)
// ---------------------------------------------------------------------------------------------

const RENDERING_CONTROL: &str = "urn:schemas-upnp-org:service:RenderingControl:1";
const AV_TRANSPORT: &str = "urn:schemas-upnp-org:service:AVTransport:1";
pub const SONOS_TITLE: &str = "Rock & Roll (It's <Live>)";
pub const SONOS_ARTIST: &str = "Simon & Garfunkel";

fn soap_reply(action: &str, service_urn: &str, inner: &str) -> Reply {
    Reply::new(
        200,
        format!(
            r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action}Response xmlns:u="{service_urn}">{inner}</u:{action}Response></s:Body></s:Envelope>"#
        ),
    )
    .header("Content-Type", "text/xml; charset=\"utf-8\"")
}

fn soap_fault(code: u32) -> Reply {
    Reply::new(
        500,
        format!(
            r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring><detail><UPnPError xmlns="urn:schemas-upnp-org:control-1-0"><errorCode>{code}</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>"#
        ),
    )
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn xml_tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(&xml[start..end])
}

/// The SOAP action named in a request's SOAPACTION header ("" for other requests).
pub fn soap_action(request: &Request) -> String {
    request
        .header("soapaction")
        .and_then(|value| value.trim_matches('"').split('#').nth(1))
        .unwrap_or_default()
        .to_string()
}

pub struct SpeakerState {
    /// "PLAYING", "PAUSED_PLAYBACK" or "STOPPED".
    pub transport: String,
    pub volume: u8,
    pub muted: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Whether the track's metadata names a cover image (served by this stand-in as a PNG).
    pub has_art: bool,
    /// Close every connection without answering.
    pub down: bool,
    /// Actions answered with a UPnP fault of this code.
    pub faults: HashMap<String, u32>,
    /// Actions answered only after this long.
    pub delays: HashMap<String, Duration>,
}

pub struct FakeSonos {
    pub http: MockHttp,
    pub state: Arc<Mutex<SpeakerState>>,
}

impl FakeSonos {
    /// A speaker playing a Spotify track at volume 20, not muted.
    pub async fn start() -> Self {
        let state = Arc::new(Mutex::new(SpeakerState {
            transport: "PLAYING".to_string(),
            volume: 20,
            muted: false,
            title: SONOS_TITLE.to_string(),
            artist: SONOS_ARTIST.to_string(),
            album: "Greatest Hits".to_string(),
            has_art: false,
            down: false,
            faults: HashMap::new(),
            delays: HashMap::new(),
        }));
        let shared = state.clone();
        let cover = png_solid(8, 8, [220, 30, 30, 255]);
        let http = MockHttp::start(move |request| {
            let mut state = shared.lock().unwrap();
            if state.down {
                return Reply::hang_up();
            }
            if request.method == "GET" && request.path.starts_with("/getaa") {
                return Reply::new(200, cover.clone()).header("Content-Type", "image/png");
            }
            let action = soap_action(request);
            let delay = state.delays.get(&action).copied().unwrap_or_default();
            if let Some(code) = state.faults.get(&action) {
                return soap_fault(*code).after(delay);
            }
            let reply = match action.as_str() {
                "GetTransportInfo" => soap_reply(
                    "GetTransportInfo",
                    AV_TRANSPORT,
                    &format!(
                        "<CurrentTransportState>{}</CurrentTransportState><CurrentTransportStatus>OK</CurrentTransportStatus><CurrentSpeed>1</CurrentSpeed>",
                        state.transport
                    ),
                ),
                "GetPositionInfo" => {
                    let art = if state.has_art {
                        "<upnp:albumArtURI>/getaa?s=1&amp;u=x-sonos-spotify%3aspotify%253atrack%253a4uLU6hMCjMI75M1A2tKUQC%3fsid%3d9%26flags%3d8224%26sn%3d7</upnp:albumArtURI>"
                    } else {
                        ""
                    };
                    let didl = format!(
                        r#"<DIDL-Lite xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/" xmlns:r="urn:schemas-rinconnetworks-com:metadata-1-0/" xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/"><item id="-1" parentID="-1" restricted="true"><res protocolInfo="sonos.com-spotify:*:audio/x-spotify:*" duration="0:03:21">x-sonos-spotify:spotify%3atrack%3a4uLU6hMCjMI75M1A2tKUQC?sid=9&amp;flags=8224&amp;sn=7</res><r:streamContent></r:streamContent>{art}<dc:title>{}</dc:title><upnp:class>object.item.audioItem.musicTrack</upnp:class><dc:creator>{}</dc:creator><upnp:album>{}</upnp:album></item></DIDL-Lite>"#,
                        xml_escape(&state.title),
                        xml_escape(&state.artist),
                        xml_escape(&state.album),
                    );
                    soap_reply(
                        "GetPositionInfo",
                        AV_TRANSPORT,
                        &format!(
                            "<Track>3</Track><TrackDuration>0:03:21</TrackDuration><TrackMetaData>{}</TrackMetaData><TrackURI>x-sonos-spotify:spotify%3atrack%3a4uLU6hMCjMI75M1A2tKUQC?sid=9&amp;flags=8224&amp;sn=7</TrackURI><RelTime>0:01:05</RelTime><AbsTime>NOT_IMPLEMENTED</AbsTime><RelCount>2147483647</RelCount><AbsCount>2147483647</AbsCount>",
                            xml_escape(&didl)
                        ),
                    )
                }
                "GetVolume" => soap_reply(
                    "GetVolume",
                    RENDERING_CONTROL,
                    &format!("<CurrentVolume>{}</CurrentVolume>", state.volume),
                ),
                "GetMute" => soap_reply(
                    "GetMute",
                    RENDERING_CONTROL,
                    &format!("<CurrentMute>{}</CurrentMute>", u8::from(state.muted)),
                ),
                "SetVolume" => {
                    if let Some(volume) =
                        xml_tag(&request.body, "DesiredVolume").and_then(|v| v.parse().ok())
                    {
                        state.volume = volume;
                    }
                    soap_reply("SetVolume", RENDERING_CONTROL, "")
                }
                "SetMute" => {
                    state.muted = xml_tag(&request.body, "DesiredMute") == Some("1");
                    soap_reply("SetMute", RENDERING_CONTROL, "")
                }
                "Play" => {
                    state.transport = "PLAYING".to_string();
                    soap_reply("Play", AV_TRANSPORT, "")
                }
                "Pause" => {
                    state.transport = "PAUSED_PLAYBACK".to_string();
                    soap_reply("Pause", AV_TRANSPORT, "")
                }
                "Next" | "Previous" | "Seek" => soap_reply(&action, AV_TRANSPORT, ""),
                _ => Reply::new(404, "not a Sonos action"),
            };
            reply.after(delay)
        })
        .await;
        Self { http, state }
    }

    pub fn url(&self) -> String {
        self.http.url.clone()
    }

    pub fn set(&self, change: impl FnOnce(&mut SpeakerState)) {
        change(&mut self.state.lock().unwrap());
    }

    /// The requests for one SOAP action, in arrival order.
    pub fn calls(&self, action: &str) -> Vec<Recorded> {
        self.http.matching(|r| soap_action(r) == action)
    }

    /// The value of `<tag>` in each request for `action`.
    pub fn values(&self, action: &str, tag: &str) -> Vec<String> {
        self.calls(action)
            .iter()
            .map(|r| {
                xml_tag(&r.request.body, tag)
                    .unwrap_or_default()
                    .to_string()
            })
            .collect()
    }

    /// The transport commands received, in arrival order.
    pub fn transport_commands(&self) -> Vec<String> {
        self.http
            .requests()
            .iter()
            .map(|r| soap_action(&r.request))
            .filter(|a| matches!(a.as_str(), "Play" | "Pause" | "Next" | "Previous" | "Seek"))
            .collect()
    }

    pub async fn wait_for_call(&self, action: &str) -> Recorded {
        self.http
            .wait_for_request(&format!("the SOAP action {action}"), WAIT, |r| {
                soap_action(r) == action
            })
            .await
    }

    /// Waits until the speaker has been asked how it is, start to finish, after `after`.
    pub async fn wait_for_poll_after(&self, after: Instant) {
        self.http
            .wait_for(
                "a complete status check (GetTransportInfo ... GetMute)",
                WAIT,
                |all| {
                    let asked = all
                        .iter()
                        .find(|r| {
                            r.started > after && soap_action(&r.request) == "GetTransportInfo"
                        })?
                        .started;
                    all.iter()
                        .find(|r| {
                            r.started > asked
                                && r.finished.is_some()
                                && soap_action(&r.request) == "GetMute"
                        })
                        .map(|_| ())
                },
            )
            .await;
    }
}

/// Starts a hub that was connected to `speaker` earlier, under the name "Living Room".
pub fn with_sonos(setup: HubSetup, speaker: &FakeSonos) -> HubSetup {
    let url = speaker.url();
    setup
        .account(IntegrationApp::Sonos, "Living Room", "192.168.1.60")
        .endpoints(|e| e.sonos_base_url = Some(url))
}

// ---------------------------------------------------------------------------------------------
// Spotify stand-in (login server and Web API on one address)
// ---------------------------------------------------------------------------------------------

pub const CLIENT_ID: &str = "0123456789abcdef0123456789abcdef";

pub struct SpotifyState {
    /// Access tokens the API accepts; anything else gets 401.
    pub accepted_tokens: Vec<String>,
    /// Refuse every code and refresh token at the login server.
    pub reject_logins: bool,
    pub product: String,
    pub devices: Value,
    /// `None` answers 204: nothing is open on any device.
    pub playback: Option<Value>,
    /// Searches for these queries are answered only after this long.
    pub search_delays: HashMap<String, Duration>,
    /// The account name shown for requests made with these access tokens ("Aik" otherwise).
    pub names: HashMap<String, String>,
    /// Playlist requests made with these access tokens are answered only after this long.
    pub playlist_delays: HashMap<String, Duration>,
    /// Close every connection without answering.
    pub down: bool,
}

pub struct FakeSpotify {
    pub http: MockHttp,
    pub state: Arc<Mutex<SpotifyState>>,
}

fn spotify_track(base: &str, id: &str, name: &str) -> Value {
    json!({
        "id": id, "name": name, "duration_ms": 213573,
        "uri": format!("spotify:track:{id}"), "type": "track",
        "artists": [{ "name": "Rick Astley" }],
        "album": { "name": "Whenever You Need Somebody", "images": [
            { "url": format!("{base}/img/{id}-large.png"), "width": 640, "height": 640 },
            { "url": format!("{base}/img/{id}-medium.png"), "width": 300, "height": 300 },
            { "url": format!("{base}/img/{id}-small.png"), "width": 64, "height": 64 }
        ]}
    })
}

impl FakeSpotify {
    /// An account "Aik" (premium) with two playlists and two recently played tracks. The API
    /// accepts the access token "access-1".
    pub async fn start() -> Self {
        let state = Arc::new(Mutex::new(SpotifyState {
            accepted_tokens: vec!["access-1".to_string()],
            reject_logins: false,
            product: "premium".to_string(),
            devices: json!({ "devices": [] }),
            playback: None,
            search_delays: HashMap::new(),
            names: HashMap::new(),
            playlist_delays: HashMap::new(),
            down: false,
        }));
        let shared = state.clone();
        let cover = png_solid(4, 4, [30, 200, 90, 255]);
        let http = MockHttp::start_knowing_url(move |request, base| {
            let mut state = shared.lock().unwrap();
            if state.down {
                return Reply::hang_up();
            }
            let path = request.path_only().to_string();
            if request.is("POST", "/api/token") {
                if state.reject_logins {
                    return Reply::json(
                        400,
                        &json!({ "error": "invalid_grant", "error_description": "Invalid authorization code" }),
                    );
                }
                let form = request.form();
                let (access, refresh) = match form.get("grant_type").map(String::as_str) {
                    Some("refresh_token") => ("access-2", "refresh-2"),
                    _ => ("access-from-code", "refresh-from-code"),
                };
                state.accepted_tokens.push(access.to_string());
                return Reply::json(
                    200,
                    &json!({
                        "access_token": access, "token_type": "Bearer",
                        "scope": "user-read-private", "expires_in": 3600, "refresh_token": refresh
                    }),
                );
            }
            if request.method == "GET" && path.starts_with("/img/") {
                return Reply::new(200, cover.clone()).header("Content-Type", "image/png");
            }
            let bearer = request
                .header("authorization")
                .and_then(|value| value.strip_prefix("Bearer "))
                .unwrap_or_default();
            if !state.accepted_tokens.iter().any(|token| token == bearer) {
                return Reply::json(
                    401,
                    &json!({ "error": { "status": 401, "message": "The access token expired" } }),
                );
            }
            match (request.method.as_str(), path.as_str()) {
                ("GET", "/v1/me") => Reply::json(
                    200,
                    &json!({
                        "id": state.names.get(bearer).map_or("aik".to_string(), |n| n.to_lowercase()),
                        "display_name": state.names.get(bearer).cloned().unwrap_or("Aik".to_string()),
                        "product": state.product
                    }),
                ),
                ("GET", "/v1/me/playlists") => Reply::json(
                    200,
                    &json!({ "items": [
                        { "id": "pl1", "name": "Morning", "description": "Wake up",
                          "uri": "spotify:playlist:pl1", "owner": { "display_name": "Aik" },
                          "tracks": { "href": "x", "total": 42 },
                          "images": [{ "url": format!("{base}/img/pl1.png"), "width": null, "height": null }] },
                        null,
                        { "id": "pl2", "name": "Evening", "description": "Wind down",
                          "uri": "spotify:playlist:pl2", "owner": { "display_name": null },
                          "images": [{ "url": format!("{base}/img/pl2.png") }] }
                    ], "total": 3 }),
                )
                .after(state.playlist_delays.get(bearer).copied().unwrap_or_default()),
                ("GET", "/v1/me/player/recently-played") => Reply::json(
                    200,
                    &json!({ "items": [
                        { "track": spotify_track(base, "t1", "Never Gonna Give You Up"), "played_at": "2026-11-23T10:00:00Z" },
                        { "track": null },
                        { "track": spotify_track(base, "t2", "Together Forever"), "played_at": "2026-11-23T09:00:00Z" }
                    ] }),
                ),
                ("GET", "/v1/me/player/devices") => Reply::json(200, &state.devices),
                ("GET", "/v1/me/player") => match &state.playback {
                    Some(playback) => Reply::json(200, playback),
                    None => Reply::no_content(),
                },
                ("GET", "/v1/search") => {
                    let query = request.query().get("q").cloned().unwrap_or_default();
                    let delay = state.search_delays.get(&query).copied().unwrap_or_default();
                    Reply::json(
                        200,
                        &json!({ "tracks": { "items": [
                            spotify_track(base, &format!("found-{}", percent_encode(&query)), &format!("Result for {query}")),
                            null
                        ], "total": 2 } }),
                    )
                    .after(delay)
                }
                ("PUT", "/v1/me/player/play")
                | ("PUT", "/v1/me/player/pause")
                | ("POST", "/v1/me/player/next")
                | ("POST", "/v1/me/player/previous")
                | ("PUT", "/v1/me/player/seek")
                | ("PUT", "/v1/me/player/volume") => Reply::no_content(),
                _ => Reply::json(
                    404,
                    &json!({ "error": { "status": 404, "message": "Service not found" } }),
                ),
            }
        })
        .await;
        Self { http, state }
    }

    pub fn url(&self) -> String {
        self.http.url.clone()
    }

    pub fn set(&self, change: impl FnOnce(&mut SpotifyState)) {
        change(&mut self.state.lock().unwrap());
    }

    /// What Spotify reports while "Never Gonna Give You Up" plays on a device.
    pub fn playing_on(&self, device_name: &str, volume: u8) -> Value {
        json!({
            "device": { "id": "dev-1", "is_active": true, "name": device_name, "type": "Speaker", "volume_percent": volume },
            "progress_ms": 65432, "is_playing": true,
            "item": spotify_track(&self.http.url, "t1", "Never Gonna Give You Up")
        })
    }

    /// The Web API requests received (not the login server or cover images), as "METHOD path".
    pub fn api_calls(&self) -> Vec<String> {
        self.http
            .requests()
            .iter()
            .filter(|r| r.request.path.starts_with("/v1/"))
            .map(|r| format!("{} {}", r.request.method, r.request.path))
            .collect()
    }

    pub fn token_requests(&self) -> Vec<Recorded> {
        self.http.matching(|r| r.is("POST", "/api/token"))
    }
}

/// Secrets as a completed Spotify sign-in leaves them, with an access token valid for an hour.
pub fn spotify_secrets() -> Secrets {
    Secrets {
        spotify_client_id: Some(CLIENT_ID.to_string()),
        spotify_tokens: Some(homeview_core::secrets::OAuthTokens {
            access_token: "access-1".to_string(),
            refresh_token: "refresh-1".to_string(),
            expires_at_unix: unix_now() + 3600,
        }),
        ..Default::default()
    }
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// Adds a signed-in Spotify account pointing at `spotify` (the caller supplies the secrets).
pub fn with_spotify(setup: HubSetup, spotify: &FakeSpotify) -> HubSetup {
    let url = spotify.url();
    setup
        .account(IntegrationApp::Spotify, "Aik", "aik")
        .endpoints(|e| {
            e.spotify_accounts_url = url.clone();
            e.spotify_api_url = url;
        })
}

// ---------------------------------------------------------------------------------------------
// eufy-security-ws stand-in (WebSocket)
// ---------------------------------------------------------------------------------------------

pub const BELL: &str = "T8210N0023";
pub const CAM: &str = "T8113N0044";

enum HelperControl {
    Event(Value),
    Close,
}

pub struct FakeEufy {
    pub url: String,
    commands: Arc<Mutex<Vec<(Instant, Value)>>>,
    control: mpsc::UnboundedSender<HelperControl>,
    connections: Arc<AtomicUsize>,
    logged_in: Arc<AtomicBool>,
}

impl FakeEufy {
    /// A helper that knows a doorbell "Front door" and a camera "Garden".
    pub async fn start() -> Self {
        let devices = vec![
            (
                BELL.to_string(),
                json!({ "name": "Front door", "model": "T8210", "type": 7, "battery": 80, "motionDetected": false }),
            ),
            (
                CAM.to_string(),
                json!({ "name": "Garden", "model": "T8113", "type": 8 }),
            ),
        ];
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let commands: Arc<Mutex<Vec<(Instant, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let connections = Arc::new(AtomicUsize::new(0));
        let (control, mut control_rx) = mpsc::unbounded_channel::<HelperControl>();
        let log = commands.clone();
        let connected = connections.clone();
        let logged_in = Arc::new(AtomicBool::new(true));
        let signed_in = logged_in.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    return;
                };
                let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
                    continue;
                };
                connected.fetch_add(1, Ordering::SeqCst);
                let version = json!({ "type": "version", "driverVersion": "3.1.0", "serverVersion": "1.9.3", "minSchemaVersion": 0, "maxSchemaVersion": 21 });
                if socket
                    .send(Message::Text(version.to_string()))
                    .await
                    .is_err()
                {
                    continue;
                }
                loop {
                    tokio::select! {
                        message = socket.next() => {
                            let Some(Ok(message)) = message else { break };
                            let Message::Text(text) = message else {
                                if message.is_close() { break }
                                continue;
                            };
                            let Ok(command) = serde_json::from_str::<Value>(&text) else { continue };
                            log.lock().unwrap().push((Instant::now(), command.clone()));
                            let serial = command["serialNumber"].as_str().unwrap_or_default().to_string();
                            let (result, follow_up) = match command["command"].as_str().unwrap_or_default() {
                                "start_listening" => {
                                    let serials: Vec<&str> = devices.iter().map(|(s, _)| s.as_str()).collect();
                                    (json!({ "state": {
                                        "driver": { "version": "3.1.0", "connected": signed_in.load(Ordering::SeqCst), "pushConnected": true, "mqttConnected": true },
                                        "stations": ["T8010HOMEBASE"], "devices": serials } }), None)
                                }
                                "device.get_properties" => {
                                    let properties = devices.iter().find(|(s, _)| *s == serial).map(|(_, p)| p.clone()).unwrap_or(Value::Null);
                                    (json!({ "serialNumber": serial, "properties": properties }), None)
                                }
                                "device.start_livestream" => (
                                    json!({ "async": true }),
                                    Some(json!({ "source": "device", "event": "livestream started", "serialNumber": serial })),
                                ),
                                "device.stop_livestream" => (
                                    json!({ "async": true }),
                                    Some(json!({ "source": "device", "event": "livestream stopped", "serialNumber": serial })),
                                ),
                                _ => (json!({}), None),
                            };
                            let reply = json!({ "type": "result", "success": true, "messageId": command["messageId"], "result": result });
                            if socket.send(Message::Text(reply.to_string())).await.is_err() { break }
                            if let Some(event) = follow_up {
                                let event = json!({ "type": "event", "event": event });
                                if socket.send(Message::Text(event.to_string())).await.is_err() { break }
                            }
                        }
                        control = control_rx.recv() => match control {
                            Some(HelperControl::Event(body)) => {
                                let event = json!({ "type": "event", "event": body });
                                if socket.send(Message::Text(event.to_string())).await.is_err() { break }
                            }
                            Some(HelperControl::Close) => {
                                let _ = socket.close(None).await;
                                break;
                            }
                            None => return,
                        },
                    }
                }
            }
        });
        Self {
            url,
            commands,
            control,
            connections,
            logged_in,
        }
    }

    /// Whether the helper itself is signed in to Eufy. Takes effect the next time the client
    /// asks for the helper's state.
    pub fn set_logged_in(&self, logged_in: bool) {
        self.logged_in.store(logged_in, Ordering::SeqCst);
    }

    /// Sends an event to the connected client.
    pub fn event(&self, body: Value) {
        let _ = self.control.send(HelperControl::Event(body));
    }

    pub fn ring(&self, serial: &str) {
        self.event(
            json!({ "source": "device", "event": "rings", "serialNumber": serial, "state": true }),
        );
    }

    /// Sends one chunk of H.264 video for `serial`.
    pub fn video(&self, serial: &str, data: &[u8]) {
        self.event(json!({
            "source": "device", "event": "livestream video data", "serialNumber": serial,
            "buffer": { "type": "Buffer", "data": data },
            "metadata": { "videoCodec": "H264", "videoFPS": 15, "videoHeight": 1080, "videoWidth": 1920 }
        }));
    }

    /// Closes the connection, as a helper that is restarted would.
    pub fn close_connection(&self) {
        let _ = self.control.send(HelperControl::Close);
    }

    pub fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    /// The commands received, as (command, serial).
    pub fn commands(&self) -> Vec<(String, String)> {
        self.commands
            .lock()
            .unwrap()
            .iter()
            .map(|(_, c)| {
                (
                    c["command"].as_str().unwrap_or_default().to_string(),
                    c["serialNumber"].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect()
    }

    pub fn count(&self, command: &str, serial: &str) -> usize {
        self.commands()
            .iter()
            .filter(|(c, s)| c == command && s == serial)
            .count()
    }

    /// Waits until `command` has been received for `serial` at least `times` times.
    pub async fn wait_for_command(&self, command: &str, serial: &str, times: usize) {
        let deadline = Instant::now() + WAIT;
        while self.count(command, serial) < times {
            if Instant::now() >= deadline {
                panic!(
                    "timed out after {WAIT:?} waiting for the Eufy helper to receive {command} for {serial} ({times}x); it received {:?}",
                    self.commands()
                );
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

/// The stand-in for ffmpeg built from the cameras crate (`fake_decoder`). Built on first use
/// if it is not there yet; Cargo is asked where it put it, since where test programs and
/// other programs live differs between Cargo versions.
pub fn fake_decoder_path() -> String {
    static PATH: std::sync::OnceLock<Result<String, String>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let release = exe
            .components()
            .any(|part| part.as_os_str() == std::ffi::OsStr::new("release"));
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
        let mut build = std::process::Command::new(cargo);
        build
            .args(["build", "-p", "homeview-cameras", "--bin", "fake_decoder"])
            .args(["--message-format", "json"])
            .current_dir(env!("CARGO_MANIFEST_DIR"));
        if release {
            build.arg("--release");
        }
        let output = build.output().map_err(|e| format!("could not run cargo: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "building fake_decoder failed:\n{}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let decoder = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|message| message["target"]["name"] == "fake_decoder")
            .find_map(|message| message["executable"].as_str().map(str::to_string))
            .ok_or("cargo did not say where it put fake_decoder")?;
        if Path::new(&decoder).exists() {
            Ok(decoder)
        } else {
            Err(format!("{decoder} was not built"))
        }
    })

    .clone()
    .unwrap_or_else(|problem| {
        panic!(
            "the stand-in video decoder is missing ({problem}). Build it with: cargo build -p homeview-cameras --bin fake_decoder"
        )
    })
}

// ---------------------------------------------------------------------------------------------
// Small encoders the stand-ins need: PNG, SHA-256, base64url
// ---------------------------------------------------------------------------------------------

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for byte in bytes {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

/// A valid PNG of one colour (uncompressed inside, so no compressor is needed).
pub fn png_solid(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    }
    let mut raw = Vec::new();
    for _ in 0..height {
        raw.push(0); // filter: none
        for _ in 0..width {
            raw.extend_from_slice(&rgba);
        }
    }
    assert!(
        raw.len() <= 65_535,
        "png_solid only writes one stored block"
    );
    let mut zlib = vec![0x78, 0x01, 0x01];
    zlib.extend_from_slice(&(raw.len() as u16).to_le_bytes());
    zlib.extend_from_slice(&(!(raw.len() as u16)).to_le_bytes());
    zlib.extend_from_slice(&raw);
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]); // 8 bits, RGBA
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &zlib);
    chunk(&mut out, b"IEND", &[]);
    out
}

pub fn sha256(input: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = input.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((input.len() as u64) * 8).to_be_bytes());

    for block in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, value) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(value);
        }
    }
    let mut out = [0u8; 32];
    for (i, word) in state.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub fn base64url_no_pad(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = match chunk.len() {
            3 => (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8) | u32::from(chunk[2]),
            2 => (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8),
            _ => u32::from(chunk[0]) << 16,
        };
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[n as usize & 63] as char);
        }
    }
    out
}

#[test]
fn the_helper_encoders_are_correct() {
    // SHA-256("abc") from FIPS 180-2, and the PKCE example from RFC 7636 appendix B.
    let hex: String = sha256(b"abc").iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        hex,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        base64url_no_pad(&sha256(b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk")),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    assert_eq!(percent_decode("a%2Fb+c%3D%zz"), "a/b c=%zz");
    assert_eq!(
        percent_decode(&percent_encode("ws://127.0.0.1:3000/?a=b c")),
        "ws://127.0.0.1:3000/?a=b c"
    );
    let png = png_solid(2, 2, [1, 2, 3, 255]);
    assert_eq!(&png[1..4], b"PNG");
}
