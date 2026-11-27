use std::time::Duration;

use anyhow::Context;
use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, Timelike};
use homeview_core::events::{EventBus, HomeEvent};
use homeview_core::weather::{
    build_simulated_weather, compute_dew_point_celsius, short_weekday_name,
    solar_progress_fraction, whole_degrees, DailyForecastItem, HourlyForecastItem, PressureTrend,
    SavedLocation, SolarEventKind, WeatherCondition, WeatherReport,
};
use homeview_i18n::{tr, trf};
use serde::Deserialize;
use tokio::sync::mpsc;

/// How long typing must pause before a city search is sent.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);
const REFRESH_INTERVAL: Duration = Duration::from_secs(600);
/// While the weather service cannot be reached it is tried again this often, so the forecast
/// appears soon after the network comes up.
const RETRY_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct WeatherServiceHandle {
    tx: mpsc::UnboundedSender<WeatherCmd>,
}

enum WeatherCmd {
    SelectCity(SavedLocation),
    /// A new list of cities in place of the old one, and the one to show (the first when
    /// None or not in the list). An empty list means the built-in cities.
    ReplaceCities {
        cities: Vec<SavedLocation>,
        active: Option<String>,
    },
    RemoveCity(String),
    SearchCity {
        query: String,
        language: String,
    },
    Refresh,
}

impl WeatherServiceHandle {
    /// Starts the background weather task.
    ///
    /// `saved` is the persisted city list (falls back to the presets when empty) and
    /// `active_city` the name of the city to show first.
    pub fn spawn(
        bus: EventBus,
        enable_network: bool,
        saved: Vec<SavedLocation>,
        active_city: Option<String>,
    ) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<WeatherCmd>();

        tokio::spawn(async move {
            let http = reqwest::Client::builder()
                .timeout(Duration::from_secs(6))
                .user_agent("Homeview/0.1")
                .build()
                .unwrap_or_else(|_| reqwest::Client::new());

            let mut saved = if saved.is_empty() {
                SavedLocation::default_presets()
            } else {
                saved
            };
            let mut active = active_city
                .and_then(|name| {
                    saved
                        .iter()
                        .find(|c| c.name.eq_ignore_ascii_case(&name))
                        .cloned()
                })
                .unwrap_or_else(|| saved[0].clone());

            let mut last_report = fetch_or_simulate(&http, &active, &saved, enable_network).await;
            bus.publish_event(HomeEvent::WeatherUpdated(Box::new(last_report.clone())));

            let mut last_fetch = tokio::time::Instant::now();
            let mut poll_interval = tokio::time::interval(RETRY_INTERVAL);
            poll_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            poll_interval.tick().await; // the first tick fires immediately

            let mut pending_search: Option<(String, String, tokio::time::Instant)> = None;

            loop {
                let search_deadline = pending_search.as_ref().map(|(_, _, at)| *at);
                let search_timer = async move {
                    match search_deadline {
                        Some(at) => tokio::time::sleep_until(at).await,
                        None => std::future::pending::<()>().await,
                    }
                };

                tokio::select! {
                    cmd = rx.recv() => {
                        let Some(cmd) = cmd else { break };
                        match cmd {
                            WeatherCmd::SelectCity(loc) => {
                                if !saved.iter().any(|s| s.name.eq_ignore_ascii_case(&loc.name)) {
                                    saved.push(loc.clone());
                                }
                                active = loc;
                                last_report =
                                    fetch_or_simulate(&http, &active, &saved, enable_network).await;
                                bus.publish_event(HomeEvent::WeatherUpdated(Box::new(
                                    last_report.clone(),
                                )));
                            }
                            WeatherCmd::ReplaceCities { cities, active: wanted } => {
                                saved = if cities.is_empty() {
                                    SavedLocation::default_presets()
                                } else {
                                    cities
                                };
                                active = wanted
                                    .and_then(|name| {
                                        saved
                                            .iter()
                                            .find(|c| c.name.eq_ignore_ascii_case(&name))
                                            .cloned()
                                    })
                                    .unwrap_or_else(|| saved[0].clone());
                                last_report =
                                    fetch_or_simulate(&http, &active, &saved, enable_network).await;
                                last_fetch = tokio::time::Instant::now();
                                bus.publish_event(HomeEvent::WeatherUpdated(Box::new(
                                    last_report.clone(),
                                )));
                            }
                            WeatherCmd::RemoveCity(name) => {
                                let is_active = active.name.eq_ignore_ascii_case(&name);
                                if !is_active && saved.len() > 1 {
                                    saved.retain(|c| !c.name.eq_ignore_ascii_case(&name));
                                    last_report.saved_locations = saved.clone();
                                    bus.publish_event(HomeEvent::WeatherUpdated(Box::new(
                                        last_report.clone(),
                                    )));
                                }
                            }
                            WeatherCmd::SearchCity { query, language } => {
                                let q = query.trim().to_string();
                                if q.chars().count() < 2 {
                                    pending_search = None;
                                    bus.publish_event(HomeEvent::WeatherSearchResults {
                                        query: q,
                                        results: Vec::new(),
                                    });
                                } else {
                                    let at = tokio::time::Instant::now() + SEARCH_DEBOUNCE;
                                    pending_search = Some((q, language, at));
                                }
                            }
                            WeatherCmd::Refresh => {
                                last_report =
                                    fetch_or_simulate(&http, &active, &saved, enable_network).await;
                                bus.publish_event(HomeEvent::WeatherUpdated(Box::new(
                                    last_report.clone(),
                                )));
                            }
                        }
                    }
                    _ = search_timer => {
                        if let Some((q, language, _)) = pending_search.take() {
                            let results = if enable_network {
                                match search_open_meteo_cities(&http, &q, &language).await {
                                    Ok(list) if !list.is_empty() => list,
                                    _ => filter_saved_cities(&saved, &q),
                                }
                            } else {
                                filter_saved_cities(&saved, &q)
                            };
                            bus.publish_event(HomeEvent::WeatherSearchResults { query: q, results });
                        }
                    }
                    _ = poll_interval.tick() => {
                        let unreachable = enable_network && !last_report.live_from_network;
                        if !unreachable && last_fetch.elapsed() < REFRESH_INTERVAL {
                            continue;
                        }
                        last_fetch = tokio::time::Instant::now();
                        last_report =
                            fetch_or_simulate(&http, &active, &saved, enable_network).await;
                        bus.publish_event(HomeEvent::WeatherUpdated(Box::new(last_report.clone())));
                    }
                }
            }
        });

