use chrono::{Datelike, Local, NaiveDateTime, Timelike, Weekday};
use homeview_i18n::{tr, trf};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WeatherCondition {
    Clear,
    PartlyCloudy,
    Cloudy,
    Fog,
    Drizzle,
    Rain,
    HeavyRain,
    Snow,
    Thunderstorm,
}

impl WeatherCondition {
    pub fn from_wmo_code(code: u16) -> Self {
        match code {
            0 => Self::Clear,
            1 | 2 => Self::PartlyCloudy,
            3 => Self::Cloudy,
            45 | 48 => Self::Fog,
            51..=57 => Self::Drizzle,
            61 | 63 | 66 | 80 | 81 => Self::Rain,
            65 | 67 | 82 => Self::HeavyRain,
            71..=77 | 85 | 86 => Self::Snow,
            95..=99 => Self::Thunderstorm,
            _ => Self::PartlyCloudy,
        }
    }

    pub fn label(self, is_day: bool) -> &'static str {
        match self {
            Self::Clear => {
                if is_day {
                    tr("Sunny")
                } else {
                    tr("Clear")
                }
            }
            Self::PartlyCloudy => tr("Partly Cloudy"),
            Self::Cloudy => tr("Cloudy"),
            Self::Fog => tr("Foggy"),
            Self::Drizzle => tr("Light Drizzle"),
            Self::Rain => tr("Rain"),
            Self::HeavyRain => tr("Heavy Rain"),
            Self::Snow => tr("Snow"),
            Self::Thunderstorm => tr("Thunderstorms"),
        }
    }

    pub fn cloud_cover(self) -> f32 {
        match self {
            Self::Clear => 0.08,
            Self::PartlyCloudy => 0.48,
            Self::Cloudy => 0.88,
            Self::Fog => 0.92,
            Self::Drizzle => 0.82,
            Self::Rain => 0.92,
            Self::HeavyRain => 0.98,
            Self::Snow => 0.90,
            Self::Thunderstorm => 1.0,
        }
    }

    pub fn precip_intensity(self) -> f32 {
        match self {
            Self::Drizzle => 0.35,
            Self::Rain => 0.72,
            Self::HeavyRain => 1.0,
            Self::Thunderstorm => 0.95,
            Self::Snow => 0.55,
            _ => 0.0,
        }
    }

    pub fn is_stormy(self) -> bool {
        matches!(self, Self::Thunderstorm)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SolarEventKind {
    Sunrise,
    Sunset,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedLocation {
    pub name: String,
    pub region_or_country: String,
    pub latitude: f64,
    pub longitude: f64,
    pub is_current_location: bool,
    /// The place's time zone as Open-Meteo names it ("Europe/Amsterdam"). Cities saved
    /// before this was kept have none.
    #[serde(default)]
    pub time_zone: Option<String>,
    /// The two-letter country code ("NL"), for choosing units and clock format. Cities saved
    /// before this was kept have none.
    #[serde(default)]
    pub country_code: Option<String>,
}

impl SavedLocation {
    pub fn default_amsterdam() -> Self {
        Self {
            name: "Amsterdam".into(),
            region_or_country: tr("Netherlands").into(),
            latitude: 52.3676,
            longitude: 4.9041,
            is_current_location: true,
            time_zone: Some("Europe/Amsterdam".into()),
            country_code: Some("NL".into()),
        }
    }

    pub fn default_presets() -> Vec<Self> {
        vec![
            Self::default_amsterdam(),
            Self {
                name: "Rotterdam".into(),
                region_or_country: tr("Netherlands").into(),
                latitude: 51.9244,
                longitude: 4.4777,
                is_current_location: false,
                time_zone: Some("Europe/Amsterdam".into()),
                country_code: Some("NL".into()),
            },
            Self {
                name: "Cupertino".into(),
                region_or_country: tr("United States").into(),
                latitude: 37.3230,
                longitude: -122.0322,
                is_current_location: false,
                time_zone: Some("America/Los_Angeles".into()),
                country_code: Some("US".into()),
            },
            Self {
                name: "London".into(),
                region_or_country: tr("United Kingdom").into(),
                latitude: 51.5072,
                longitude: -0.1276,
                is_current_location: false,
                time_zone: Some("Europe/London".into()),
                country_code: Some("GB".into()),
            },
            Self {
                name: "Tokyo".into(),
                region_or_country: tr("Japan").into(),
                latitude: 35.6762,
                longitude: 139.6503,
                is_current_location: false,
                time_zone: Some("Asia/Tokyo".into()),
                country_code: Some("JP".into()),
            },
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HourlyForecastItem {
    pub label: String,
    pub solar_event: Option<SolarEventKind>,
    pub temp_c: f32,
    pub precip_prob_pct: u8,
    pub condition: WeatherCondition,
    pub is_day: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyForecastItem {
    pub day_label: String,
    pub condition: WeatherCondition,
    pub precip_prob_pct: u8,
    pub low_c: f32,
    pub high_c: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeatherReport {
    pub location: SavedLocation,
    pub saved_locations: Vec<SavedLocation>,
    pub condition: WeatherCondition,
    pub is_day: bool,
    pub current_temp_c: f32,
    pub feels_like_c: f32,
    pub high_c: f32,
    pub low_c: f32,
    pub summary_line: String,
    pub hourly: Vec<HourlyForecastItem>,
    pub daily_10: Vec<DailyForecastItem>,
    pub uv_index: f32,
    pub uv_max_today: f32,
    pub wind_kph: f32,
    pub wind_gusts_kph: f32,
    pub wind_direction_deg: u16,
    pub humidity_pct: u8,
    pub dew_point_c: f32,
    pub pressure_hpa: f32,
    pub pressure_trend: PressureTrend,
    pub visibility_km: f32,
    pub precip_last_24h_mm: f32,
    pub sunrise_hhmm: String,
    pub sunset_hhmm: String,
    pub next_solar_is_sunset: bool,
    pub solar_progress: f32,
    pub live_from_network: bool,
    pub updated_at: String,
}

impl WeatherReport {
    pub fn ten_day_bounds(&self) -> (f32, f32) {
        let mut min_t = self.low_c;
        let mut max_t = self.high_c;
        for d in &self.daily_10 {
            min_t = min_t.min(d.low_c);
            max_t = max_t.max(d.high_c);
        }
        if (max_t - min_t).abs() < 1.0 {
            (min_t - 2.0, max_t + 2.0)
        } else {
            (min_t, max_t)
        }
    }
}

/// Magnus-Tetens dew point formula matching Apple Weather's humidity card footer.
pub fn compute_dew_point_celsius(temp_c: f32, humidity_pct: f32) -> f32 {
    let rh = (humidity_pct.clamp(1.0, 100.0)) / 100.0;
    let a = 17.625_f32;
    let b = 243.04_f32;
    let gamma = rh.ln() + (a * temp_c) / (b + temp_c);
    (b * gamma) / (a - gamma)
}

pub fn compass_cardinal_label(deg: u16) -> &'static str {
    let dirs = [
        tr("N"),
        tr("NNE"),
        tr("NE"),
        tr("ENE"),
        tr("E"),
        tr("ESE"),
        tr("SE"),
        tr("SSE"),
        tr("S"),
        tr("SSW"),
        tr("SW"),
        tr("WSW"),
        tr("W"),
        tr("WNW"),
        tr("NW"),
        tr("NNW"),
    ];
    let idx = (((deg as f32 + 11.25) / 22.5).floor() as usize) % 16;
    dirs[idx]
}

pub fn uv_level_description(uv: f32) -> (&'static str, &'static str) {
    if uv < 3.0 {
        (tr("Low"), tr("Low levels for the rest of the day."))
    } else if uv < 6.0 {
        (tr("Moderate"), tr("Use sun protection around midday."))
    } else if uv < 8.0 {
        (
            tr("High"),
            tr("Seek shade during late morning through afternoon."),
        )
    } else if uv < 11.0 {
        (tr("Very High"), tr("Extra sun protection needed outdoors."))
    } else {
        (tr("Extreme"), tr("Avoid prolonged sun exposure midday."))
    }
}

pub fn short_weekday_name(w: Weekday) -> &'static str {
    homeview_i18n::short_weekday(w)
}

/// Direction the barometer has moved over the last few hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PressureTrend {
    Rising,
    Falling,
    Steady,
}

impl PressureTrend {
    /// Classifies a pressure change in hPa; anything within half a hectopascal counts as steady.
    pub fn from_delta_hpa(delta: f32) -> Self {
        if delta > 0.5 {
            Self::Rising
        } else if delta < -0.5 {
            Self::Falling
        } else {
            Self::Steady
        }
    }
}

/// Start and end of a day's bar inside the 10-day range, as fractions of the track width.
///
/// Always returns `0.0 <= start <= end <= 1.0`, including when the day sits at the very top
/// of the range or the range is degenerate.
pub fn range_bar_fractions(
    day_low: f32,
    day_high: f32,
    range_min: f32,
    range_max: f32,
) -> (f32, f32) {
    let span = (range_max - range_min).max(1.0);
    // Non-finite input (which `clamp` would pass through) collapses to the start of the track.
    let fraction = |value: f32| {
        let f = (value - range_min) / span;
        if f.is_finite() {
            f.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let (start, end) = (fraction(day_low), fraction(day_high));
    (start.min(end), end.max(start))
}

/// Rounds to whole degrees without ever producing "-0".
pub fn whole_degrees(value: f32) -> i32 {
    let rounded = value.round() as i32;
    if rounded == 0 {
        0
    } else {
        rounded
    }
}

/// Position of the sun along the Sunrise/Sunset card's curve, `0.0..=1.0` across 24 hours.
///
/// Daylight maps onto `0.20..=0.80` so the curve crosses the horizon at sunrise and sunset.
pub fn solar_progress_fraction(now_min: f32, sunrise_min: f32, sunset_min: f32) -> f32 {
    if sunset_min > sunrise_min && now_min >= sunrise_min && now_min <= sunset_min {
        0.20 + ((now_min - sunrise_min) / (sunset_min - sunrise_min)) * 0.60
    } else if now_min < sunrise_min {
        (now_min / sunrise_min.max(1.0)).clamp(0.0, 1.0) * 0.18
    } else {
        0.82 + ((now_min - sunset_min) / (1440.0 - sunset_min).max(1.0)).clamp(0.0, 1.0) * 0.16
    }
}

/// Offline forecast for the current local time. Used when Open-Meteo is unreachable.
pub fn build_simulated_weather(
    location: &SavedLocation,
    saved_locations: &[SavedLocation],
) -> WeatherReport {
    build_simulated_weather_at(location, saved_locations, Local::now().naive_local())
}

/// Offline forecast for an explicit moment, so screenshots and tests are repeatable.
pub fn build_simulated_weather_at(
    location: &SavedLocation,
    saved_locations: &[SavedLocation],
    now: NaiveDateTime,
) -> WeatherReport {
    let hour_now = now.hour();
    const SUNRISE_MIN: u32 = 8 * 60 + 2;
    const SUNSET_MIN: u32 = 16 * 60 + 46;
    let now_min = hour_now * 60 + now.minute();
    let is_day = (SUNRISE_MIN..SUNSET_MIN).contains(&now_min);

    // Vary conditions realistically per city so switching cities offline shows dynamic sky states
    let name_lower = location.name.to_ascii_lowercase();
    let (base_temp, cond, _, wind_kph, wind_deg, humidity, uv_day, pressure) =
        if name_lower.contains("cupertino") || name_lower.contains("san") {
            (
                22.4,
                WeatherCondition::Clear,
                true,
                12.0,
                305,
                42,
                6.2,
                1019.0,
            )
        } else if name_lower.contains("london") {
            (
                11.2,
                WeatherCondition::Rain,
                true,
                26.0,
                235,
                86,
                1.4,
                1004.0,
            )
        } else if name_lower.contains("tokyo") {
            (
                15.8,
                WeatherCondition::Clear,
                false,
                14.0,
                65,
                58,
                0.0,
                1022.0,
            )
        } else if name_lower.contains("rotterdam") {
            (
                13.1,
                WeatherCondition::Cloudy,
                true,
                24.0,
                250,
                76,
                2.0,
                1015.0,
            )
        } else {
            // Default Amsterdam — Crisp Apple Weather Partly Cloudy Cerulean Day
            (
                13.8,
                WeatherCondition::PartlyCloudy,
                true,
                19.0,
                245,
                71,
                2.3,
                1018.0,
            )
        };

    let uv_now = if is_day { uv_day } else { 0.0 };
    let high_c = base_temp + 2.4;
    let low_c = base_temp - 5.2;
    let feels_like_c = if wind_kph > 16.0 && base_temp < 16.0 {
        base_temp - 2.1
    } else {
        base_temp - 0.4
    };
    let dew_point_c = compute_dew_point_celsius(base_temp, humidity as f32);

    let sunrise_hhmm = "08:02".to_string();
    let sunset_hhmm = "16:46".to_string();

    let mut hourly = Vec::with_capacity(14);
    hourly.push(HourlyForecastItem {
        label: tr("Now").into(),
        solar_event: None,
        temp_c: base_temp,
        precip_prob_pct: if cond.precip_intensity() > 0.0 { 70 } else { 0 },
        condition: cond,
        is_day,
    });

    let solar_slot = |kind: SolarEventKind, temp_c: f32| HourlyForecastItem {
        label: match kind {
            SolarEventKind::Sunrise => sunrise_hhmm.clone(),
            SolarEventKind::Sunset => sunset_hhmm.clone(),
        },
        solar_event: Some(kind),
        temp_c,
        precip_prob_pct: 0,
        condition: cond,
        is_day: kind == SolarEventKind::Sunrise,
    };

    // An event later in the current hour sits directly after "Now".
    if hour_now == SUNSET_MIN / 60 && now_min < SUNSET_MIN {
        hourly.push(solar_slot(SolarEventKind::Sunset, base_temp));
    } else if hour_now == SUNRISE_MIN / 60 && now_min < SUNRISE_MIN {
        hourly.push(solar_slot(SolarEventKind::Sunrise, base_temp));
    }

    for offset in 1..=12_u32 {
        let h = (hour_now + offset) % 24;
        let slot_day = (8..17).contains(&h);
        let curve = ((h as f32 - 14.0) * std::f32::consts::PI / 12.0).cos();
        let slot_temp = ((low_c + high_c) * 0.5) + (high_c - low_c) * 0.45 * curve;

        let (slot_cond, rain_pct) = match cond {
            WeatherCondition::Rain => {
                if offset % 3 == 0 {
                    (WeatherCondition::Cloudy, 35)
                } else {
                    (WeatherCondition::Rain, 75)
                }
            }
            WeatherCondition::Clear => (WeatherCondition::Clear, 0),
            _ => match offset {
                3 | 4 => (WeatherCondition::Cloudy, 20),
                5 => (WeatherCondition::Rain, 40),
                _ if slot_day => (WeatherCondition::PartlyCloudy, 0),
                _ => (WeatherCondition::Clear, 0),
            },
        };

        hourly.push(HourlyForecastItem {
            label: format!("{h:02}"),
            solar_event: None,
            temp_c: slot_temp,
            precip_prob_pct: rain_pct,
            condition: slot_cond,
            is_day: slot_day,
        });

        if h == SUNSET_MIN / 60 {
            hourly.push(solar_slot(SolarEventKind::Sunset, slot_temp));
        } else if h == SUNRISE_MIN / 60 {
            hourly.push(solar_slot(SolarEventKind::Sunrise, slot_temp));
        }
    }

    let day_offsets: [(f32, f32, WeatherCondition, u8); 10] = [
        (
            low_c,
            high_c,
            cond,
            if cond == WeatherCondition::Rain {
                75
            } else {
                15
            },
        ),
        (low_c - 1.1, high_c - 1.8, WeatherCondition::Rain, 55),
        (
            low_c - 1.6,
            high_c - 0.6,
            WeatherCondition::PartlyCloudy,
            20,
        ),
        (low_c - 0.4, high_c + 1.5, WeatherCondition::Clear, 0),
        (low_c + 0.8, high_c + 2.9, WeatherCondition::Clear, 0),
        (
            low_c + 0.2,
            high_c + 1.1,
            WeatherCondition::PartlyCloudy,
            10,
        ),
        (low_c - 1.4, high_c - 2.2, WeatherCondition::Rain, 65),
        (
            low_c - 2.0,
            high_c - 1.5,
            WeatherCondition::PartlyCloudy,
            25,
        ),
        (low_c - 0.9, high_c + 0.6, WeatherCondition::Clear, 0),
        (
            low_c - 0.2,
            high_c + 1.2,
            WeatherCondition::PartlyCloudy,
            15,
        ),
    ];

    let today_wd = now.weekday();
    let mut cur_wd = today_wd;
    let mut daily_10 = Vec::with_capacity(10);
    for (idx, (lo, hi, dc, prob)) in day_offsets.into_iter().enumerate() {
        let day_label = if idx == 0 {
            tr("Today").to_string()
        } else {
            short_weekday_name(cur_wd).to_string()
        };
        daily_10.push(DailyForecastItem {
            day_label,
            condition: dc,
            precip_prob_pct: prob,
            low_c: lo,
            high_c: hi,
        });
        cur_wd = cur_wd.succ();
    }

    let summary_line = match cond {
        WeatherCondition::Clear if is_day => trf!(
            "Sunny conditions continuing all afternoon. Gentle breeze up to {gusts} km/h.",
            gusts = format!("{:.0}", wind_kph + 7.0)
        ),
        WeatherCondition::Clear => {
            tr("Clear skies overnight with light winds and crisp visibility.").to_string()
        }
        WeatherCondition::Rain | WeatherCondition::HeavyRain => trf!(
            "Rain expected for the next several hours. Wind gusts up to {gusts} km/h.",
            gusts = format!("{:.0}", wind_kph + 11.0)
        ),
        _ => trf!(
            "Partly cloudy conditions continuing into the evening. Wind gusts up to {gusts} km/h.",
            gusts = format!("{:.0}", wind_kph + 9.0)
        ),
    };

    let saved = if saved_locations.is_empty() {
        SavedLocation::default_presets()
    } else {
        saved_locations.to_vec()
    };

    WeatherReport {
        location: location.clone(),
        saved_locations: saved,
        condition: cond,
        is_day,
        current_temp_c: base_temp,
        feels_like_c,
        high_c,
        low_c,
        summary_line,
        hourly,
        daily_10,
        uv_index: uv_now,
        uv_max_today: (uv_now + 1.5).min(9.0),
        wind_kph,
        wind_gusts_kph: wind_kph + 9.0,
        wind_direction_deg: wind_deg,
        humidity_pct: humidity,
        dew_point_c,
        pressure_hpa: pressure,
        pressure_trend: PressureTrend::from_delta_hpa(pressure - 1013.0),
        visibility_km: if cond == WeatherCondition::Rain {
            9.5
        } else {
            16.0
        },
        precip_last_24h_mm: if cond == WeatherCondition::Rain {
            6.4
        } else {
            0.0
        },
        sunrise_hhmm,
        sunset_hhmm,
        next_solar_is_sunset: is_day,
        solar_progress: solar_progress_fraction(
            now_min as f32,
            SUNRISE_MIN as f32,
            SUNSET_MIN as f32,
        ),
        live_from_network: false,
        updated_at: now.format("%H:%M").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_location_from_older_file_loads_without_time_zone_or_country_code() {
        let older = r#"{
            "name": "Amsterdam",
            "region_or_country": "Netherlands",
            "latitude": 52.3676,
            "longitude": 4.9041,
            "is_current_location": true
        }"#;
        let loc: SavedLocation = serde_json::from_str(older).expect("parse older SavedLocation");
        assert_eq!(loc.name, "Amsterdam");
        assert_eq!(loc.time_zone, None);
        assert_eq!(loc.country_code, None);
    }

    #[test]
    fn saved_location_preserves_time_zone_and_country_code_when_saved_and_loaded() {
        let original = SavedLocation::default_amsterdam();
        assert_eq!(original.time_zone.as_deref(), Some("Europe/Amsterdam"));
        assert_eq!(original.country_code.as_deref(), Some("NL"));

        let json = serde_json::to_string(&original).expect("serialize SavedLocation");
        let restored: SavedLocation = serde_json::from_str(&json).expect("parse SavedLocation");
        assert_eq!(restored, original);
    }

    #[test]
    fn preset_country_names_follow_active_language() {
        homeview_i18n::with_language("en", || {
            let presets = SavedLocation::default_presets();
            assert_eq!(presets[0].region_or_country, "Netherlands");
            assert_eq!(presets[2].region_or_country, "United States");
            assert_eq!(presets[3].region_or_country, "United Kingdom");
            assert_eq!(presets[4].region_or_country, "Japan");
        });

        homeview_i18n::with_language("nl", || {
            let presets = SavedLocation::default_presets();
            assert_eq!(presets[0].region_or_country, "Nederland");
            assert_eq!(presets[2].region_or_country, "Verenigde Staten");
            assert_eq!(presets[3].region_or_country, "Verenigd Koninkrijk");
            assert_eq!(presets[4].region_or_country, "Japan");
        });
    }
}
