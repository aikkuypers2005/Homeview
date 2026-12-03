use std::path::Path;

use anyhow::{bail, Context};

/// Linux `hwmon` driver names that represent room temperature/humidity sensors
/// rather than the Pi's own CPU or voltage sensors (`cpu_thermal`, `raspberrypi-hwmon`).
pub const HWMON_ROOM_DRIVERS: &[&str] = &["sht4x", "sht3x", "shtc1", "shtc3", "bme280"];

/// A single room-climate sample read from a sensor wired to the Raspberry Pi.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PiSensorReading {
    pub temperature_c: f32,
    pub humidity_percent: Option<f32>,
}

/// Parses either a Linux 1-Wire DS18B20 `w1_slave` file (`... YES\n... t=21375`)
/// or a Linux hwmon/thermal millidegree file (`21375`) into degrees Celsius.
pub fn parse_pi_sensor_raw(raw: &str) -> anyhow::Result<f32> {
    let trimmed = raw.trim();
    if trimmed.contains("w1_slave") || trimmed.contains("t=") {
        let mut lines = trimmed.lines();
        let first = lines.next().unwrap_or_default();
        if first.contains("crc=") && !first.ends_with("YES") {
            bail!("1-Wire sensor CRC check failed: {first}");
        }
        if let Some(pos) = trimmed.find("t=") {
            let milli: i32 = trimmed[pos + 2..]
                .trim()
                .parse()
                .context("invalid millidegree value after t=")?;
            return Ok(milli as f32 / 1000.0);
        }
    }

    let milli: i32 = trimmed
        .parse()
        .context("expected millidegree integer in sysfs temperature file")?;
    Ok(milli as f32 / 1000.0)
}

/// Parses a Linux hwmon `humidity1_input` millipercent file (e.g. `47300` -> `47.3%`).
pub fn parse_pi_humidity_raw(raw: &str) -> anyhow::Result<f32> {
    let milli: i32 = raw
        .trim()
        .parse()
        .context("expected millipercent integer in sysfs humidity file")?;
    let percent = milli as f32 / 1000.0;
    if !(0.0..=100.0).contains(&percent) {
        bail!("humidity reading out of range: {percent}%");
    }
    Ok(percent)
}

/// Reads temperature (and sibling hwmon humidity, if present) from a local Pi sensor file.
pub async fn read_pi_sensor(path: &Path) -> anyhow::Result<PiSensorReading> {
    let content = tokio::fs::read_to_string(path)
        .await
        .with_context(|| format!("failed reading Pi sensor at {}", path.display()))?;
    let temperature_c = parse_pi_sensor_raw(&content)?;

    // Linux hwmon SHT4x/SHT3x/BME280 drivers expose `humidity1_input` right beside `temp1_input`.
    let humidity_percent = if path.file_name().and_then(|n| n.to_str()) == Some("temp1_input") {
        let humidity_path = path.with_file_name("humidity1_input");
        match tokio::fs::read_to_string(&humidity_path).await {
            Ok(raw) => parse_pi_humidity_raw(&raw).ok(),
            Err(_) => None,
        }
    } else {
        None
    };

    Ok(PiSensorReading {
        temperature_c,
        humidity_percent,
    })
}

pub async fn read_pi_temperature_celsius(path: &Path) -> anyhow::Result<f32> {
    Ok(read_pi_sensor(path).await?.temperature_c)
}
