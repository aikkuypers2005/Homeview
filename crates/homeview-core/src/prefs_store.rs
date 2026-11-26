//! Preferences that survive a restart: units, clock format, brightness, chime, accessibility
//! settings and the saved weather cities.

use std::path::Path;

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::accounts::{SystemPreferences, TextSize};
use crate::weather::SavedLocation;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "RawPersistedPrefs")]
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
    /// Whether the first-start Setup Assistant has finished. Left absent (`None`) in files
    /// written before the assistant existed so existing displays are not treated as brand new.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup_done: Option<bool>,
    /// Language code chosen for the display (for example `"nl"`), or `None` when not set yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

/// On-disk shape used when reading preferences so older files with the boolean `large_text`
/// flag upgrade cleanly to the three-step `text_size`.
#[derive(Default, Deserialize)]
#[serde(default)]
struct RawPersistedPrefs {
    system: SystemPreferences,
    reduce_motion: bool,
    high_contrast: bool,
    text_size: Option<TextSize>,
    large_text: bool,
    weather_cities: Vec<SavedLocation>,
    active_city: Option<String>,
    automatic_updates: homeview_system::update::AutomaticUpdates,
    update_first_seen: Option<(String, String)>,
    update_asked: Option<String>,
    room_sensor: Option<String>,
    setup_done: Option<bool>,
    language: Option<String>,
}

impl From<RawPersistedPrefs> for PersistedPrefs {
    fn from(raw: RawPersistedPrefs) -> Self {
        let text_size = raw.text_size.unwrap_or(if raw.large_text {
            TextSize::Large
        } else {
            TextSize::Default
        });
        Self {
            system: raw.system,
            reduce_motion: raw.reduce_motion,
            high_contrast: raw.high_contrast,
            text_size,
            weather_cities: raw.weather_cities,
            active_city: raw.active_city,
            automatic_updates: raw.automatic_updates,
            update_first_seen: raw.update_first_seen,
            update_asked: raw.update_asked,
            room_sensor: raw.room_sensor,
            setup_done: raw.setup_done,
            language: raw.language,
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_settings_file_with_large_text_true_loads_as_large_and_leaves_new_fields_unset() {
        let older_json = r#"{
            "reduce_motion": true,
            "high_contrast": false,
            "large_text": true,
            "active_city": "Amsterdam"
        }"#;
        let prefs: PersistedPrefs = serde_json::from_str(older_json).expect("parse older prefs");
        assert!(prefs.reduce_motion);
        assert_eq!(prefs.text_size, TextSize::Large);
        assert_eq!(prefs.setup_done, None);
        assert_eq!(prefs.language, None);
    }

    #[test]
    fn older_settings_file_with_large_text_false_loads_as_default() {
        let older_json = r#"{ "large_text": false }"#;
        let prefs: PersistedPrefs = serde_json::from_str(older_json).expect("parse older prefs");
        assert_eq!(prefs.text_size, TextSize::Default);
        assert_eq!(prefs.setup_done, None);
        assert_eq!(prefs.language, None);
    }

    #[test]
    fn explicit_text_size_wins_over_legacy_large_text_flag() {
        let mixed_json = r#"{ "large_text": true, "text_size": "Medium" }"#;
        let prefs: PersistedPrefs = serde_json::from_str(mixed_json).expect("parse mixed prefs");
        assert_eq!(prefs.text_size, TextSize::Medium);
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
            assert_eq!(loaded.text_size, size);
            assert_eq!(loaded.setup_done, setup_done);
            assert_eq!(loaded.language, language);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
