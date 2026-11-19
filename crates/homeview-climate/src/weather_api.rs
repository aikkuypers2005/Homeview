use std::time::Duration;

use anyhow::Context;
use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, Timelike};
use homeview_core::events::{EventBus, HomeEvent};
use homeview_core::weather::{
    build_simulated_weather, compute_dew_point_celsius, short_weekday_name, DailyForecastItem,
    HourlyForecastItem, SavedLocation, SolarEventKind, WeatherCondition, WeatherReport,
};
use serde::Deserialize;
use tokio::sync::mpsc;

#[derive(Clone)]
pub struct WeatherServiceHandle {
    tx: mpsc::UnboundedSender<WeatherCmd>,
}

enum WeatherCmd {
    SelectCity(SavedLocation),
    SearchCity(String),
    Refresh,
}

impl WeatherServiceHandle {
    pub fn spawn(bus: EventBus, enable_network: bool) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<WeatherCmd>();

        tokio::spawn(async move {
            let http = reqwest::Client::builder()
                .timeout(Duration::from_secs(6))
                .user_agent("Homeview-AppleWeather/1.0")
                .build()
                .unwrap_or_else(|_| reqwest::Client::new());

            let mut saved = SavedLocation::default_presets();
            let mut active = saved[0].clone();

            // Initial fetch on startup (live Open-Meteo if online, else simulated fallback)
            let initial = fetch_or_simulate(&http, &active, &saved, enable_network).await;
            bus.publish_event(HomeEvent::WeatherUpdated(Box::new(initial)));

            let mut poll_interval = tokio::time::interval(Duration::from_secs(600));
            // Consume immediate first tick
            poll_interval.tick().await;

            loop {
                tokio::select! {
                    Some(cmd) = rx.recv() => {
                        match cmd {
                            WeatherCmd::SelectCity(loc) => {
                                if !saved.iter().any(|s| s.name.eq_ignore_ascii_case(&loc.name)) {
                                    saved.push(loc.clone());
                                }
                                active = loc;
                                let report = fetch_or_simulate(&http, &active, &saved, enable_network).await;
                                bus.publish_event(HomeEvent::WeatherUpdated(Box::new(report)));
                            }
                            WeatherCmd::SearchCity(query) => {
                                let q = query.trim().to_string();
                                if q.len() < 2 {
                                    bus.publish_event(HomeEvent::WeatherSearchResults(Vec::new()));
                                } else {
                                    let results = if enable_network {
                                        match search_open_meteo_cities(&http, &q).await {
                                            Ok(list) if !list.is_empty() => list,
                                            _ => filter_preset_cities(&saved, &q),
                                        }
                                    } else {
                                        filter_preset_cities(&saved, &q)
                                    };
                                    bus.publish_event(HomeEvent::WeatherSearchResults(results));
                                }
                            }
                            WeatherCmd::Refresh => {
                                let report = fetch_or_simulate(&http, &active, &saved, enable_network).await;
                                bus.publish_event(HomeEvent::WeatherUpdated(Box::new(report)));
                            }
                        }
                    }
                    _ = poll_interval.tick() => {
                        let report = fetch_or_simulate(&http, &active, &saved, enable_network).await;
                        bus.publish_event(HomeEvent::WeatherUpdated(Box::new(report)));
                    }
                }
            }
        });

        Self { tx }
    }

    pub fn select_city(&self, loc: SavedLocation) {
        let _ = self.tx.send(WeatherCmd::SelectCity(loc));
    }

    pub fn search_city(&self, query: String) {
        let _ = self.tx.send(WeatherCmd::SearchCity(query));
    }

    pub fn refresh(&self) {
        let _ = self.tx.send(WeatherCmd::Refresh);
    }
}

async fn fetch_or_simulate(
    http: &reqwest::Client,
    active: &SavedLocation,
    saved: &[SavedLocation],
    enable_network: bool,
) -> WeatherReport {
    if enable_network {
        match fetch_open_meteo_report(http, active, saved).await {
            Ok(report) => {
                tracing::info!(
                    "Fetched live Open-Meteo Apple Weather forecast for {} ({:.1}°C, {:?})",
                    active.name,
                    report.current_temp_c,
                    report.condition
                );
                return report;
            }
            Err(err) => {
                tracing::debug!(
                    "Open-Meteo live fetch unavailable for {} ({err:#}); using offline forecast",
                    active.name
                );
            }
        }
    }
    build_simulated_weather(active, saved)
}

