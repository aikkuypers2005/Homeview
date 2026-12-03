//! Room temperature from a sensor on the Pi, and the thermostat when one is configured.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Local;
use homeview_climate::external_api::{ExternalClimateProvider, RestExternalClimateApi};
use homeview_climate::pi_sensor::{read_pi_sensor, PiSensorReading, HWMON_ROOM_DRIVERS};
use homeview_core::config::HomeviewConfig;
use homeview_core::events::HomeEvent;
use homeview_core::models::{HvacMode, SensorReading};
use homeview_i18n::tr;

use crate::{plain, Hub, HubMsg};

const SENSOR_POLL_SECS: u64 = 30;
/// One point on the temperature history is kept per half hour, for a day.
const HISTORY_INTERVAL: Duration = Duration::from_secs(30 * 60);
const HISTORY_POINTS: usize = 48;
/// A new setpoint is sent once the dial has been still for this long.
const SETPOINT_DEBOUNCE: Duration = Duration::from_secs(1);
const API_TIMEOUT: Duration = Duration::from_secs(6);
/// Where Linux lists hwmon I2C climate sensors (e.g. `sht4x` for Adafruit SHT45).
const HWMON_DIR: &str = "/sys/class/hwmon";
/// Where Linux lists 1-Wire temperature sensors.
const ONE_WIRE_DIR: &str = "/sys/bus/w1/devices";

pub(crate) enum ClimateMsg {
    SensorRead(Result<PiSensorReading, String>),
    ThermostatRead(Result<Vec<SensorReading>, String>),
    SetpointSent(Result<(), String>),
}

pub(crate) struct Climate {
    configured_sensor: Option<PathBuf>,
    sensor: Option<PathBuf>,
    thermostat: Option<Arc<RestExternalClimateApi>>,
    send_setpoint_at: Option<Instant>,
    last_history_point: Option<Instant>,
    /// The thermostat's last failure has been reported, so it is not repeated every poll.
    thermostat_failure_shown: bool,
}

impl Climate {
    pub(crate) fn new(cfg: &HomeviewConfig) -> Self {
        let configured = cfg.climate.pi_sensor_path.trim();
        let url = cfg.climate.thermostat_api_url.trim();
        Self {
            configured_sensor: (!configured.is_empty()).then(|| PathBuf::from(configured)),
            sensor: None,
            thermostat: (!url.is_empty()).then(|| Arc::new(RestExternalClimateApi::new(url))),
            send_setpoint_at: None,
            last_history_point: None,
            thermostat_failure_shown: false,
        }
    }
}

/// Runs a thermostat request, giving up after limit so a silent thermostat cannot pile up
/// unanswered requests.
async fn within<T>(
    limit: Duration,
    request: impl std::future::Future<Output = anyhow::Result<T>>,
) -> Result<T, String> {
    match tokio::time::timeout(limit, request).await {
        Ok(result) => result.map_err(|e| plain(&e)),
        Err(_) => Err(tr("no answer").to_string()),
    }
}

/// The first supported I2C room climate sensor (`sht4x`, `sht3x`, `shtc3`, `bme280`)
/// under `dir` (on Linux: `/sys/class/hwmon`), skipping internal CPU/board sensors.
pub(crate) fn find_hwmon_sensor(dir: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let root = entry.path();
            let name = std::fs::read_to_string(root.join("name")).ok()?;
            let driver = name.trim();
            if !HWMON_ROOM_DRIVERS.contains(&driver) {
                return None;
            }
            let temp = root.join("temp1_input");
            temp.exists().then_some(temp)
        })
        .collect();
    candidates.sort();
    candidates.into_iter().next()
}

/// The first DS18B20-family sensor (their ids start with "28-") under `dir`.
pub(crate) fn find_one_wire_sensor(dir: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("28-"))
        .map(|entry| entry.path().join("w1_slave"))
        .filter(|path| path.exists())
        .collect();
    candidates.sort();
    candidates.into_iter().next()
}

