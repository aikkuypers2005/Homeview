use std::path::Path;

use anyhow::Context;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HomeviewConfig {
    pub display: DisplayConfig,
    pub runtime: RuntimeConfig,
    pub lighting: LightingConfig,
    pub audio: AudioConfig,
    pub cameras: CamerasConfig,
    pub climate: ClimateConfig,
}

impl Default for HomeviewConfig {
    fn default() -> Self {
        Self {
            display: DisplayConfig::default(),
            runtime: RuntimeConfig::default(),
            lighting: LightingConfig::default(),
            audio: AudioConfig::default(),
            cameras: CamerasConfig::default(),
            climate: ClimateConfig::default(),
        }
    }
}

impl HomeviewConfig {
    pub fn load_or_default() -> Self {
        let candidates = ["config/homeview.toml", "config/homeview.example.toml"];
        for candidate in candidates {
            let path = Path::new(candidate);
            if path.exists() {
                match Self::from_path(path) {
                    Ok(cfg) => {
                        tracing::info!("Loaded configuration from {}", path.display());
                        return cfg;
                    }
                    Err(err) => {
                        tracing::warn!("Failed reading {}: {:#}", path.display(), err);
                    }
                }
            }
        }
        tracing::info!("Using built-in default configuration (simulator_mode = true)");
        Self::default()
    }

    pub fn from_path(path: &Path) -> anyhow::Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("could not read config file {}", path.display()))?;
        toml::from_str(&raw)
            .with_context(|| format!("invalid TOML in config file {}", path.display()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayConfig {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub idle_dim_seconds: u64,
    pub backlight_sysfs_path: String,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            title: "Homeview".to_string(),
            width: 1920,
            height: 1200,
            fullscreen: false,
            idle_dim_seconds: 300,
            backlight_sysfs_path: "/sys/class/backlight/10-0045/brightness".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RuntimeConfig {
    pub simulator_mode: bool,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            simulator_mode: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LightingConfig {
    pub hue: HueConfig,
    pub wiz: WizConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HueConfig {
    pub enabled: bool,
    pub bridge_ip: String,
    pub application_key: String,
}

impl Default for HueConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bridge_ip: "192.168.1.50".to_string(),
            application_key: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WizConfig {
    pub enabled: bool,
    pub broadcast_addr: String,
    pub poll_interval_secs: u64,
}

impl Default for WizConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            broadcast_addr: "255.255.255.255:38899".to_string(),
            poll_interval_secs: 10,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    pub sonos: SonosConfig,
    pub spotify: SpotifyConfig,
    pub chime: ChimeConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SonosConfig {
    pub enabled: bool,
    pub speaker_ip: String,
    pub speaker_name: String,
}

impl Default for SonosConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            speaker_ip: "192.168.1.60".to_string(),
            speaker_name: "Sonos Soundbar".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SpotifyConfig {
    pub enabled: bool,
    pub client_id: String,
    pub redirect_uri: String,
}

impl Default for SpotifyConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            client_id: String::new(),
            redirect_uri: "http://127.0.0.1:8888/callback".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ChimeConfig {
    pub enabled: bool,
    pub volume: f32,
    pub custom_wav_path: String,
}

impl Default for ChimeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            volume: 0.85,
            custom_wav_path: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CamerasConfig {
    pub enabled: bool,
    pub eufy_ws_url: String,
    pub doorbell_auto_dismiss_secs: u32,
    pub feeds: Vec<CameraFeedConfig>,
}

impl Default for CamerasConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            eufy_ws_url: "ws://127.0.0.1:3000".to_string(),
            doorbell_auto_dismiss_secs: 45,
            feeds: vec![
                CameraFeedConfig {
                    id: "front_door".to_string(),
                    name: "Front Doorbell".to_string(),
                    is_doorbell: true,
                    rtsp_url: "rtsp://127.0.0.1:8554/front_door".to_string(),
                },
                CameraFeedConfig {
                    id: "backyard".to_string(),
                    name: "Garden Camera".to_string(),
                    is_doorbell: false,
                    rtsp_url: "rtsp://127.0.0.1:8554/backyard".to_string(),
                },
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraFeedConfig {
    pub id: String,
    pub name: String,
    pub is_doorbell: bool,
    pub rtsp_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ClimateConfig {
    pub pi_sensor_enabled: bool,
    pub pi_sensor_path: String,
    pub pi_sensor_label: String,
    pub external_api_enabled: bool,
    pub external_api_url: String,
    pub default_target_celsius: f32,
    pub min_target_celsius: f32,
    pub max_target_celsius: f32,
}

impl Default for ClimateConfig {
    fn default() -> Self {
        Self {
            pi_sensor_enabled: false,
            pi_sensor_path: "/sys/bus/w1/devices/28-000000000000/w1_slave".to_string(),
            pi_sensor_label: "Hallway Panel (Pi)".to_string(),
            external_api_enabled: false,
            external_api_url: "http://192.168.1.70/api/climate".to_string(),
            default_target_celsius: 21.0,
            min_target_celsius: 15.0,
            max_target_celsius: 28.0,
        }
    }
}