fn filter_preset_cities(saved: &[SavedLocation], q: &str) -> Vec<SavedLocation> {
    let ql = q.to_ascii_lowercase();
    saved
        .iter()
        .filter(|c| {
            c.name.to_ascii_lowercase().contains(&ql)
                || c.region_or_country.to_ascii_lowercase().contains(&ql)
        })
        .cloned()
        .collect()
}

pub async fn fetch_open_meteo_report(
    http: &reqwest::Client,
    location: &SavedLocation,
    saved_locations: &[SavedLocation],
) -> anyhow::Result<WeatherReport> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.4}&longitude={:.4}&current=temperature_2m,relative_humidity_2m,apparent_temperature,is_day,precipitation,weather_code,surface_pressure,wind_speed_10m,wind_direction_10m,wind_gusts_10m&hourly=temperature_2m,precipitation_probability,weather_code,visibility,uv_index,is_day&daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset,uv_index_max,precipitation_sum,precipitation_probability_max&forecast_days=10&timezone=auto",
        location.latitude, location.longitude
    );

    let raw = http
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;

    parse_open_meteo_json(&raw, location, saved_locations)
}

pub async fn search_open_meteo_cities(
    http: &reqwest::Client,
    query: &str,
) -> anyhow::Result<Vec<SavedLocation>> {
    let encoded: String = query
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => (b as char).to_string(),
            b' ' => "+".to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();

    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={encoded}&count=5&language=en&format=json"
    );

    let resp = http
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json::<GeoSearchResponse>()
        .await?;

    let list = resp
        .results
        .unwrap_or_default()
        .into_iter()
        .map(|item| {
            let region = match (item.admin1, item.country) {
                (Some(a), Some(c)) if !a.is_empty() => format!("{a}, {c}"),
                (_, Some(c)) => c,
                (Some(a), None) => a,
                _ => String::new(),
            };
            SavedLocation {
                name: item.name,
                region_or_country: region,
                latitude: item.latitude,
                longitude: item.longitude,
                is_current_location: false,
            }
        })
        .collect();

    Ok(list)
}

#[derive(Debug, Deserialize)]
struct GeoSearchResponse {
    results: Option<Vec<GeoCityItem>>,
}

