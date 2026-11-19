use tokio::sync::{broadcast, mpsc};

use crate::accounts::{AccountStore, IntegrationApp, PairingSession, TempUnit};
use crate::models::{
    CameraFeedInfo, ClimateState, DoorbellAlert, HomeStateSnapshot, HvacMode, LightDevice,
    RgbaFrame, ServiceKind, SonosState, SpotifyCatalog, TransportAction,
};
use crate::weather::{SavedLocation, WeatherReport};

#[derive(Debug, Clone)]
pub enum HomeCommand {
    // Lighting (Philips Hue & WiZ)
    ToggleLight {
        id: String,
    },
    SetLightPower {
        id: String,
        on: bool,
    },
    SetLightBrightness {
        id: String,
        brightness: u8,
    },
    SetLightKelvin {
        id: String,
        kelvin: u16,
    },
    SetLightRgb {
        id: String,
        rgb: [u8; 3],
    },
    SetRoomPower {
        room: String,
        on: bool,
    },

    // Sonos Soundbar
    SetSonosVolume {
        volume: u8,
    },
    SetSonosMute {
        muted: bool,
    },
    SeekSonosPosition {
        position_secs: u32,
    },
    SonosTransport(TransportAction),

    // Spotify -> Sonos Soundbar
    PlaySpotifyPlaylist {
        playlist_id: String,
    },
    PlaySpotifyTrack {
        track_id: String,
    },

    // Anker / Eufy Cameras & Doorbell
    SelectActiveCamera {
        camera_id: Option<String>,
    },
    /// Start or stop producing camera preview frames. Off whenever no camera is on screen.
    SetCameraPreview(bool),
    /// Publish the complete current state again, after the UI has missed events.
    RequestSnapshot,
    TriggerMockDoorbell,
    MuteDoorbellChime,
    DismissDoorbell,

    // Climate & Thermostat Setpoint
    SetTargetTemperature {
        celsius: f32,
    },
    AdjustTargetTemperature {
        delta: f32,
    },
    SetHvacMode {
        mode: HvacMode,
    },

    // Accounts, QR Pairing, & System Settings
    /// Opens or closes the LAN pairing portal. It should only be open while a setup screen shows.
    SetPairingPortalActive(bool),
    RefreshPairingQr {
        app: IntegrationApp,
    },
    RefreshHubQr,
    SimulateAppLogin {
        app: IntegrationApp,
    },
    SignOutApp {
        app: IntegrationApp,
    },
    SetTemperatureUnit {
        unit: TempUnit,
    },
}

#[derive(Debug, Clone)]
pub enum HomeEvent {
    SnapshotReady(Box<HomeStateSnapshot>),
    LightsUpdated(Vec<LightDevice>),
    SonosUpdated(Box<SonosState>),
    SpotifyUpdated(Box<SpotifyCatalog>),
    CamerasMetaUpdated(Vec<CameraFeedInfo>),
    CameraFrame {
        camera_id: String,
        frame: RgbaFrame,
    },
    DoorbellRang(DoorbellAlert),
    DoorbellUpdated(Option<DoorbellAlert>),
    PlayLocalChime,
    ClimateUpdated(Box<ClimateState>),
    AccountsUpdated(AccountStore),
    PairingSessionUpdated(PairingSession),
    HubPairingUpdated {
        url: String,
        qr_frame: RgbaFrame,
    },
    WeatherUpdated(Box<WeatherReport>),
    /// Results for `query`; the UI drops them if the search box has moved on.
    WeatherSearchResults {
        query: String,
        results: Vec<SavedLocation>,
    },
    ServiceStatus {
        service: ServiceKind,
        online: bool,
        detail: String,
    },
}

#[derive(Clone)]
pub struct EventBus {
    cmd_tx: mpsc::UnboundedSender<HomeCommand>,
    evt_tx: broadcast::Sender<HomeEvent>,
}

impl EventBus {
    pub fn new() -> (Self, mpsc::UnboundedReceiver<HomeCommand>) {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (evt_tx, _) = broadcast::channel(256);
        (Self { cmd_tx, evt_tx }, cmd_rx)
    }

    pub fn send_command(&self, cmd: HomeCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn publish_event(&self, evt: HomeEvent) {
        let _ = self.evt_tx.send(evt);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<HomeEvent> {
        self.evt_tx.subscribe()
    }
}
