use std::collections::HashMap;
use std::path::Path;

use anyhow::Context;
use chrono::Local;
use homeview_i18n::{tr, DatePattern};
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
            Self::Spotify => tr("Music"),
            Self::Sonos => tr("Soundbar"),
            Self::Eufy => tr("Doorbell and cameras"),
            Self::PhilipsHue => tr("Lighting"),
            Self::Wiz => tr("Lighting"),
        }
    }

    /// What the stored address or account means, as a row label in Settings.
    pub fn account_field_label(self) -> &'static str {
        match self {
            Self::Spotify => tr("Account"),
            Self::Sonos => tr("IP Address"),
            Self::Eufy => tr("Helper Address"),
            Self::PhilipsHue => tr("Bridge Address"),
            Self::Wiz => tr("Network"),
        }
    }

    pub fn detail_field_label(self) -> &'static str {
        match self {
            Self::Spotify => tr("Plan"),
            Self::Sonos => tr("Model"),
            Self::Eufy => tr("Devices"),
            Self::PhilipsHue => tr("Lights"),
            Self::Wiz => tr("Lights"),
        }
    }

    /// How this integration connects, in one or two sentences for its Settings pane.
    pub fn connection_summary(self) -> &'static str {
        match self {
            Self::Spotify => tr("Sign in with your Spotify Premium account to browse your playlists and start music on your speakers."),
            Self::Sonos => tr("Sonos speakers are controlled directly over your Wi-Fi. No account is needed."),
            Self::Eufy => tr("Eufy cameras connect through the eufy-security-ws helper running on this device. The helper holds your Eufy sign-in; Homeview never sees it."),
            Self::PhilipsHue => tr("Hue lights are controlled through your Hue Bridge over your Wi-Fi. No account is needed."),
            Self::Wiz => tr("WiZ lights are controlled directly over your Wi-Fi. No account is needed."),
        }
    }

    /// The label on the button that searches the network, or `None` when there is nothing to search for.
    pub fn discovery_label(self) -> Option<&'static str> {
        match self {
            Self::Spotify => None,
            Self::Sonos => Some(tr("Find Speakers")),
            Self::Eufy => Some(tr("Connect to Helper")),
            Self::PhilipsHue => Some(tr("Find Hue Bridge")),
            Self::Wiz => Some(tr("Find Lights")),
        }
    }

    pub fn scan_headline(self) -> &'static str {
        match self {
            Self::Spotify => tr("Sign In from Your Phone"),
            Self::Sonos => tr("Or Enter the Address on Your Phone"),
            Self::Eufy => tr("Or Enter the Address on Your Phone"),
            Self::PhilipsHue => tr("Or Enter the Address on Your Phone"),
            Self::Wiz => tr("Name Your Lights on Your Phone"),
        }
    }

    pub fn scan_steps(self) -> [&'static str; 3] {
        let (second, third) = match self {
            Self::Spotify => (
                tr("Scan the code, enter your Spotify client ID and sign in to Spotify."),
                tr("Paste the address Spotify sends you to. This screen updates straight away."),
            ),
            Self::Sonos => (
                tr("Scan the code and type your speaker's IP address."),
                tr("Tap Connect on your phone. This screen updates straight away."),
            ),
            Self::Eufy => (
                tr("Scan the code and type the address of the eufy-security-ws helper."),
                tr("Tap Connect on your phone. This screen updates straight away."),
            ),
            Self::PhilipsHue => (
                tr("Scan the code and type your Hue Bridge's IP address."),
                tr("Tap Connect, then press the round button on the bridge."),
            ),
            Self::Wiz => (
                tr("Scan the code to see the lights that were found."),
                tr("Give each light a name and a room, then tap Save."),
            ),
        };
        [
            tr("Open the camera on a phone connected to the same Wi-Fi as this display."),
            second,
            third,
        ]
    }
    pub fn sample_connected_account(self) -> ConnectedAccount {
        self.sample_connected_account_at(Local::now().naive_local())
    }

    /// The sample account, shown as connected at `connected`: picture runs pass a fixed time
    /// so the pane reads the same in every run.
    pub fn sample_connected_account_at(self, connected: chrono::NaiveDateTime) -> ConnectedAccount {
        let now = homeview_i18n::date(DatePattern::ShortDateAndTime, connected);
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

/// A WiZ bulb the owner has added. Bulbs do not know their own names, so they are kept here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedWizBulb {
    /// Lowercase hex without separators.
    pub mac: String,
    /// Last known address; refreshed whenever the bulb is seen again.
    pub ip: String,
    pub name: String,
    pub room: String,
    #[serde(default)]
    pub module_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AccountStore {
    pub accounts: HashMap<IntegrationApp, ConnectedAccount>,
    #[serde(default)]
    pub wiz_bulbs: Vec<SavedWizBulb>,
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
        if app == IntegrationApp::Wiz {
            self.wiz_bulbs.clear();
        }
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
                homeview_i18n::decimal(if tenths == 0.0 { 0.0 } else { tenths } as f64, 1)
            }
            Self::Fahrenheit => crate::weather::whole_degrees(self.convert(celsius)).to_string(),
        }
    }
}
/// How much the display asks of its graphics chip.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GraphicsLevel {
    /// Chosen to suit the device, and lowered if movement turns out not to be smooth.
    #[default]
    Automatic,
    /// Everything: blur behind cards, smoothed edges, lively backgrounds.
    Full,
    /// All the movement, without blur or edge smoothing.
    Balanced,
    /// As Balanced, with the backgrounds redrawn less often still.
    Reduced,
}

/// How large text is drawn everywhere on the display (Settings > General > Text Size).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextSize {
    #[default]
    Default,
    Medium,
    Large,
}

impl TextSize {
    /// What every text size is multiplied by. Large matches the old Larger Text switch.
    pub fn scale(self) -> f32 {
        match self {
            Self::Default => 1.0,
            Self::Medium => 1.08,
            Self::Large => 1.15,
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
    pub graphics: GraphicsLevel,
    /// Detected at startup, never read from disk.
    #[serde(skip)]
    pub lan_ip: String,
    #[serde(skip)]
    pub portal_port: u16,
}

impl Default for SystemPreferences {
    fn default() -> Self {
        Self {
            device_name: tr("Living Room Homeview").into(),
            temp_unit: TempUnit::Celsius,
            use_24h_time: true,
            chime_enabled: true,
            chime_volume_percent: 85,
            brightness_percent: 90,
            idle_dim_seconds: 300,
            graphics: GraphicsLevel::Automatic,
            lan_ip: "127.0.0.1".into(),
            portal_port: 8900,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_display_name_follows_active_language() {
        homeview_i18n::with_language("en", || {
            assert_eq!(
                SystemPreferences::default().device_name,
                "Living Room Homeview"
            );
        });
        homeview_i18n::with_language("nl", || {
            assert_eq!(
                SystemPreferences::default().device_name,
                "Woonkamer Homeview"
            );
        });
    }

    #[test]
    fn a_sample_account_reads_connected_at_the_moment_it_is_given() {
        let moment = crate::pictures::time();
        homeview_i18n::with_language("en", || {
            let expected = homeview_i18n::date(DatePattern::ShortDateAndTime, moment);
            for app in IntegrationApp::ALL {
                let account = app.sample_connected_account_at(moment);
                assert_eq!(account.connected_at, expected, "{app:?}");
                assert_eq!(account, app.sample_connected_account_at(moment));
            }
        });
    }
}