#[derive(Debug, Deserialize)]
struct GeoCityItem {
    name: String,
    latitude: f64,
    longitude: f64,
    country: Option<String>,
    admin1: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenMeteoPayload {
    current: OpenMeteoCurrent,
    hourly: OpenMeteoHourly,
    daily: OpenMeteoDaily,
}

#[derive(Debug, Deserialize)]
struct OpenMeteoCurrent {
    time: String,
    temperature_2m: f32,
    relative_humidity_2m: f32,
    apparent_temperature: f32,
    is_day: u8,
    #[serde(default)]
    precipitation: f32,
    weather_code: u16,
    surface_pressure: f32,
    wind_speed_10m: f32,
    wind_direction_10m: u16,
    #[serde(default)]
    wind_gusts_10m: f32,
}

#[derive(Debug, Deserialize)]
struct OpenMeteoHourly {
    time: Vec<String>,
    temperature_2m: Vec<f32>,
    #[serde(default)]
    precipitation_probability: Vec<Option<u8>>,
    weather_code: Vec<u16>,
    #[serde(default)]
    visibility: Vec<Option<f32>>,
    #[serde(default)]
    uv_index: Vec<Option<f32>>,
    #[serde(default)]
    is_day: Vec<u8>,
}

#[derive(Debug, Deserialize)]
struct OpenMeteoDaily {
    time: Vec<String>,
    weather_code: Vec<u16>,
    temperature_2m_max: Vec<f32>,
    temperature_2m_min: Vec<f32>,
    sunrise: Vec<String>,
    sunset: Vec<String>,
    #[serde(default)]
    uv_index_max: Vec<Option<f32>>,
    #[serde(default)]
    precipitation_sum: Vec<Option<f32>>,
    #[serde(default)]
    precipitation_probability_max: Vec<Option<u8>>,
}

pub fn parse_open_meteo_json(
    raw: &str,
    location: &SavedLocation,
    saved_locations: &[SavedLocation],
) -> anyhow::Result<WeatherReport> {
    let data: OpenMeteoPayload =
        serde_json::from_str(raw).context("invalid Open-Meteo forecast JSON")?;

    let cur = &data.current;
    let condition = WeatherCondition::from_wmo_code(cur.weather_code);
    let is_day = cur.is_day == 1;
    let humidity_pct = cur.relative_humidity_2m.round().clamp(1.0, 100.0) as u8;
    let dew_point_c = compute_dew_point_celsius(cur.temperature_2m, humidity_pct as f32);

    let high_c = data
        .daily
        .temperature_2m_max
        .first()
        .copied()
        .unwrap_or(cur.temperature_2m + 2.0);
    let low_c = data
        .daily
        .temperature_2m_min
        .first()
        .copied()
        .unwrap_or(cur.temperature_2m - 3.0);

    let sunrise_raw = data.daily.sunrise.first().cloned().unwrap_or_default();
    let sunset_raw = data.daily.sunset.first().cloned().unwrap_or_default();
    let sunrise_hhmm = extract_hhmm(&sunrise_raw).unwrap_or_else(|| "07:45".into());
    let sunset_hhmm = extract_hhmm(&sunset_raw).unwrap_or_else(|| "17:15".into());

    let cur_hour_prefix = cur.time.get(0..13).unwrap_or("");
    let start_idx = data
        .hourly
        .time
        .iter()
        .position(|t| t.starts_with(cur_hour_prefix))
        .unwrap_or(0);

    let uv_now = data
        .hourly
        .uv_index
        .get(start_idx)
        .and_then(|v| *v)
        .unwrap_or(if is_day { 2.0 } else { 0.0 });
    let uv_max_today = data
        .daily
        .uv_index_max
        .first()
        .and_then(|v| *v)
        .unwrap_or(uv_now.max(2.0));

    let visibility_m = data
        .hourly
        .visibility
        .get(start_idx)
        .and_then(|v| *v)
        .unwrap_or(16_000.0);
    let visibility_km = (visibility_m / 1000.0).clamp(0.2, 35.0);

    let precip_today = data
        .daily
        .precipitation_sum
        .first()
        .and_then(|v| *v)
        .unwrap_or(cur.precipitation);

    let sunrise_hour: Option<u32> = sunrise_hhmm
        .split(':')
        .next()
        .and_then(|h| h.parse::<u32>().ok());
    let sunset_hour: Option<u32> = sunset_hhmm
        .split(':')
        .next()
        .and_then(|h| h.parse::<u32>().ok());

    let mut hourly = Vec::with_capacity(14);
    for offset in 0..13usize {
        let idx = start_idx + offset;
        let Some(time_str) = data.hourly.time.get(idx) else {
            break;
        };
        let slot_temp = data
            .hourly
            .temperature_2m
            .get(idx)
            .copied()
            .unwrap_or(cur.temperature_2m);
        let slot_prob = data
            .hourly
            .precipitation_probability
            .get(idx)
            .and_then(|v| *v)
            .unwrap_or(0);
        let slot_code = data
            .hourly
            .weather_code
            .get(idx)
            .copied()
            .unwrap_or(cur.weather_code);
        let slot_day = data
            .hourly
            .is_day
            .get(idx)
            .map(|&d| d == 1)
            .unwrap_or(is_day);

        let hour_num = extract_hour(time_str);
        let label = if offset == 0 {
            "Now".to_string()
        } else {
            format!("{hour_num:02}")
        };

        hourly.push(HourlyForecastItem {
            label,
            solar_event: None,
            temp_c: slot_temp,
            precip_prob_pct: slot_prob,
            condition: WeatherCondition::from_wmo_code(slot_code),
            is_day: slot_day,
        });

        // Insert Apple Weather inline Sunrise / Sunset milestone right after its matching hour
        if Some(hour_num) == sunset_hour && hourly.len() < 14 {
            hourly.push(HourlyForecastItem {
                label: sunset_hhmm.clone(),
                solar_event: Some(SolarEventKind::Sunset),
                temp_c: slot_temp,
                precip_prob_pct: 0,
                condition: WeatherCondition::from_wmo_code(slot_code),
                is_day: false,
            });
        } else if Some(hour_num) == sunrise_hour && offset > 0 && hourly.len() < 14 {
            hourly.push(HourlyForecastItem {
                label: sunrise_hhmm.clone(),
                solar_event: Some(SolarEventKind::Sunrise),
                temp_c: slot_temp,
                precip_prob_pct: 0,
                condition: WeatherCondition::from_wmo_code(slot_code),
                is_day: true,
            });
        }
    }

    let mut daily_10 = Vec::with_capacity(10);
    for i in 0..data.daily.time.len().min(10) {
        let day_label = if i == 0 {
            "Today".to_string()
        } else if let Ok(d) = NaiveDate::parse_from_str(&data.daily.time[i], "%Y-%m-%d") {
            short_weekday_name(d.weekday()).to_string()
        } else {
            format!("Day {}", i + 1)
        };

        let code = data.daily.weather_code.get(i).copied().unwrap_or(2);
        let prob = data
            .daily
            .precipitation_probability_max
            .get(i)
            .and_then(|v| *v)
            .unwrap_or(0);
        let lo = data
            .daily
            .temperature_2m_min
            .get(i)
            .copied()
            .unwrap_or(low_c);
        let hi = data
            .daily
            .temperature_2m_max
            .get(i)
            .copied()
            .unwrap_or(high_c);

        daily_10.push(DailyForecastItem {
            day_label,
            condition: WeatherCondition::from_wmo_code(code),
            precip_prob_pct: prob,
            low_c: lo,
            high_c: hi,
        });
    }

    let solar_progress = compute_solar_progress(&cur.time, &sunrise_raw, &sunset_raw, is_day);
    let summary_line = format!(
        "{} currently. High of {:.0}° and low of {:.0}° today, with wind gusts up to {:.0} km/h.",
        condition.label(is_day),
        high_c,
        low_c,
        cur.wind_gusts_10m.max(cur.wind_speed_10m)
    );

    let saved = if saved_locations.is_empty() {
        SavedLocation::default_presets()
    } else {
        saved_locations.to_vec()
    };

    Ok(WeatherReport {
        location: location.clone(),
        saved_locations: saved,
        condition,
        is_day,
        current_temp_c: cur.temperature_2m,
        feels_like_c: cur.apparent_temperature,
        high_c,
        low_c,
        summary_line,
        hourly,
        daily_10,
        uv_index: uv_now,
        uv_max_today,
        wind_kph: cur.wind_speed_10m,
        wind_gusts_kph: cur.wind_gusts_10m.max(cur.wind_speed_10m),
        wind_direction_deg: cur.wind_direction_10m % 360,
        humidity_pct,
        dew_point_c,
        pressure_hpa: cur.surface_pressure,
        pressure_rising: cur.surface_pressure >= 1014.0,
        visibility_km,
        precip_last_24h_mm: precip_today,
        sunrise_hhmm,
        sunset_hhmm,
        next_solar_is_sunset: is_day,
        solar_progress,
        live_from_network: true,
        updated_at: Local::now().format("%H:%M").to_string(),
    })
}

fn extract_hhmm(iso: &str) -> Option<String> {
    let (_, time_part) = iso.split_once('T')?;
    Some(time_part.get(0..5)?.to_string())
}

fn extract_hour(iso: &str) -> u32 {
    if let Ok(dt) = NaiveDateTime::parse_from_str(iso, "%Y-%m-%dT%H:%M") {
        return dt.hour();
    }
    iso.split_once('T')
        .and_then(|(_, t)| t.get(0..2))
        .and_then(|h| h.parse::<u32>().ok())
        .unwrap_or(12)
}

fn compute_solar_progress(cur_iso: &str, rise_iso: &str, set_iso: &str, is_day: bool) -> f32 {
    let parse_mins = |s: &str| -> Option<f32> {
        let dt = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok()?;
        Some(dt.hour() as f32 * 60.0 + dt.minute() as f32)
    };
    if let (Some(c), Some(r), Some(s)) = (
        parse_mins(cur_iso),
        parse_mins(rise_iso),
        parse_mins(set_iso),
    ) {
        if s > r && c >= r && c <= s {
            // Map sunrise..sunset into 0.20..0.80 of the full 24h cosine wave
            return 0.20 + ((c - r) / (s - r)) * 0.60;
        } else if c < r {
            return (c / r.max(1.0)) * 0.18;
        } else {
            return 0.82 + ((c - s) / (1440.0 - s).max(1.0)).clamp(0.0, 1.0) * 0.16;
        }
    }
    if is_day {
        0.55
    } else {
        0.88
    }
}
