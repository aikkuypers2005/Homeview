use std::collections::HashMap;
use std::sync::Arc;

use homeview_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::accounts::IntegrationApp;
use crate::setup::LinkStatus;
use crate::weather::WeatherReport;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    pub data: Arc<Vec<u8>>,
}

impl RgbaFrame {
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Self {
        Self {
            width,
            height,
            data: Arc::new(data),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LightBackend {
    PhilipsHue,
    Wiz,
}

impl LightBackend {
    pub fn badge_label(self) -> &'static str {
        match self {
            Self::PhilipsHue => "HUE",
            Self::Wiz => "WiZ",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorMode {
    Temperature,
    Rgb,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LightDevice {
    pub id: String,
    pub name: String,
    pub room: String,
    pub backend: LightBackend,
    pub on: bool,
    pub brightness: u8,
    pub color_temp_kelvin: u16,
    pub rgb: [u8; 3],
    pub color_mode: ColorMode,
    pub reachable: bool,
    /// The bulb can show full colour. White-only bulbs hide the colour controls.
    #[serde(default = "yes")]
    pub supports_color: bool,
    /// The bulb can change between warm and cool white.
    #[serde(default = "yes")]
    pub supports_temperature: bool,
}

fn yes() -> bool {
    true
}

/// A change to apply to one light. Unset fields are left as they are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LightChange {
    pub on: Option<bool>,
    /// 1..=100.
    pub brightness: Option<u8>,
    /// 2000..=6500.
    pub kelvin: Option<u16>,
    pub rgb: Option<[u8; 3]>,
}

impl LightChange {
    /// Applies this change to the local copy of a light, the way the bulb itself would.
    pub fn apply_to(&self, light: &mut LightDevice) {
        if let Some(on) = self.on {
            light.on = on;
        }
        if let Some(brightness) = self.brightness {
            light.brightness = brightness.clamp(1, 100);
            light.on = true;
        }
        if let Some(kelvin) = self.kelvin {
            light.color_temp_kelvin = kelvin.clamp(2000, 6500);
            light.color_mode = ColorMode::Temperature;
            light.on = true;
        }
        if let Some(rgb) = self.rgb {
            light.rgb = rgb;
            light.color_mode = ColorMode::Rgb;
            light.on = true;
        }
    }
}

impl LightDevice {
    pub fn display_rgb(&self) -> [u8; 3] {
        if !self.on {
            return [90, 95, 110];
        }
        match self.color_mode {
            ColorMode::Rgb => self.rgb,
            ColorMode::Temperature => kelvin_to_rgb(self.color_temp_kelvin),
        }
    }
}

pub fn kelvin_to_rgb(kelvin: u16) -> [u8; 3] {
    let k = kelvin.clamp(2000, 6500) as f32 / 100.0;
    let r = if k <= 66.0 {
        255.0
    } else {
        (329.698_73 * (k - 60.0).powf(-0.133_204_76)).clamp(0.0, 255.0)
    };
    let g = if k <= 66.0 {
        (99.470_8 * k.ln() - 161.119_57).clamp(0.0, 255.0)
    } else {
        (288.122_16 * (k - 60.0).powf(-0.075_514_846)).clamp(0.0, 255.0)
    };
    let b = if k >= 66.0 {
        255.0
    } else if k <= 19.0 {
        0.0
    } else {
        (138.517_73 * (k - 10.0).ln() - 305.044_8).clamp(0.0, 255.0)
    };
    [r as u8, g as u8, b as u8]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransportState {
    Playing,
    Paused,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransportAction {
    Play,
    Pause,
    TogglePlayPause,
    Next,
    Previous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioSourceKind {
    Spotify,
    TvArc,
    LineIn,
}

impl AudioSourceKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Spotify => "Spotify Connect",
            Self::TvArc => tr("TV HDMI eARC"),
            Self::LineIn => tr("Sonos Stream"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SonosState {
    pub speaker_name: String,
    pub online: bool,
    pub volume: u8,
    pub muted: bool,
    pub transport: TransportState,
    pub source: AudioSourceKind,
    pub track_title: String,
    pub artist: String,
    pub album: String,
    pub position_secs: u32,
    pub duration_secs: u32,
    pub palette: [[f32; 3]; 3],
    pub album_art: Option<RgbaFrame>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotifyPlaylist {
    pub id: String,
    pub name: String,
    pub subtitle: String,
    pub track_count: u32,
    pub uri: String,
    pub accent_rgb: [u8; 3],
    /// Where the cover image can be downloaded from, when the service has one.
    #[serde(default)]
    pub image_url: Option<String>,
    /// The downloaded cover, once it has arrived.
    #[serde(skip)]
    pub art: Option<RgbaFrame>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotifyTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_secs: u32,
    pub uri: String,
    pub accent_rgb: [u8; 3],
    #[serde(default)]
    pub image_url: Option<String>,
    #[serde(skip)]
    pub art: Option<RgbaFrame>,
}

#[derive(Debug, Clone)]
pub struct SpotifyCatalog {
    pub authenticated: bool,
    pub account_label: String,
    pub target_speaker: String,
    pub playlists: Vec<SpotifyPlaylist>,
    /// Recently played tracks.
    pub tracks: Vec<SpotifyTrack>,
    /// The query search_results answers. Empty when nothing has been searched.
    pub search_query: String,
    pub search_results: Vec<SpotifyTrack>,
    /// A search has been sent and its answer has not arrived yet.
    pub searching: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraFeedInfo {
    pub id: String,
    pub name: String,
    pub is_doorbell: bool,
    pub online: bool,
    pub battery_percent: Option<u8>,
    pub motion_detected: bool,
    pub resolution_label: String,
    #[serde(default)]
    pub feed: FeedState,
}

/// What the live picture for a camera is doing right now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FeedState {
    /// Nobody is watching; no stream has been requested.
    #[default]
    Idle,
    /// A stream was requested and the camera is waking up.
    Connecting,
    Live,
    /// The stream could not be shown; the text says why.
    Unavailable(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoorbellAlert {
    pub camera_id: String,
    pub camera_name: String,
    pub triggered_at: String,
    pub chime_muted: bool,
    pub remaining_secs: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HvacMode {
    Heat,
    Auto,
    Eco,
    Off,
}

impl HvacMode {
    pub const ALL: [HvacMode; 4] = [HvacMode::Heat, HvacMode::Auto, HvacMode::Eco, HvacMode::Off];

    pub fn label(self) -> &'static str {
        match self {
            Self::Heat => tr("Heat"),
            Self::Auto => tr("Auto"),
            Self::Eco => tr("Eco"),
            Self::Off => tr("Off"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClimateSourceKind {
    RaspberryPiLocal,
    ExternalApi,
}

impl ClimateSourceKind {
    pub fn badge(self) -> &'static str {
        match self {
            Self::RaspberryPiLocal => "PI SENSOR",
            Self::ExternalApi => "EXT API",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SensorReading {
    pub id: String,
    pub label: String,
    pub source: ClimateSourceKind,
    pub temperature_c: f32,
    pub humidity_percent: Option<f32>,
    pub is_outdoor: bool,
    pub online: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClimateState {
    pub target_celsius: f32,
    pub min_celsius: f32,
    pub max_celsius: f32,
    pub mode: HvacMode,
    pub pi_sensor: SensorReading,
    pub external_sensors: Vec<SensorReading>,
    pub history_24h: Vec<f32>,
    pub api_pending_sync: bool,
    /// A thermostat is connected, so the setpoint and mode can really be changed.
    #[serde(default)]
    pub thermostat_available: bool,
}

impl ClimateState {
    pub fn primary_indoor_celsius(&self) -> f32 {
        if self.pi_sensor.online {
            let ext_indoor: Vec<f32> = self
                .external_sensors
                .iter()
                .filter(|s| s.online && !s.is_outdoor)
                .map(|s| s.temperature_c)
                .collect();
            if ext_indoor.is_empty() {
                self.pi_sensor.temperature_c
            } else {
                let sum: f32 = ext_indoor.iter().sum::<f32>() + self.pi_sensor.temperature_c;
                sum / (ext_indoor.len() as f32 + 1.0)
            }
        } else {
            self.external_sensors
                .iter()
                .find(|s| s.online && !s.is_outdoor)
                .map(|s| s.temperature_c)
                .unwrap_or(self.pi_sensor.temperature_c)
        }
    }

    pub fn outdoor_celsius(&self) -> Option<f32> {
        self.external_sensors
            .iter()
            .find(|s| s.is_outdoor && s.online)
            .map(|s| s.temperature_c)
    }

    pub fn is_actively_heating(&self) -> bool {
        match self.mode {
            HvacMode::Off => false,
            HvacMode::Heat | HvacMode::Auto => {
                self.primary_indoor_celsius() < self.target_celsius - 0.15
            }
            HvacMode::Eco => self.primary_indoor_celsius() < (self.target_celsius - 2.0),
        }
    }
}

#[derive(Debug, Clone)]
pub struct HomeStateSnapshot {
    pub lights: Vec<LightDevice>,
    pub sonos: SonosState,
    pub spotify: SpotifyCatalog,
    pub cameras: Vec<CameraFeedInfo>,
    pub climate: ClimateState,
    pub weather: WeatherReport,
    /// Whether each integration is reachable right now.
    pub links: HashMap<IntegrationApp, LinkStatus>,
}

impl HomeStateSnapshot {
    pub fn link(&self, app: IntegrationApp) -> LinkStatus {
        self.links.get(&app).cloned().unwrap_or_default()
    }

    /// A home with nothing set up yet: no lights, no speaker, no cameras, no sensor reading.
    pub fn empty(climate: &crate::config::ClimateConfig, weather: WeatherReport) -> Self {
        Self {
            lights: Vec::new(),
            sonos: SonosState::idle(),
            spotify: SpotifyCatalog::signed_out(),
            cameras: Vec::new(),
            climate: ClimateState {
                target_celsius: climate.default_target_celsius,
                min_celsius: climate.min_target_celsius,
                max_celsius: climate.max_target_celsius,
                mode: HvacMode::Auto,
                pi_sensor: SensorReading {
                    id: "pi_sensor".into(),
                    label: climate.display_pi_sensor_label().to_string(),
                    source: ClimateSourceKind::RaspberryPiLocal,
                    temperature_c: 0.0,
                    humidity_percent: None,
                    is_outdoor: false,
                    online: false,
                    updated_at: String::new(),
                },
                external_sensors: Vec::new(),
                history_24h: Vec::new(),
                api_pending_sync: false,
                thermostat_available: false,
            },
            weather,
            links: HashMap::new(),
        }
    }
}

/// Background tint used when nothing is playing.
pub const NEUTRAL_PALETTE: [[f32; 3]; 3] =
    [[0.18, 0.32, 0.62], [0.42, 0.24, 0.58], [0.12, 0.42, 0.52]];

impl SonosState {
    /// No speaker connected, nothing playing.
    pub fn idle() -> Self {
        Self {
            speaker_name: String::new(),
            online: false,
            volume: 0,
            muted: false,
            transport: TransportState::Stopped,
            source: AudioSourceKind::LineIn,
            track_title: String::new(),
            artist: String::new(),
            album: String::new(),
            position_secs: 0,
            duration_secs: 0,
            palette: NEUTRAL_PALETTE,
            album_art: None,
        }
    }

    /// Forgets the current track, keeping the speaker and its volume.
    pub fn clear_track(&mut self) {
        self.track_title.clear();
        self.artist.clear();
        self.album.clear();
        self.position_secs = 0;
        self.duration_secs = 0;
        self.album_art = None;
        self.palette = NEUTRAL_PALETTE;
    }

    pub fn has_track(&self) -> bool {
        !self.track_title.is_empty()
    }
}

impl SpotifyCatalog {
    pub fn signed_out() -> Self {
        Self {
            authenticated: false,
            account_label: String::new(),
            target_speaker: String::new(),
            playlists: Vec::new(),
            tracks: Vec::new(),
            search_query: String::new(),
            search_results: Vec::new(),
            searching: false,
        }
    }
}
