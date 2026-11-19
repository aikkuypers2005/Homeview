use std::collections::HashMap;
use std::path::Path;

use anyhow::Context;
use chrono::Local;
use serde::{Deserialize, Serialize};

use crate::models::RgbaFrame;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IntegrationApp {
    Spotify,
    Sonos,
    Eufy,
    PhilipsHue,
    Wiz,
}

impl IntegrationApp {
    pub const ALL: [IntegrationApp; 5] = [
        IntegrationApp::Spotify,
        IntegrationApp::Sonos,
        IntegrationApp::Eufy,
        IntegrationApp::PhilipsHue,
        IntegrationApp::Wiz,
    ];

    pub fn slug(self) -> &'static str {
        match self {
            Self::Spotify => "spotify",
            Self::Sonos => "sonos",
            Self::Eufy => "eufy",
            Self::PhilipsHue => "hue",
            Self::Wiz => "wiz",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "spotify" => Some(Self::Spotify),
            "sonos" => Some(Self::Sonos),
            "eufy" => Some(Self::Eufy),
            "hue" | "philips-hue" => Some(Self::PhilipsHue),
            "wiz" => Some(Self::Wiz),
            _ => None,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Spotify => "Spotify",
            Self::Sonos => "Sonos",
            Self::Eufy => "Eufy Security",
            Self::PhilipsHue => "Philips Hue",
            Self::Wiz => "WiZ",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::Spotify => "Music",
            Self::Sonos => "Soundbar",
            Self::Eufy => "Doorbell and cameras",
            Self::PhilipsHue => "Lighting",
            Self::Wiz => "Lighting",
        }
    }

    pub fn account_field_label(self) -> &'static str {
        match self {
            Self::Spotify => "Spotify Account",
            Self::Sonos => "IP Address",
            Self::Eufy => "Eufy Account",
            Self::PhilipsHue => "IP Address",
            Self::Wiz => "Broadcast Address",
        }
    }

    pub fn detail_field_label(self) -> &'static str {
        match self {
            Self::Spotify => "Plan",
            Self::Sonos => "Notes",
            Self::Eufy => "Cameras",
            Self::PhilipsHue => "Notes",
            Self::Wiz => "Notes",
        }
    }

    pub fn scan_headline(self) -> &'static str {
        match self {
            Self::Spotify => "Set Up Spotify from Your Phone",
            Self::Sonos => "Set Up Sonos from Your Phone",
            Self::Eufy => "Set Up Eufy Security from Your Phone",
            Self::PhilipsHue => "Set Up Philips Hue from Your Phone",
            Self::Wiz => "Set Up WiZ from Your Phone",
        }
    }

    pub fn scan_steps(self) -> [&'static str; 3] {
        let detail = match self {
            Self::Spotify => "Scan the code and enter the Spotify account this display should use.",
            Self::Sonos => "Scan the code and enter your soundbar's name and IP address.",
            Self::Eufy => "Scan the code and enter the Eufy account and cameras to show.",
            Self::PhilipsHue => "Scan the code and enter your Hue Bridge's name and IP address.",
            Self::Wiz => "Scan the code and enter the network your WiZ bulbs are on.",
        };
        [
            "Open the camera on a phone connected to the same Wi-Fi as this display.",
            detail,
            "Tap Save on your phone. This screen updates straight away.",
        ]
    }
    pub fn sample_connected_account(self) -> ConnectedAccount {
        let now = Local::now().format("%b %-d, %Y · %H:%M").to_string();
        match self {
            Self::Spotify => ConnectedAccount {
                app: self,
                display_name: "Demo Listener".into(),
                account_id: "demo@example.com".into(),
                plan_or_detail: "Spotify Premium".into(),
                connected_at: now,
            },
            Self::Sonos => ConnectedAccount {
                app: self,
                display_name: "Living Room Sonos Arc".into(),
                account_id: "192.168.1.60:1400".into(),
                plan_or_detail: "Demo".into(),
                connected_at: now,
            },
            Self::Eufy => ConnectedAccount {
                app: self,
                display_name: "HomeBase 3 Security".into(),
                account_id: "demo@example.com".into(),
                plan_or_detail: "Front Doorbell, Garden".into(),
                connected_at: now,
            },
            Self::PhilipsHue => ConnectedAccount {
                app: self,
                display_name: "Philips Hue Bridge Pro".into(),
                account_id: "192.168.1.50".into(),
                plan_or_detail: "Demo".into(),
                connected_at: now,
            },
            Self::Wiz => ConnectedAccount {
                app: self,
                display_name: "WiZ Home Mesh".into(),
                account_id: "192.168.1.255:38899".into(),
                plan_or_detail: "Demo".into(),
                connected_at: now,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectedAccount {
    pub app: IntegrationApp,
    pub display_name: String,
    pub account_id: String,
    pub plan_or_detail: String,
    pub connected_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AccountStore {
    pub accounts: HashMap<IntegrationApp, ConnectedAccount>,
}

impl AccountStore {
    pub const DEFAULT_PATH: &'static str = "config/accounts.json";

    /// Loads saved setup details. With `seed_demo` (the `--demo` flag) and no saved file,
    /// starts with sample accounts so the connected screens can be previewed.
    pub fn load_or_seed(path: &Path, seed_demo: bool) -> Self {
        if path.exists() {
            match std::fs::read_to_string(path)
                .with_context(|| format!("reading {}", path.display()))
                .and_then(|raw| serde_json::from_str::<Self>(&raw).context("parsing accounts JSON"))
            {
                Ok(store) => {
                    tracing::info!(
                        "Loaded {} connected app account(s) from {}",
                        store.accounts.len(),
                        path.display()
                    );
                    return store;
                }
                Err(err) => {
                    tracing::warn!("Failed loading {}: {:#}", path.display(), err);
                }
            }
        }

        let mut store = Self::default();
        if seed_demo {
            store.set_account(IntegrationApp::Spotify.sample_connected_account());
            store.set_account(IntegrationApp::Sonos.sample_connected_account());
            store.set_account(IntegrationApp::PhilipsHue.sample_connected_account());
        }
        store
    }

    pub fn save_to_path(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        // Write to a temporary file first so a power cut cannot leave a half-written file.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn get(&self, app: IntegrationApp) -> Option<&ConnectedAccount> {
        self.accounts.get(&app)
    }

    pub fn is_connected(&self, app: IntegrationApp) -> bool {
        self.accounts.contains_key(&app)
    }

    pub fn set_account(&mut self, account: ConnectedAccount) {
        self.accounts.insert(account.app, account);
    }

    pub fn sign_out(&mut self, app: IntegrationApp) -> bool {
        self.accounts.remove(&app).is_some()
    }

    pub fn connected_count(&self) -> usize {
        self.accounts.len()
    }
}

#[derive(Debug, Clone)]
pub struct PairingSession {
    pub app: IntegrationApp,
    pub code: String,
    pub pair_url: String,
    pub qr_frame: RgbaFrame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TempUnit {
    Celsius,
    Fahrenheit,
}

impl TempUnit {
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Celsius => "°C",
            Self::Fahrenheit => "°F",
        }
    }

    pub fn convert(self, celsius: f32) -> f32 {
        match self {
            Self::Celsius => celsius,
            Self::Fahrenheit => celsius * 1.8 + 32.0,
        }
    }

    /// Whole degrees with no unit letter, e.g. `14°`. Used for weather.
    pub fn whole(self, celsius: f32) -> String {
        format!("{}°", crate::weather::whole_degrees(self.convert(celsius)))
    }

    /// Indoor readings and the thermostat setpoint, with the unit letter: `20.5°C` or `69°F`.
    pub fn format_with_unit(self, celsius: f32) -> String {
        format!("{}{}", self.precise_number(celsius), self.symbol())
    }

    /// As `format_with_unit` without the unit letter: `20.5°` or `69°`.
    pub fn format_degree_only(self, celsius: f32) -> String {
        format!("{}°", self.precise_number(celsius))
    }

    /// Half-degree precision in Celsius, whole degrees in Fahrenheit, never "-0".
    fn precise_number(self, celsius: f32) -> String {
        match self {
            Self::Celsius => {
                let tenths = (celsius * 10.0).round() / 10.0;
                format!("{:.1}", if tenths == 0.0 { 0.0 } else { tenths })
            }
            Self::Fahrenheit => crate::weather::whole_degrees(self.convert(celsius)).to_string(),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemPreferences {
    pub device_name: String,
    pub temp_unit: TempUnit,
    pub use_24h_time: bool,
    pub chime_enabled: bool,
    pub chime_volume_percent: u8,
    pub brightness_percent: u8,
    pub idle_dim_seconds: u64,
    /// Detected at startup, never read from disk.
    #[serde(skip)]
    pub lan_ip: String,
    #[serde(skip)]
    pub portal_port: u16,
}

impl Default for SystemPreferences {
    fn default() -> Self {
        Self {
            device_name: "Living Room Homeview".into(),
            temp_unit: TempUnit::Celsius,
            use_24h_time: true,
            chime_enabled: true,
            chime_volume_percent: 85,
            brightness_percent: 90,
            idle_dim_seconds: 300,
            lan_ip: "127.0.0.1".into(),
            portal_port: 8900,
        }
    }
}