        Self { tx }
    }

    pub fn select_city(&self, loc: SavedLocation) {
        let _ = self.tx.send(WeatherCmd::SelectCity(loc));
    }

    /// Puts `cities` in place of the whole list (an empty list means the built-in cities),
    /// shows `active_city` (or the first), fetches its weather and reports. Commands are taken
    /// in order, so every report after this one lists only these cities.
    pub fn replace_cities(&self, cities: Vec<SavedLocation>, active_city: Option<String>) {
        let _ = self.tx.send(WeatherCmd::ReplaceCities {
            cities,
            active: active_city,
        });
    }

    pub fn remove_city(&self, name: String) {
        let _ = self.tx.send(WeatherCmd::RemoveCity(name));
    }

    /// Searches for places matching `query`, with names in `language` (a code such as "en").
    pub fn search_city(&self, query: String, language: &str) {
        let _ = self.tx.send(WeatherCmd::SearchCity {
            query,
            language: language.to_string(),
        });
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
                    "Fetched Open-Meteo forecast for {} ({:.1}°C, {:?})",
                    active.name,
                    report.current_temp_c,
                    report.condition
                );
                return report;
            }
            Err(err) => {
                tracing::warn!(
                    "Open-Meteo fetch failed for {} ({err:#}); showing the offline forecast",
                    active.name
                );
            }
        }
    }
    build_simulated_weather(active, saved)
}

