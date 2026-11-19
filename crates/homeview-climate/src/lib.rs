pub mod external_api;
pub mod pi_sensor;
pub mod weather_api;

#[cfg(test)]
mod tests {
    use homeview_core::weather::{SavedLocation, WeatherCondition};

    use super::pi_sensor::parse_pi_sensor_raw;
    use super::weather_api::parse_open_meteo_json;

    #[test]
    fn parses_ds18b20_w1_slave_output() {
        let raw = "56 01 4b 46 7f ff 0a 10 e9 : crc=e9 YES\n56 01 4b 46 7f ff 0a 10 e9 t=21375\n";
        let temp = parse_pi_sensor_raw(raw).expect("valid w1_slave");
        assert!((temp - 21.375).abs() < 0.001);
    }

    #[test]
    fn rejects_failed_crc_on_1wire_sensor() {
        let bad = "56 01 4b 46 7f ff 0a 10 e9 : crc=00 NO\n56 01 4b 46 7f ff 0a 10 e9 t=21375\n";
        assert!(parse_pi_sensor_raw(bad).is_err());
    }

    #[test]
    fn parses_open_meteo_forecast_payload_with_solar_milestones() {
        let sample_json = r#"{
            "current": {
                "time": "2026-11-18T16:00",
                "temperature_2m": 13.4,
                "relative_humidity_2m": 74.0,
                "apparent_temperature": 11.6,
                "is_day": 1,
                "precipitation": 0.0,
                "weather_code": 2,
                "surface_pressure": 1017.5,
                "wind_speed_10m": 18.5,
                "wind_direction_10m": 240,
                "wind_gusts_10m": 29.0
            },
            "hourly": {
                "time": ["2026-11-18T15:00", "2026-11-18T16:00", "2026-11-18T17:00", "2026-11-18T18:00"],
                "temperature_2m": [14.0, 13.4, 12.1, 11.3],
                "precipitation_probability": [10, 15, 40, 50],
                "weather_code": [2, 2, 61, 61],
                "visibility": [16000.0, 16000.0, 12000.0, 10000.0],
                "uv_index": [1.8, 1.1, 0.0, 0.0],
                "is_day": [1, 1, 0, 0]
            },
            "daily": {
                "time": ["2026-11-18", "2026-11-19", "2026-11-20"],
                "weather_code": [2, 61, 0],
                "temperature_2m_max": [15.2, 12.8, 14.6],
                "temperature_2m_min": [8.1, 7.4, 6.2],
                "sunrise": ["2026-11-18T08:03", "2026-11-19T08:05", "2026-11-20T08:07"],
                "sunset": ["2026-11-18T16:45", "2026-11-19T16:44", "2026-11-20T16:43"],
                "uv_index_max": [2.4, 1.5, 2.8],
                "precipitation_sum": [0.2, 4.8, 0.0],
                "precipitation_probability_max": [20, 75, 5]
            }
        }"#;

        let loc = SavedLocation::default_amsterdam();
        let report =
            parse_open_meteo_json(sample_json, &loc, &[loc.clone()]).expect("valid Open-Meteo");
        assert_eq!(report.condition, WeatherCondition::PartlyCloudy);
        assert!(report.live_from_network);
        assert_eq!(report.hourly[0].label, "Now");
        assert!(
            report.hourly.iter().any(|h| h.solar_event.is_some()),
            "Sunset milestone should be inserted after 16:00 slot"
        );
        assert_eq!(report.daily_10[0].day_label, "Today");
        assert_eq!(report.sunset_hhmm, "16:45");
    }
}
