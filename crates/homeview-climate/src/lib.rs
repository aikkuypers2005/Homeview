pub mod external_api;
pub mod pi_sensor;
pub mod weather_api;

#[cfg(test)]
mod tests {
    use homeview_core::weather::{PressureTrend, SavedLocation, SolarEventKind, WeatherCondition};

    use super::pi_sensor::{parse_pi_humidity_raw, parse_pi_sensor_raw, read_pi_sensor};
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
    fn parses_hwmon_humidity_millipercent_and_rejects_out_of_range() {
        let rh = parse_pi_humidity_raw("47320\n").expect("valid humidity");
        assert!((rh - 47.32).abs() < 0.01);
        assert!(parse_pi_humidity_raw("-500").is_err());
        assert!(parse_pi_humidity_raw("105000").is_err());
    }

    #[tokio::test]
    async fn reads_sht4x_hwmon_temperature_and_sibling_humidity() {
        let dir = std::env::temp_dir().join(format!("homeview-sht4x-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let temp_path = dir.join("temp1_input");
        let hum_path = dir.join("humidity1_input");
        std::fs::write(&temp_path, "21450\n").unwrap();
        std::fs::write(&hum_path, "48200\n").unwrap();

        let reading = read_pi_sensor(&temp_path).await.expect("sht4x reading");
        assert!((reading.temperature_c - 21.45).abs() < 0.001);
        assert!((reading.humidity_percent.unwrap() - 48.2).abs() < 0.01);

        // Removing the humidity file still returns the temperature cleanly.
        std::fs::remove_file(&hum_path).unwrap();
        let temp_only = read_pi_sensor(&temp_path).await.expect("temp-only reading");
        assert!((temp_only.temperature_c - 21.45).abs() < 0.001);
        assert_eq!(temp_only.humidity_percent, None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Open-Meteo payload in the shape the live API returns, for a given "now".
    fn sample_payload(now: &str, is_day: u8) -> String {
        format!(
            r#"{{
            "current": {{
                "time": "{now}",
                "temperature_2m": 13.4,
                "relative_humidity_2m": 74,
                "apparent_temperature": 11.6,
                "is_day": {is_day},
                "precipitation": 0.0,
                "weather_code": 2,
                "pressure_msl": 1017.5,
                "wind_speed_10m": 18.5,
                "wind_direction_10m": 240,
                "wind_gusts_10m": 29.0
            }},
            "hourly": {{
                "time": ["2026-11-18T13:00", "2026-11-18T14:00", "2026-11-18T15:00", "2026-11-18T16:00",
                         "2026-11-18T17:00", "2026-11-18T18:00", "2026-11-18T19:00", "2026-11-18T20:00",
                         "2026-11-18T21:00"],
                "temperature_2m": [14.2, 14.1, 14.0, 13.4, 12.1, 11.3, 10.8, 10.1, 9.7],
                "precipitation_probability": [5, 8, 10, 15, 40, 50, 20, 10, 5],
                "weather_code": [2, 2, 2, 2, 61, 61, 3, 3, 0],
                "visibility": [16000.0, 16000.0, 16000.0, 16000.0, 12000.0, 10000.0, 14000.0, 15000.0, 16000.0],
                "uv_index": [1.9, 1.9, 1.8, 1.1, 0.0, 0.0, 0.0, 0.0, 0.0],
                "is_day": [1, 1, 1, 1, 0, 0, 0, 0, 0],
                "pressure_msl": [1019.4, 1019.0, 1018.6, 1017.6, 1016.9, 1016.0, 1015.2, 1014.8, 1014.1]
            }},
            "daily": {{
                "time": ["2026-11-18", "2026-11-19", "2026-11-20"],
                "weather_code": [2, 61, 0],
                "temperature_2m_max": [15.2, 12.8, 14.6],
                "temperature_2m_min": [8.1, 7.4, 6.2],
                "sunrise": ["2026-11-18T08:03", "2026-11-19T08:05", "2026-11-20T08:07"],
                "sunset": ["2026-11-18T16:45", "2026-11-19T16:44", "2026-11-20T16:43"],
                "uv_index_max": [2.4, 1.5, 2.8],
                "precipitation_sum": [0.2, 4.8, 0.0],
                "precipitation_probability_max": [20, 75, 5]
            }}
        }}"#
        )
    }

    #[test]
    fn parses_open_meteo_forecast_payload_with_solar_milestones() {
        let loc = SavedLocation::default_amsterdam();
        let report = parse_open_meteo_json(
            &sample_payload("2026-11-18T16:00", 1),
            &loc,
            std::slice::from_ref(&loc),
        )
        .expect("valid Open-Meteo");

        assert_eq!(report.condition, WeatherCondition::PartlyCloudy);
        assert!(report.live_from_network);
        assert_eq!(report.hourly[0].label, "Now");
        assert_eq!(report.daily_10[0].day_label, "Today");

        // Sunset at 16:45 is still ahead, so it is the next event and sits right after "Now".
        assert!(report.next_solar_is_sunset);
        assert_eq!(report.sunset_hhmm, "16:45");
        assert_eq!(report.hourly[1].solar_event, Some(SolarEventKind::Sunset));
        assert_eq!(report.hourly[1].label, "16:45");
        // The sunrise shown alongside it is tomorrow's, not this morning's.
        assert_eq!(report.sunrise_hhmm, "08:05");
    }

    #[test]
    fn after_sunset_the_next_events_are_tomorrows() {
        let loc = SavedLocation::default_amsterdam();
        let report = parse_open_meteo_json(
            &sample_payload("2026-11-18T20:30", 0),
            &loc,
            std::slice::from_ref(&loc),
        )
        .expect("valid Open-Meteo");

        assert!(!report.next_solar_is_sunset);
        assert_eq!(report.sunrise_hhmm, "08:05");
        assert_eq!(report.sunset_hhmm, "16:44");
        // Today's sunset has passed and must not reappear in the hourly strip.
        assert!(report.hourly.iter().all(|h| h.label != "16:45"));
    }

    #[test]
    fn pressure_trend_compares_against_three_hours_ago() {
        let loc = SavedLocation::default_amsterdam();
        // At 16:00 pressure is 1017.5; three hours earlier it was 1019.4.
        let report = parse_open_meteo_json(
            &sample_payload("2026-11-18T16:00", 1),
            &loc,
            std::slice::from_ref(&loc),
        )
        .expect("valid Open-Meteo");
        assert_eq!(report.pressure_trend, PressureTrend::Falling);
        assert!((report.pressure_hpa - 1017.5).abs() < 0.01);
    }
}