impl Hub {
    pub(crate) fn start_climate(&mut self) {
        self.state.climate.thermostat_available = self.climate.thermostat.is_some();
        self.read_sensor();
        self.read_thermostat();
    }

    fn read_sensor(&mut self) {
        if self.climate.sensor.is_none() {
            // Looked for again each time, so a sensor plugged in later is picked up.
            self.climate.sensor = self
                .climate
                .configured_sensor
                .clone()
                .or_else(|| find_hwmon_sensor(Path::new(HWMON_DIR)))
                .or_else(|| find_one_wire_sensor(Path::new(ONE_WIRE_DIR)));
        }
        let Some(path) = self.climate.sensor.clone() else {
            return;
        };
        self.spawn_job(async move {
            let result = read_pi_sensor(&path).await.map_err(|e| plain(&e));
            HubMsg::Climate(ClimateMsg::SensorRead(result))
        });
    }

    fn read_thermostat(&mut self) {
        let Some(api) = self.climate.thermostat.clone() else {
            return;
        };
        self.spawn_job(async move {
            let result = within(API_TIMEOUT, api.fetch_sensors()).await;
            HubMsg::Climate(ClimateMsg::ThermostatRead(result))
        });
    }

    pub(crate) fn set_target(&mut self, celsius: f32) {
        if self.climate.thermostat.is_none() {
            return;
        }
        let climate = &mut self.state.climate;
        let clamped = celsius.clamp(climate.min_celsius, climate.max_celsius);
        climate.target_celsius = (clamped * 2.0).round() / 2.0;
        climate.api_pending_sync = true;
        self.climate.send_setpoint_at = Some(Instant::now() + SETPOINT_DEBOUNCE);
        self.publish_climate();
    }

    pub(crate) fn set_hvac_mode(&mut self, mode: HvacMode) {
        if self.climate.thermostat.is_none() {
            return;
        }
        self.state.climate.mode = mode;
        self.state.climate.api_pending_sync = true;
        self.climate.send_setpoint_at = Some(Instant::now());
        self.publish_climate();
    }

    pub(crate) fn tick_climate(&mut self) {
        if self.uptime_secs % SENSOR_POLL_SECS == 0 {
            self.read_sensor();
            self.read_thermostat();
        }
        let due = self
            .climate
            .send_setpoint_at
            .is_some_and(|at| at <= Instant::now());
        if due {
            self.climate.send_setpoint_at = None;
            if let Some(api) = self.climate.thermostat.clone() {
                let target = self.state.climate.target_celsius;
                let mode = self.state.climate.mode;
                self.spawn_job(async move {
                    let result = within(API_TIMEOUT, api.push_setpoint(target, mode)).await;
                    HubMsg::Climate(ClimateMsg::SetpointSent(result))
                });
            }
        }
    }

