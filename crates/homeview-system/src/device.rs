//! What the display is running on.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use homeview_i18n::{tr, trf};
use tokio::process::Command;

/// The name of the hardware: "Raspberry Pi 4 Model B Rev 1.5" on a Pi, or the kind of
/// computer otherwise.
pub fn model() -> String {
    std::fs::read_to_string("/proc/device-tree/model")
        .ok()
        .map(|text| clean_model(&text))
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| match std::env::consts::OS {
            "windows" => tr("Windows computer").to_string(),
            "macos" => tr("Mac").to_string(),
            _ => tr("Computer").to_string(),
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

/// Known Linux `hwmon` drivers for room temperature/humidity sensors (skipping CPU/board sensors).
const HWMON_ROOM_DRIVERS: &[&str] = &["sht4x", "sht3x", "shtc1", "shtc3", "bme280"];

/// The I2C hwmon room sensors under `hwmon_dir` (on a Pi: `/sys/class/hwmon`).
pub fn hwmon_sensors_in(hwmon_dir: &Path) -> Vec<FoundSensor> {
    let mut sensors: Vec<FoundSensor> = std::fs::read_dir(hwmon_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let root = entry.path();
            let driver = std::fs::read_to_string(root.join("name")).ok()?;
            let driver = driver.trim().to_string();
            if !HWMON_ROOM_DRIVERS.contains(&driver.as_str()) {
                return None;
            }
            let path = root.join("temp1_input");
            path.exists().then_some(FoundSensor {
                id: format!("{driver} ({})", entry.file_name().to_string_lossy()),
                path,
            })
        })
        .collect();
    sensors.sort_by(|a, b| a.id.cmp(&b.id));
    sensors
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

/// The temperature sensors this device can see (I2C hwmon room sensors and 1-Wire DS18B20s).
pub fn temperature_sensors() -> Vec<FoundSensor> {
    let mut sensors = hwmon_sensors_in(Path::new("/sys/class/hwmon"));
    sensors.extend(temperature_sensors_in(Path::new("/sys/bus/w1/devices")));
    sensors
}

/// Why the display's time zone could not be changed, in words for the screen.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TimeZoneError {
    #[error("{}", tr("The time zone is set in this computer's own settings. Homeview changes it only on the Raspberry Pi."))]
    NotOnThisComputer,
    #[error("{}", tr("That is not a valid time zone name."))]
    InvalidName,
    #[error("{}", tr("This display does not know that time zone."))]
    Unknown,
    #[error("{}", tr("Homeview is not allowed to change the time zone. Install deploy/50-homeview-time.rules on the Raspberry Pi."))]
    NotAllowed,
    #[error(
        "{}",
        tr("The system did not answer in time, so the time zone was not changed. Try again.")
    )]
    TimedOut,
    #[error("{}", trf!("The time zone could not be changed: {reason}", reason = .0))]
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
    run_time_zone_tool(
        "timedatectl",
        &time_zone_arguments(name),
        TIME_ZONE_TIME_LIMIT,
    )
    .await
}

/// How long `timedatectl` may take before it is stopped and the attempt counts as failed.
const TIME_ZONE_TIME_LIMIT: Duration = Duration::from_secs(10);

/// What `timedatectl` is given. The name is an argument of its own, never part of a line a
/// shell reads. `--no-ask-password` makes it refuse at once when the permission file is
/// missing, instead of waiting for a password nobody can type.
fn time_zone_arguments(name: &str) -> [&str; 3] {
    ["--no-ask-password", "set-timezone", name]
}

/// Runs `program` with `arguments`, stopping it after `limit`. The system task does one thing
/// at a time, so a tool that hangs here would hold up Wi-Fi and updates behind it.
async fn run_time_zone_tool(
    program: &str,
    arguments: &[&str],
    limit: Duration,
) -> Result<(), TimeZoneError> {
    let child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Dropped when the time is up, which ends the program rather than leaving it running.
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| TimeZoneError::Other(err.to_string()))?;
    let output = tokio::time::timeout(limit, child.wait_with_output())
        .await
        .map_err(|_| TimeZoneError::TimedOut)?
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
        // What timedatectl says with --no-ask-password when the permission file is missing.
        assert_eq!(
            explain_time_zone_error(
                "Failed to set time zone: Interactive authentication required."
            ),
            TimeZoneError::NotAllowed
        );
    }

    #[test]
    fn timedatectl_never_asks_for_a_password_and_gets_the_name_as_its_own_argument() {
        assert_eq!(
            time_zone_arguments("America/Argentina/Buenos_Aires"),
            [
                "--no-ask-password",
                "set-timezone",
                "America/Argentina/Buenos_Aires"
            ]
        );
        assert!(TIME_ZONE_TIME_LIMIT <= Duration::from_secs(10));
    }

    /// A command that takes about five seconds, on this computer's own shell.
    fn slow_command() -> (&'static str, Vec<&'static str>) {
        if cfg!(windows) {
            ("ping", vec!["-n", "6", "127.0.0.1"])
        } else {
            ("sleep", vec!["5"])
        }
    }

    /// A command that prints a refusal and fails, as timedatectl does.
    fn refusing_command() -> (&'static str, Vec<&'static str>) {
        if cfg!(windows) {
            ("cmd", vec!["/C", "echo Access denied 1>&2 & exit 1"])
        } else {
            ("sh", vec!["-c", "echo 'Access denied' >&2; exit 1"])
        }
    }

    #[tokio::test]
    async fn a_time_zone_tool_that_hangs_is_stopped_when_its_time_is_up() {
        let (program, arguments) = slow_command();
        let started = std::time::Instant::now();
        let result = run_time_zone_tool(program, &arguments, Duration::from_millis(300)).await;
        assert_eq!(result, Err(TimeZoneError::TimedOut));
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "gave up only after {:?}",
            started.elapsed()
        );
        assert!(TimeZoneError::TimedOut
            .to_string()
            .contains("did not answer in time"));
    }

    #[tokio::test]
    async fn a_time_zone_tool_that_refuses_or_is_missing_is_explained() {
        let (program, arguments) = refusing_command();
        assert_eq!(
            run_time_zone_tool(program, &arguments, Duration::from_secs(10)).await,
            Err(TimeZoneError::NotAllowed)
        );
        assert!(matches!(
            run_time_zone_tool("homeview-no-such-program", &[], Duration::from_secs(10)).await,
            Err(TimeZoneError::Other(_))
        ));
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
