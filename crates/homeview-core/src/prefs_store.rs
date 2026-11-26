//! Preferences that survive a restart: units, clock format, brightness, chime, accessibility
//! settings and the saved weather cities.

use std::path::Path;

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::accounts::SystemPreferences;
use crate::weather::SavedLocation;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedPrefs {
    pub system: SystemPreferences,
    pub reduce_motion: bool,
    pub high_contrast: bool,
    pub large_text: bool,
    pub weather_cities: Vec<SavedLocation>,
    pub active_city: Option<String>,
    /// Whether Stable updates may install themselves: on, off, or never chosen.
    pub automatic_updates: homeview_system::update::AutomaticUpdates,
    /// The Stable update that is waiting, and when it was first found (local time,
    /// `2026-12-01T15:00:00`), for the night install.
    pub update_first_seen: Option<(String, String)>,
    /// The Stable version the display has already asked about, so it asks once.
    pub update_asked: Option<String>,
    /// The temperature sensor chosen in Settings, by its serial.
    pub room_sensor: Option<String>,
}

impl PersistedPrefs {
    pub const DEFAULT_PATH: &'static str = "config/preferences.json";

    /// Loads preferences, falling back to defaults when the file is missing or unreadable.
    pub fn load(path: &Path) -> Self {
        if !path.exists() {
            return Self::default();
        }
        let parsed = std::fs::read_to_string(path)
            .with_context(|| format!("reading {}", path.display()))
            .and_then(|raw| serde_json::from_str::<Self>(&raw).context("parsing preferences JSON"));
        match parsed {
            Ok(prefs) => prefs,
            Err(err) => {
                tracing::warn!(
                    "Ignoring unreadable preferences at {}: {:#}",
                    path.display(),
                    err
                );
                Self::default()
            }
        }
    }

    /// Writes to a temporary file first so a power cut cannot leave a half-written file behind.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}
