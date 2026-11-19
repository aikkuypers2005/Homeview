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
            Self::Wiz => "WiZ Connected",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::Spotify => "Spotify Connect & Playlists on Sonos",
            Self::Sonos => "UPnP Soundbar Volume & Transport",
            Self::Eufy => "Doorbell Takeover & Live 2K Cameras",
            Self::PhilipsHue => "Hue Bridge CLIP v2 Local Lighting",
            Self::Wiz => "WiZ Local Wi-Fi UDP Smart Bulbs",
        }
    }

    pub fn account_field_label(self) -> &'static str {
        match self {
            Self::Spotify => "Apple / Spotify ID",
            Self::Sonos => "Speaker Host",
            Self::Eufy => "Eufy Account",
            Self::PhilipsHue => "Bridge IP",
            Self::Wiz => "Broadcast Subnet",
        }
    }

    pub fn detail_field_label(self) -> &'static str {
        match self {
            Self::Spotify => "Subscription",
            Self::Sonos => "Audio Protocol",
            Self::Eufy => "Connected Devices",
            Self::PhilipsHue => "Paired Lights",
            Self::Wiz => "Discovered Bulbs",
        }
    }

    pub fn scan_headline(self) -> &'static str {
        match self {
            Self::Spotify => "Sign In to Spotify with QR Code",
            Self::Sonos => "Link Sonos Soundbar with QR Code",
            Self::Eufy => "Sign In to Eufy Security with QR Code",
            Self::PhilipsHue => "Pair Philips Hue Bridge with QR Code",
            Self::Wiz => "Setup WiZ Smart Lighting with QR Code",
        }
    }

    pub fn scan_steps(self) -> [&'static str; 3] {
        match self {
            Self::Spotify => [
                "Open the Camera app on your iPhone or Android phone (on the same Wi-Fi).",
                "Scan the QR code to launch the local Homeview Spotify OAuth sign-in page.",
                "Approve access on your phone — this display will sign in automatically.",
            ],
            Self::Sonos => [
                "Connect your phone to the same home Wi-Fi network as your Sonos Soundbar.",
                "Scan the QR code to confirm your Sonos Household & speaker IP address.",
                "Tap Link Speaker on your phone to bind hardware volume & transport controls.",
            ],
            Self::Eufy => [
                "Scan the QR code with your phone camera over local home Wi-Fi.",
                "Sign in with your Anker / Eufy Security email, password manager, & 2FA code.",
                "Credentials stay strictly on this Raspberry Pi and enable live doorbell feeds.",
            ],
            Self::PhilipsHue => [
                "Press the physical round link button on top of your Philips Hue Bridge.",
                "Scan the QR code with your phone to confirm the Bridge IP and generate a key.",
                "Your rooms and scenes will sync immediately over local HTTPS CLIP v2.",
            ],
            Self::Wiz => [
                "Ensure your WiZ smart lights are powered on and joined to 2.4 GHz Wi-Fi.",
                "Scan the QR code to confirm your local broadcast subnet (:38899 UDP).",
                "Tap Connect on your phone to register discovered WiZ bulbs with Homeview.",
            ],
        }
    }

    pub fn sample_connected_account(self) -> ConnectedAccount {
        let now = Local::now().format("%b %-d, %Y · %H:%M").to_string();
        match self {
            Self::Spotify => ConnectedAccount {
                app: self,
                display_name: "Aik Kuypers".into(),
                account_id: "aik.kuypers@spotify.family".into(),
                plan_or_detail: "Spotify Premium · Lossless Ready".into(),
                connected_at: now,
                auth_secret: "sim_oauth_spotify_pkce_token".into(),
            },
            Self::Sonos => ConnectedAccount {
                app: self,
                display_name: "Living Room Sonos Arc".into(),
                account_id: "192.168.1.60:1400".into(),
                plan_or_detail: "Sonos S2 · HDMI eARC + Spotify".into(),
                connected_at: now,
                auth_secret: "RINCON_5CAAFD00123401400".into(),
            },
            Self::Eufy => ConnectedAccount {
                app: self,
                display_name: "HomeBase 3 Security".into(),
                account_id: "security@homeview.local".into(),
                plan_or_detail: "Front Doorbell + Garden Cam (2K)".into(),
                connected_at: now,
                auth_secret: "sim_eufy_ws_session".into(),
            },
            Self::PhilipsHue => ConnectedAccount {
                app: self,
                display_name: "Philips Hue Bridge Pro".into(),
                account_id: "192.168.1.50".into(),
                plan_or_detail: "3 Hue Color & Gradient Lights".into(),
                connected_at: now,
                auth_secret: "hue_clip_v2_app_key_local".into(),
            },
            Self::Wiz => ConnectedAccount {
                app: self,
                display_name: "WiZ Home Mesh".into(),
                account_id: "192.168.1.255:38899".into(),
                plan_or_detail: "3 WiZ Tunable & RGB Bulbs".into(),
                connected_at: now,
                auth_secret: "wiz_local_udp_38899".into(),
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
    #[serde(default)]
    pub auth_secret: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AccountStore {
    pub accounts: HashMap<IntegrationApp, ConnectedAccount>,
}

impl AccountStore {
    pub const DEFAULT_PATH: &'static str = "config/accounts.json";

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
            // Seed Spotify & Sonos as signed-in, leaving Eufy/Hue/WiZ ready to demonstrate QR login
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
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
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

    pub fn format_with_unit(self, celsius: f32) -> String {
        match self {
            Self::Celsius => format!("{celsius:.1}°C"),
            Self::Fahrenheit => format!("{:.0}°F", self.convert(celsius)),
        }
    }

    pub fn format_degree_only(self, celsius: f32) -> String {
        match self {
            Self::Celsius => format!("{celsius:.1}°"),
            Self::Fahrenheit => format!("{:.0}°", self.convert(celsius)),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemPreferences {
    pub device_name: String,
    pub temp_unit: TempUnit,
    pub use_24h_time: bool,
    pub chime_enabled: bool,
    pub chime_volume_percent: u8,
    pub brightness_percent: u8,
    pub idle_dim_seconds: u64,
    pub lan_ip: String,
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
