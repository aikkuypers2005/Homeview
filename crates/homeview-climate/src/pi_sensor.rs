use std::path::Path;

use anyhow::{bail, Context};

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

pub async fn read_pi_temperature_celsius(path: &Path) -> anyhow::Result<f32> {
    let content = tokio::fs::read_to_string(path)
        .await
        .with_context(|| format!("failed reading Pi sensor at {}", path.display()))?;
    parse_pi_sensor_raw(&content)
}
