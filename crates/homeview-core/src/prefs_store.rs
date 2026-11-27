//! Preferences that survive a restart: units, clock format, brightness, chime, accessibility
//! settings and the saved weather cities.

use std::path::Path;

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::accounts::{SystemPreferences, TextSize};
use crate::weather::SavedLocation;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedPrefs {
    pub system: SystemPreferences,
    pub reduce_motion: bool,
    pub high_contrast: bool,
    pub text_size: TextSize,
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
    /// Whether the first-start Setup Assistant has been finished. Files written before the
    /// assistant existed do not have it, and that absence is what tells a display that was
    /// already in use from a new one, so it must never be filled in by default.
    pub setup_done: Option<bool>,
    /// The language the display speaks, as a code such as "nl"; `None` until one is chosen.
    pub language: Option<String>,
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
            .and_then(|raw| Self::parse(&raw));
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

    /// Reads the text of a settings file, including one written by an older version.
    ///
    /// Older versions had a single Larger Text switch, saved as `large_text`. When a file has
    /// that and no `text_size` yet, the switch being on becomes the largest of the three sizes.
    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        let mut value: serde_json::Value =
            serde_json::from_str(raw).context("parsing preferences JSON")?;
        if let Some(fields) = value.as_object_mut() {
            let was_large = fields.remove("large_text").and_then(|old| old.as_bool());
            if !fields.contains_key("text_size") && was_large == Some(true) {
                fields.insert(
                    "text_size".to_string(),
                    serde_json::to_value(TextSize::Large)?,
                );
            }
        }
        serde_json::from_value(value).context("parsing preferences JSON")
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A settings file as the version before Text Size wrote it.
    const OLDER_FILE: &str = r#"{
      "system": {
        "device_name": "Living Room Homeview",
        "temp_unit": "Celsius",
        "use_24h_time": true,
        "chime_enabled": true,
        "chime_volume_percent": 85,
        "brightness_percent": 70,
        "idle_dim_seconds": 300,
        "graphics": "Automatic"
      },
      "reduce_motion": true,
      "high_contrast": false,
      "large_text": true,
      "weather_cities": [
        {
          "name": "Amsterdam",
          "region_or_country": "Netherlands",
          "latitude": 52.3676,
          "longitude": 4.9041,
          "is_current_location": true
        }
      ],
      "active_city": "Amsterdam",
      "update_first_seen": null,
      "update_asked": null,
      "room_sensor": null
    }"#;

    #[test]
    fn an_older_file_with_larger_text_on_reads_as_large_and_leaves_the_new_settings_unset() {
        let prefs = PersistedPrefs::parse(OLDER_FILE).expect("parse older prefs");
        assert!(prefs.reduce_motion);
        assert_eq!(prefs.system.brightness_percent, 70);
        assert_eq!(prefs.text_size, TextSize::Large);
        assert_eq!(prefs.setup_done, None);
        assert_eq!(prefs.language, None);
        // Cities saved before the time zone and country were kept still load.
        assert_eq!(prefs.weather_cities[0].name, "Amsterdam");
        assert_eq!(prefs.weather_cities[0].time_zone, None);
    }

    #[test]
    fn an_older_file_with_larger_text_off_reads_as_the_default_size() {
        let off = OLDER_FILE.replace(r#""large_text": true"#, r#""large_text": false"#);
        let prefs = PersistedPrefs::parse(&off).expect("parse older prefs");
        assert_eq!(prefs.text_size, TextSize::Default);
        assert_eq!(prefs.setup_done, None);
        assert_eq!(prefs.language, None);
    }

    #[test]
    fn a_saved_text_size_wins_over_the_old_switch() {
        let mixed = r#"{ "large_text": true, "text_size": "Medium" }"#;
        let prefs = PersistedPrefs::parse(mixed).expect("parse mixed prefs");
        assert_eq!(prefs.text_size, TextSize::Medium);
    }

    #[test]
    fn an_older_file_on_disk_is_upgraded_and_saved_without_the_old_switch() {
        let dir =
            std::env::temp_dir().join(format!("homeview-prefs-older-test-{}", std::process::id()));
        let path = dir.join("preferences.json");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("make test folder");
        std::fs::write(&path, OLDER_FILE).expect("write older file");

        let loaded = PersistedPrefs::load(&path);
        assert_eq!(loaded.text_size, TextSize::Large);
        loaded.save(&path).expect("save upgraded prefs");
        let written = std::fs::read_to_string(&path).expect("read saved file");
        assert!(!written.contains("large_text"), "{written}");
        assert_eq!(PersistedPrefs::load(&path), loaded);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn text_size_setup_done_and_language_survive_saving_and_loading() {
        let dir =
            std::env::temp_dir().join(format!("homeview-prefs-fields-test-{}", std::process::id()));
        let path = dir.join("preferences.json");
        let _ = std::fs::remove_dir_all(&dir);

        for (size, setup_done, language) in [
            (TextSize::Default, None, None),
            (TextSize::Medium, Some(false), Some("nl".to_string())),
            (TextSize::Large, Some(true), Some("en".to_string())),
        ] {
            let prefs = PersistedPrefs {
                text_size: size,
                setup_done,
                language: language.clone(),
                ..PersistedPrefs::default()
            };
            prefs.save(&path).expect("save prefs");
            let loaded = PersistedPrefs::load(&path);
            assert_eq!(loaded, prefs);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