    pub(crate) fn on_climate_msg(&mut self, msg: ClimateMsg) {
        match msg {
            ClimateMsg::SensorRead(Ok(reading)) => {
                let rounded_temp = (reading.temperature_c * 10.0).round() / 10.0;
                let rounded_humidity = reading
                    .humidity_percent
                    .map(|rh| (rh * 10.0).round() / 10.0);
                let sensor = &mut self.state.climate.pi_sensor;
                let humidity_changed = match (sensor.humidity_percent, rounded_humidity) {
                    (Some(a), Some(b)) => (a - b).abs() > 0.05,
                    (None, None) => false,
                    _ => true,
                };
                let changed = !sensor.online
                    || (sensor.temperature_c - rounded_temp).abs() > 0.01
                    || humidity_changed;
                sensor.temperature_c = rounded_temp;
                sensor.humidity_percent = rounded_humidity;
                sensor.online = true;
                sensor.updated_at = Local::now().format("%H:%M").to_string();

                let history_due = self
                    .climate
                    .last_history_point
                    .map_or(true, |at| at.elapsed() >= HISTORY_INTERVAL);
                if history_due {
                    self.climate.last_history_point = Some(Instant::now());
                    let history = &mut self.state.climate.history_24h;
                    history.push(rounded_temp);
                    if history.len() > HISTORY_POINTS {
                        let excess = history.len() - HISTORY_POINTS;
                        history.drain(..excess);
                    }
                }
                if changed || history_due {
                    self.publish_climate();
                }
            }
            ClimateMsg::SensorRead(Err(reason)) => {
                if self.state.climate.pi_sensor.online {
                    tracing::warn!("Temperature sensor could not be read: {reason}");
                    self.state.climate.pi_sensor.online = false;
                    self.publish_climate();
                }
                // Look for the sensor afresh next time; it may have been re-plugged.
                self.climate.sensor = None;
            }
            ClimateMsg::ThermostatRead(Ok(sensors)) => {
                self.climate.thermostat_failure_shown = false;
                self.state.climate.external_sensors = sensors;
                self.publish_climate();
            }
            ClimateMsg::ThermostatRead(Err(reason)) => {
                for sensor in &mut self.state.climate.external_sensors {
                    sensor.online = false;
                }
                self.publish_climate();
                if !self.climate.thermostat_failure_shown {
                    self.climate.thermostat_failure_shown = true;
                    self.notice(tr("Thermostat did not answer"), reason);
                }
            }
            ClimateMsg::SetpointSent(Ok(())) => {
                // A newer change may already be waiting to go out.
                if self.climate.send_setpoint_at.is_none() {
                    self.state.climate.api_pending_sync = false;
                    self.publish_climate();
                }
            }
            ClimateMsg::SetpointSent(Err(reason)) => {
                // Not sent again by itself: the next change of the dial tries afresh.
                if self.climate.send_setpoint_at.is_none() {
                    self.state.climate.api_pending_sync = false;
                    self.publish_climate();
                }
                self.notice(tr("Thermostat did not take the change"), reason);
            }
        }
    }

    fn publish_climate(&self) {
        self.publish(HomeEvent::ClimateUpdated(Box::new(
            self.state.climate.clone(),
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_first_one_wire_temperature_sensor() {
        let dir = std::env::temp_dir().join(format!("homeview-w1-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // The bus master and an unrelated chip must be skipped.
        for name in [
            "w1_bus_master1",
            "10-000801234567",
            "28-00000b",
            "28-00000a",
        ] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
        }
        assert_eq!(find_one_wire_sensor(&dir), None, "no readings file yet");

        std::fs::write(dir.join("28-00000b").join("w1_slave"), "x").unwrap();
        std::fs::write(dir.join("28-00000a").join("w1_slave"), "x").unwrap();
        std::fs::write(dir.join("10-000801234567").join("w1_slave"), "x").unwrap();
        assert_eq!(
            find_one_wire_sensor(&dir),
            Some(dir.join("28-00000a").join("w1_slave"))
        );

        assert_eq!(find_one_wire_sensor(&dir.join("missing")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_sht4x_hwmon_sensor_and_skips_cpu_thermal() {
        let dir = std::env::temp_dir().join(format!("homeview-hwmon-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (slot, name, has_temp) in [
            ("hwmon0", "cpu_thermal\n", true),
            ("hwmon1", "rpi_volt\n", true),
            ("hwmon2", "sht4x\n", true),
            ("hwmon3", "sht3x\n", false),
        ] {
            let sub = dir.join(slot);
            std::fs::create_dir_all(&sub).unwrap();
            std::fs::write(sub.join("name"), name).unwrap();
            if has_temp {
                std::fs::write(sub.join("temp1_input"), "21350\n").unwrap();
            }
        }
        assert_eq!(
            find_hwmon_sensor(&dir),
            Some(dir.join("hwmon2").join("temp1_input"))
        );
        assert_eq!(find_hwmon_sensor(&dir.join("missing")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