fn filter_saved_cities(saved: &[SavedLocation], q: &str) -> Vec<SavedLocation> {
    let ql = q.to_lowercase();
    saved
        .iter()
        .filter(|c| {
            c.name.to_lowercase().contains(&ql) || c.region_or_country.to_lowercase().contains(&ql)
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
        "https://api.open-meteo.com/v1/forecast?latitude={:.4}&longitude={:.4}\
         &current=temperature_2m,relative_humidity_2m,apparent_temperature,is_day,precipitation,\
         weather_code,pressure_msl,wind_speed_10m,wind_direction_10m,wind_gusts_10m\
         &hourly=temperature_2m,precipitation_probability,weather_code,visibility,uv_index,is_day,\
         pressure_msl\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset,uv_index_max,\
         precipitation_sum,precipitation_probability_max\
         &forecast_days=10&timezone=auto",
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

/// Makes typed text safe to put in a web address: letters and digits stay, spaces become
/// `+`, everything else (accents included) is written as `%` and its byte value.
fn percent_encode_query(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => (b as char).to_string(),
            b' ' => "+".to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The place-search address. `language` (a code such as "nl") decides the language the
/// city and country names come back in; an empty one falls back to English.
fn city_search_url(query: &str, language: &str) -> String {
    let encoded_query = percent_encode_query(query);
    let lang = if language.trim().is_empty() {
        "en"
    } else {
        language.trim()
    };
    let encoded_lang = percent_encode_query(lang);
    format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={encoded_query}&count=5&language={encoded_lang}&format=json"
    )
}

/// Asks Open-Meteo for up to five places matching `query`, named in `language`.
pub async fn search_open_meteo_cities(
    http: &reqwest::Client,
    query: &str,
    language: &str,
) -> anyhow::Result<Vec<SavedLocation>> {
    let url = city_search_url(query, language);

    let raw = http
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;

    parse_open_meteo_city_search(&raw)
}

/// Reads Open-Meteo's place-search answer, keeping each place's time zone and country code
/// so a city chosen during setup can also set the clock and the units.
pub fn parse_open_meteo_city_search(raw: &str) -> anyhow::Result<Vec<SavedLocation>> {
    let resp: GeoSearchResponse =
        serde_json::from_str(raw).context("invalid Open-Meteo city search JSON")?;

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
                time_zone: item.timezone.filter(|s| !s.trim().is_empty()),
                country_code: item.country_code.filter(|s| !s.trim().is_empty()),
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
    country_code: Option<String>,
    timezone: Option<String>,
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
    pressure_msl: f32,
    wind_speed_10m: f32,
    wind_direction_10m: f32,
    #[serde(default)]
    wind_gusts_10m: f32,
}

#[derive(Debug, Deserialize)]
struct OpenMeteoHourly {
    time: Vec<String>,
    temperature_2m: Vec<f32>,
    #[serde(default)]
    precipitation_probability: Vec<Option<f32>>,
    weather_code: Vec<u16>,
    #[serde(default)]
    visibility: Vec<Option<f32>>,
    #[serde(default)]
    uv_index: Vec<Option<f32>>,
    #[serde(default)]
    is_day: Vec<u8>,
    #[serde(default)]
    pressure_msl: Vec<Option<f32>>,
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
    precipitation_probability_max: Vec<Option<f32>>,
}

fn percent(value: Option<f32>) -> u8 {
    value.unwrap_or(0.0).round().clamp(0.0, 100.0) as u8
}

pub fn parse_open_meteo_json(
    raw: &str,
    location: &SavedLocation,
    saved_locations: &[SavedLocation],
) -> anyhow::Result<WeatherReport> {
    let data: OpenMeteoPayload =
        serde_json::from_str(raw).context("invalid Open-Meteo forecast JSON")?;

    let cur = &data.current;
    let now_iso = cur.time.as_str();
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

    // Sunrise and sunset for the next few days, in time order. ISO timestamps sort as text.
    let mut solar_events: Vec<(&str, SolarEventKind)> = Vec::new();
    for iso in data.daily.sunrise.iter().take(3) {
        solar_events.push((iso.as_str(), SolarEventKind::Sunrise));
    }
    for iso in data.daily.sunset.iter().take(3) {
        solar_events.push((iso.as_str(), SolarEventKind::Sunset));
    }
    solar_events.sort_by(|a, b| a.0.cmp(b.0));
    let upcoming: Vec<(&str, SolarEventKind)> = solar_events
        .iter()
        .copied()
        .filter(|(iso, _)| *iso > now_iso)
        .collect();

    let next_of = |kind: SolarEventKind, fallback: &str| -> String {
        upcoming
            .iter()
            .find(|(_, k)| *k == kind)
            .and_then(|(iso, _)| extract_hhmm(iso))
            .unwrap_or_else(|| fallback.to_string())
    };
    let sunrise_hhmm = next_of(SolarEventKind::Sunrise, "07:45");
    let sunset_hhmm = next_of(SolarEventKind::Sunset, "17:15");
    let next_solar_is_sunset = upcoming
        .first()
        .map(|(_, kind)| *kind == SolarEventKind::Sunset)
        .unwrap_or(is_day);

    let cur_hour_prefix = now_iso.get(0..13).unwrap_or("");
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

    // Barometer trend: sea-level pressure now against three hours ago.
    let pressure_trend = start_idx
        .checked_sub(3)
        .and_then(|idx| data.hourly.pressure_msl.get(idx).copied().flatten())
        .map(|past| PressureTrend::from_delta_hpa(cur.pressure_msl - past))
        .unwrap_or(PressureTrend::Steady);

    const HOURLY_SLOTS: usize = 14;
    let mut hourly = Vec::with_capacity(HOURLY_SLOTS);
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
        let slot_condition = WeatherCondition::from_wmo_code(slot_code);

        hourly.push(HourlyForecastItem {
            label: if offset == 0 {
                tr("Now").to_string()
            } else {
                format!("{:02}", extract_hour(time_str))
            },
            solar_event: None,
            temp_c: if offset == 0 {
                cur.temperature_2m
            } else {
                slot_temp
            },
            precip_prob_pct: percent(
                data.hourly
                    .precipitation_probability
                    .get(idx)
                    .copied()
                    .flatten(),
            ),
            condition: if offset == 0 {
                condition
            } else {
                slot_condition
            },
            is_day: if offset == 0 { is_day } else { slot_day },
        });

        // A sunrise or sunset that falls inside this hour gets its own slot, as in Apple Weather.
        let hour_prefix = time_str.get(0..13).unwrap_or("");
        for (iso, kind) in &upcoming {
            if hourly.len() < HOURLY_SLOTS && iso.starts_with(hour_prefix) {
                hourly.push(HourlyForecastItem {
                    label: extract_hhmm(iso).unwrap_or_default(),
                    solar_event: Some(*kind),
                    temp_c: slot_temp,
                    precip_prob_pct: 0,
                    condition: slot_condition,
                    is_day: *kind == SolarEventKind::Sunrise,
                });
            }
        }
    }

    let mut daily_10 = Vec::with_capacity(10);
    for i in 0..data.daily.time.len().min(10) {
        let day_label = if i == 0 {
            tr("Today").to_string()
        } else if let Ok(d) = NaiveDate::parse_from_str(&data.daily.time[i], "%Y-%m-%d") {
            short_weekday_name(d.weekday()).to_string()
        } else {
            trf!("Day {day}", day = i + 1)
        };

        daily_10.push(DailyForecastItem {
            day_label,
            condition: WeatherCondition::from_wmo_code(
                data.daily.weather_code.get(i).copied().unwrap_or(2),
            ),
            precip_prob_pct: percent(
                data.daily
                    .precipitation_probability_max
                    .get(i)
                    .copied()
                    .flatten(),
            ),
            low_c: data
                .daily
                .temperature_2m_min
                .get(i)
                .copied()
                .unwrap_or(low_c),
            high_c: data
                .daily
                .temperature_2m_max
                .get(i)
                .copied()
                .unwrap_or(high_c),
        });
    }

    let minutes_of = |iso: &str| -> Option<f32> {
        let dt = NaiveDateTime::parse_from_str(iso, "%Y-%m-%dT%H:%M").ok()?;
        Some((dt.hour() * 60 + dt.minute()) as f32)
    };
    let solar_progress = match (
        minutes_of(now_iso),
        data.daily.sunrise.first().and_then(|s| minutes_of(s)),
        data.daily.sunset.first().and_then(|s| minutes_of(s)),
    ) {
        (Some(now), Some(rise), Some(set)) => solar_progress_fraction(now, rise, set),
        _ if is_day => 0.55,
        _ => 0.88,
    };

    let gusts = cur.wind_gusts_10m.max(cur.wind_speed_10m);
    let summary_line = trf!(
        "{condition} now. High of {high}° and low of {low}° today, with gusts up to {gusts} km/h.",
        condition = condition.label(is_day),
        high = whole_degrees(high_c),
        low = whole_degrees(low_c),
        gusts = format!("{gusts:.0}"),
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
        wind_gusts_kph: gusts,
        wind_direction_deg: (cur.wind_direction_10m.round().rem_euclid(360.0)) as u16,
        humidity_pct,
        dew_point_c,
        pressure_hpa: cur.pressure_msl,
        pressure_trend,
        visibility_km,
        precip_last_24h_mm: precip_today,
        sunrise_hhmm,
        sunset_hhmm,
        next_solar_is_sunset,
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
    iso.split_once('T')
        .and_then(|(_, t)| t.get(0..2))
        .and_then(|h| h.parse::<u32>().ok())
        .unwrap_or(12)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Waits for the next weather report on `events`.
    async fn next_report(
        events: &mut tokio::sync::broadcast::Receiver<HomeEvent>,
    ) -> homeview_core::weather::WeatherReport {
        loop {
            let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
                .await
                .expect("a report within five seconds")
                .expect("the bus is open");
            if let HomeEvent::WeatherUpdated(report) = event {
                return *report;
            }
        }
    }

    fn names(report: &homeview_core::weather::WeatherReport) -> Vec<String> {
        report
            .saved_locations
            .iter()
            .map(|city| city.name.clone())
            .collect()
    }

    #[tokio::test]
    async fn after_replacing_the_cities_the_next_report_lists_only_the_new_ones() {
        let (bus, _commands) = EventBus::new();
        let mut events = bus.subscribe();
        let service = WeatherServiceHandle::spawn(bus, false, Vec::new(), None);
        let first = next_report(&mut events).await;
        assert!(names(&first).len() > 1, "starts with the built-in cities");

        let cupertino = SavedLocation::default_presets()
            .into_iter()
            .find(|city| city.name == "Cupertino")
            .expect("a built-in city");
        service.replace_cities(vec![cupertino], None);
        let replaced = next_report(&mut events).await;
        assert_eq!(names(&replaced), vec!["Cupertino".to_string()]);
        assert_eq!(replaced.location.name, "Cupertino");

        // An empty list brings the built-in cities back, showing the one asked for.
        service.replace_cities(Vec::new(), Some("London".into()));
        let back = next_report(&mut events).await;
        assert_eq!(names(&back), names(&first));
        assert_eq!(back.location.name, "London");
    }
    #[test]
    fn city_search_parses_time_zone_and_country_code_from_realistic_answer() {
        let raw = r#"{
            "results": [
                {
                    "id": 2759794,
                    "name": "Amsterdam",
                    "latitude": 52.37403,
                    "longitude": 4.88969,
                    "elevation": 14.0,
                    "feature_code": "PPLC",
                    "country_code": "NL",
                    "admin1_id": 2749879,
                    "timezone": "Europe/Amsterdam",
                    "population": 741636,
                    "country_id": 2750405,
                    "country": "Netherlands",
                    "admin1": "North Holland"
                },
                {
                    "id": 5107152,
                    "name": "Amsterdam",
                    "latitude": 42.93869,
                    "longitude": -74.18819,
                    "country_code": "US",
                    "timezone": "America/New_York",
                    "country": "United States",
                    "admin1": "New York"
                },
                {
                    "id": 9999999,
                    "name": "Remote Island",
                    "latitude": 1.0,
                    "longitude": 2.0
                }
            ],
            "generationtime_ms": 0.42
        }"#;

        let cities = parse_open_meteo_city_search(raw).expect("parse city search JSON");
        assert_eq!(cities.len(), 3);

        assert_eq!(cities[0].name, "Amsterdam");
        assert_eq!(cities[0].region_or_country, "North Holland, Netherlands");
        assert!((cities[0].latitude - 52.37403).abs() < 1e-5);
        assert!((cities[0].longitude - 4.88969).abs() < 1e-5);
        assert!(!cities[0].is_current_location);
        assert_eq!(cities[0].time_zone.as_deref(), Some("Europe/Amsterdam"));
        assert_eq!(cities[0].country_code.as_deref(), Some("NL"));

        assert_eq!(cities[1].region_or_country, "New York, United States");
        assert_eq!(cities[1].time_zone.as_deref(), Some("America/New_York"));
        assert_eq!(cities[1].country_code.as_deref(), Some("US"));

        assert_eq!(cities[2].name, "Remote Island");
        assert_eq!(cities[2].region_or_country, "");
        assert_eq!(cities[2].time_zone, None);
        assert_eq!(cities[2].country_code, None);

        // Open-Meteo omits the results key altogether when nothing matches.
        let empty = parse_open_meteo_city_search(r#"{"generationtime_ms": 0.2}"#)
            .expect("parse empty search JSON");
        assert!(empty.is_empty());
    }

    #[test]
    fn city_search_url_passes_the_requested_language() {
        assert_eq!(
            city_search_url("Den Haag", "nl"),
            "https://geocoding-api.open-meteo.com/v1/search?name=Den+Haag&count=5&language=nl&format=json"
        );
        assert_eq!(
            city_search_url("Amsterdam", ""),
            "https://geocoding-api.open-meteo.com/v1/search?name=Amsterdam&count=5&language=en&format=json"
        );
    }
}
