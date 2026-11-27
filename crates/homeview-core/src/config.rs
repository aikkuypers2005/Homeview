use std::path::Path;

use anyhow::Context;
use homeview_i18n::tr;
use serde::{Deserialize, Serialize};

/// Settings that belong to the installation rather than to a person: the screen, the chime
/// sound file, extra camera streams and the temperature sensor. Devices and accounts are set up
/// in the Settings screen, not here.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HomeviewConfig {
    pub display: DisplayConfig,
    pub audio: AudioConfig,
    pub cameras: CamerasConfig,
    pub climate: ClimateConfig,
    pub updates: UpdatesConfig,
}

/// Where software updates come from. A released build already knows both; these override it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdatesConfig {
    /// The GitHub repository, as `owner/name`. Empty means updates are not set up.
    pub repository: String,
    /// The public half of the key releases are signed with.
    pub public_key: String,
    /// The hour of the night, local time, at which a waiting update installs itself.
    pub install_hour: u32,
}

impl Default for UpdatesConfig {
    fn default() -> Self {
        Self {
            repository: String::new(),
            public_key: String::new(),
            install_hour: 2,
        }
    }
}

impl HomeviewConfig {
    pub fn load_or_default() -> Self {
        let path = Path::new("config/homeview.toml");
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
        tracing::info!("No config/homeview.toml; using built-in defaults");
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    pub chime: ChimeConfig,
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
    pub doorbell_auto_dismiss_secs: u32,
    /// The program that turns camera video into pictures. Install with `apt install ffmpeg`.
    pub ffmpeg_path: String,
    /// Extra cameras that offer an RTSP stream directly, shown next to the Eufy ones.
    pub feeds: Vec<CameraFeedConfig>,
}

impl Default for CamerasConfig {
    fn default() -> Self {
        Self {
            doorbell_auto_dismiss_secs: 45,
            ffmpeg_path: "ffmpeg".to_string(),
            feeds: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraFeedConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub is_doorbell: bool,
    pub rtsp_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ClimateConfig {
    /// A temperature file to read, e.g. a DS18B20 at `/sys/bus/w1/devices/28-xxxx/w1_slave`.
    /// Leave empty to find the first 1-Wire sensor automatically.
    pub pi_sensor_path: String,
    pub pi_sensor_label: String,
    /// Thermostat API. While empty, the display shows temperature only and has no dial.
    pub thermostat_api_url: String,
    pub default_target_celsius: f32,
    pub min_target_celsius: f32,
    pub max_target_celsius: f32,
}

impl Default for ClimateConfig {
    fn default() -> Self {
        Self {
            pi_sensor_path: String::new(),
            pi_sensor_label: "This Room".to_string(),
            thermostat_api_url: String::new(),
            default_target_celsius: 21.0,
            min_target_celsius: 15.0,
            max_target_celsius: 28.0,
        }
    }
}

impl ClimateConfig {
    /// Returns the room sensor label for display: translates the built-in default (or an empty
    /// label) into the active language, while keeping any custom name as typed.
    pub fn display_pi_sensor_label(&self) -> &str {
        let trimmed = self.pi_sensor_label.trim();
        if trimmed.is_empty() || trimmed == "This Room" {
            tr("This Room")
        } else {
            trimmed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_or_empty_room_sensor_label_is_translated_while_custom_names_stay_as_typed() {
        let default_cfg = ClimateConfig::default();
        let empty_cfg = ClimateConfig {
            pi_sensor_label: "   ".to_string(),
            ..ClimateConfig::default()
        };
        let custom_cfg = ClimateConfig {
            pi_sensor_label: "Attic".to_string(),
            ..ClimateConfig::default()
        };

        homeview_i18n::with_language("en", || {
            assert_eq!(default_cfg.display_pi_sensor_label(), "This Room");
            assert_eq!(empty_cfg.display_pi_sensor_label(), "This Room");
            assert_eq!(custom_cfg.display_pi_sensor_label(), "Attic");
        });

        homeview_i18n::with_language("nl", || {
            assert_eq!(default_cfg.display_pi_sensor_label(), "Deze kamer");
            assert_eq!(empty_cfg.display_pi_sensor_label(), "Deze kamer");
            assert_eq!(custom_cfg.display_pi_sensor_label(), "Attic");
        });
    }
}
