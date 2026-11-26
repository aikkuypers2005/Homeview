//! What the display is running on.

use std::path::{Path, PathBuf};

/// The name of the hardware: "Raspberry Pi 4 Model B Rev 1.5" on a Pi, or the kind of
/// computer otherwise.
pub fn model() -> String {
    std::fs::read_to_string("/proc/device-tree/model")
        .ok()
        .map(|text| clean_model(&text))
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| match std::env::consts::OS {
            "windows" => "Windows computer".to_string(),
            "macos" => "Mac".to_string(),
            _ => "Computer".to_string(),
        })
}

/// The model file ends in a zero byte; this removes it and any stray spaces.
fn clean_model(text: &str) -> String {
    text.trim_matches(|c: char| c == '\0' || c.is_whitespace())
        .to_string()
}

/// A temperature sensor found on the Raspberry Pi's 1-Wire pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundSensor {
    /// The sensor's own serial, as the Pi names it ("28-0316a2795bff").
    pub id: String,
    /// The file its reading is in.
    pub path: PathBuf,
}

/// The DS18B20 sensors under `devices` (on a Pi: `/sys/bus/w1/devices`), by serial.
pub fn temperature_sensors_in(devices: &Path) -> Vec<FoundSensor> {
    let mut sensors: Vec<FoundSensor> = std::fs::read_dir(devices)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().to_string_lossy().to_string();
            // DS18B20 serials start with their family code, 28.
            let path = entry.path().join("w1_slave");
            (id.starts_with("28-") && path.exists()).then_some(FoundSensor { id, path })
        })
        .collect();
    sensors.sort_by(|a, b| a.id.cmp(&b.id));
    sensors
}

/// The temperature sensors this device can see.
pub fn temperature_sensors() -> Vec<FoundSensor> {
    temperature_sensors_in(Path::new("/sys/bus/w1/devices"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_name_is_tidied() {
        assert_eq!(
            clean_model("Raspberry Pi 4 Model B Rev 1.5\0"),
            "Raspberry Pi 4 Model B Rev 1.5"
        );
        assert_eq!(clean_model(" \0"), "");
        assert!(!model().is_empty());
    }

    #[test]
    fn only_temperature_sensors_with_a_reading_are_found() {
        let folder = std::env::temp_dir().join(format!("homeview-w1-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        for (name, has_reading) in [
            ("28-0316a2795bff", true),
            ("28-000000000001", true),
            ("28-broken", false),
            ("w1_bus_master1", true),
            ("10-000802be73fa", true),
        ] {
            std::fs::create_dir_all(folder.join(name)).unwrap();
            if has_reading {
                std::fs::write(folder.join(name).join("w1_slave"), "t=20437").unwrap();
            }
        }
        let ids: Vec<String> = temperature_sensors_in(&folder)
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(ids, ["28-000000000001", "28-0316a2795bff"]);
        assert!(temperature_sensors_in(&folder.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }
}
