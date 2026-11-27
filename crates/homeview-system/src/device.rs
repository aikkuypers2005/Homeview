//! What the display is running on.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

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

/// Why the display's time zone could not be changed, in words for the screen.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TimeZoneError {
    #[error("The time zone is set in this computer's own settings. Homeview changes it only on the Raspberry Pi.")]
    NotOnThisComputer,
    #[error("That is not a valid time zone name.")]
    InvalidName,
    #[error("This display does not know that time zone.")]
    Unknown,
    #[error("Homeview is not allowed to change the time zone. Install deploy/50-homeview-time.rules on the Raspberry Pi.")]
    NotAllowed,
    #[error("The time zone could not be changed: {0}")]
    Other(String),
}

/// True when `name` has the shape of an IANA time zone name (such as `"Europe/Amsterdam"`).
///
/// Checked before handing the name to `timedatectl`, so stray flags, path traversal or shell
/// punctuation can never reach the system tool.
pub fn valid_time_zone(name: &str) -> bool {
    if name.is_empty() || name.len() > 64 {
        return false;
    }
    if name.starts_with('-') || name.starts_with('/') || name.contains("..") {
        return false;
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-' | b'/'))
    {
        return false;
    }
    name.split('/').all(|part| !part.is_empty())
}

/// Turns what `timedatectl` printed when it refused into the reason to show.
fn explain_time_zone_error(printed: &str) -> TimeZoneError {
    let text = printed.to_lowercase();
    if text.contains("access denied")
        || text.contains("not authorized")
        || text.contains("authentication")
        || text.contains("permission")
    {
        TimeZoneError::NotAllowed
    } else if text.contains("time zone")
        && (text.contains("invalid") || text.contains("not installed"))
    {
        // A well-formed name the Pi has no entry for: "Invalid or not installed time zone".
        TimeZoneError::Unknown
    } else {
        TimeZoneError::Other(
            printed
                .lines()
                .next()
                .unwrap_or_default()
                .trim()
                .to_string(),
        )
    }
}

/// Sets the Raspberry Pi's system time zone via `timedatectl`. Refuses malformed names before
/// calling the system tool; on other computers does nothing and reports why.
pub async fn set_time_zone(name: &str) -> Result<(), TimeZoneError> {
    if !valid_time_zone(name) {
        return Err(TimeZoneError::InvalidName);
    }
    if !cfg!(target_os = "linux") {
        return Err(TimeZoneError::NotOnThisComputer);
    }
    let output = Command::new("timedatectl")
        .arg("set-timezone")
        .arg(name)
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|err| TimeZoneError::Other(err.to_string()))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(explain_time_zone_error(&String::from_utf8_lossy(
            &output.stderr,
        )))
    }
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

    #[test]
    fn valid_time_zone_names_are_accepted() {
        let sixty_four = "A".repeat(64);
        for name in [
            "Europe/Amsterdam",
            "America/Argentina/Buenos_Aires",
            "Etc/GMT+1",
            "Etc/GMT-12",
            "UTC",
            sixty_four.as_str(),
        ] {
            assert!(valid_time_zone(name), "{name} should be accepted");
        }
    }

    #[test]
    fn malformed_time_zone_names_are_refused() {
        let sixty_five = "A".repeat(65);
        for name in [
            "",
            "../etc/passwd",
            "Europe/Amsterdam; reboot",
            "-h",
            "Europe//Amsterdam",
            "/Europe/Amsterdam",
            "Europe/Amsterdam/",
            "Europe/..",
            sixty_five.as_str(),
        ] {
            assert!(!valid_time_zone(name), "{name:?} should be refused");
        }
    }

    #[test]
    fn time_zone_refusals_from_the_system_are_explained() {
        assert_eq!(
            explain_time_zone_error("Failed to set time zone: Access denied"),
            TimeZoneError::NotAllowed
        );
        assert_eq!(
            explain_time_zone_error(
                "Failed to set time zone: Invalid or not installed time zone 'Mars/Olympus'"
            ),
            TimeZoneError::Unknown
        );
        assert_eq!(
            explain_time_zone_error("Failed to connect to bus: No such file\nmore"),
            TimeZoneError::Other("Failed to connect to bus: No such file".to_string())
        );
    }

    #[cfg(not(target_os = "linux"))]
    #[tokio::test]
    async fn another_computer_has_its_time_zone_left_alone() {
        assert_eq!(
            set_time_zone("../etc/passwd").await,
            Err(TimeZoneError::InvalidName)
        );
        assert_eq!(
            set_time_zone("Europe/Amsterdam").await,
            Err(TimeZoneError::NotOnThisComputer)
        );
    }
}
