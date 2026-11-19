pub mod accounts;
pub mod config;
pub mod events;
pub mod models;
pub mod prefs_store;
pub mod qr_portal;
pub mod simulator;
pub mod weather;

#[cfg(test)]
mod tests {
    use super::accounts::{AccountStore, IntegrationApp, TempUnit};
    use super::config::HomeviewConfig;
    use super::events::{EventBus, HomeCommand, HomeEvent};
    use super::models::{kelvin_to_rgb, HvacMode};
    use super::qr_portal::{account_from_portal_form, parse_form_urlencoded, render_qr_rgba};
    use super::simulator::build_initial_snapshot;
    use super::weather::{
        build_simulated_weather, compass_cardinal_label, compute_dew_point_celsius, SavedLocation,
        WeatherCondition,
    };

    #[test]
    fn kelvin_conversion_produces_warm_and_cool_tones() {
        let warm = kelvin_to_rgb(2400);
        let cool = kelvin_to_rgb(6200);
        assert_eq!(warm[0], 255);
        assert!(
            warm[2] < cool[2],
            "warm light should have less blue than cool light"
        );
    }

    #[test]
    fn climate_heating_logic_tracks_target_setpoint() {
        let cfg = HomeviewConfig::default();
        let mut snap = build_initial_snapshot(&cfg);
        snap.climate.mode = HvacMode::Heat;
        snap.climate.pi_sensor.temperature_c = 19.5;
        snap.climate.external_sensors[0].temperature_c = 19.5;
        snap.climate.target_celsius = 21.5;
        assert!(snap.climate.is_actively_heating());

        snap.climate.target_celsius = 18.0;
        assert!(!snap.climate.is_actively_heating());

        snap.climate.mode = HvacMode::Off;
        snap.climate.target_celsius = 25.0;
        assert!(!snap.climate.is_actively_heating());
    }

    #[tokio::test]
    async fn event_bus_delivers_commands_and_events() {
        let (bus, mut cmd_rx) = EventBus::new();
        let mut evt_rx = bus.subscribe();

        bus.send_command(HomeCommand::AdjustTargetTemperature { delta: 0.5 });
        let received = cmd_rx.recv().await.expect("command should arrive");
        assert!(matches!(
            received,
            HomeCommand::AdjustTargetTemperature { .. }
        ));

        bus.publish_event(HomeEvent::PlayLocalChime);
        let evt = evt_rx.recv().await.expect("event should arrive");
        assert!(matches!(evt, HomeEvent::PlayLocalChime));
    }

    #[test]
    fn qr_code_renders_high_contrast_modules_and_quiet_zone() {
        let frame = render_qr_rgba("http://192.168.1.25:8900/pair/spotify?code=482910", 240);
        assert_eq!(frame.width, 240);
        assert_eq!(frame.height, 240);
        assert_eq!(frame.data.len(), 240 * 240 * 4);

        // Top-left corner pixel is inside the white quiet zone
        assert_eq!(&frame.data[0..4], &[255, 255, 255, 255]);

        // Must contain both dark modules and white background pixels
        let dark_pixels = frame
            .data
            .chunks_exact(4)
            .filter(|px| px[0] < 32 && px[3] == 255)
            .count();
        assert!(dark_pixels > 4_000, "QR frame must contain dark modules");
    }

    #[test]
    fn account_store_signs_in_persists_and_signs_out() {
        let mut store = AccountStore::default();
        assert!(!store.is_connected(IntegrationApp::Spotify));

        let form = parse_form_urlencoded(
            "display_name=Aik+Kuypers&account_id=aik%40homeview.nl&plan_or_detail=Spotify+Premium",
        );
        let acct = account_from_portal_form(IntegrationApp::Spotify, &form);
        assert_eq!(acct.display_name, "Aik Kuypers");
        assert_eq!(acct.account_id, "aik@homeview.nl");

        store.set_account(acct);
        assert!(store.is_connected(IntegrationApp::Spotify));
        assert_eq!(store.connected_count(), 1);

        let serialized = serde_json::to_string(&store).expect("serialize store");
        let restored: AccountStore = serde_json::from_str(&serialized).expect("deserialize store");
        assert_eq!(
            restored
                .get(IntegrationApp::Spotify)
                .map(|a| a.account_id.as_str()),
            Some("aik@homeview.nl")
        );

        assert!(store.sign_out(IntegrationApp::Spotify));
        assert!(!store.is_connected(IntegrationApp::Spotify));
    }

    #[test]
    fn temp_unit_converts_celsius_and_fahrenheit() {
        assert_eq!(TempUnit::Celsius.format_with_unit(20.5), "20.5°C");
        assert_eq!(TempUnit::Fahrenheit.format_with_unit(20.0), "68°F");
    }

    #[test]
    fn weather_wmo_dew_point_and_ten_day_bounds_are_accurate() {
        assert_eq!(WeatherCondition::from_wmo_code(0), WeatherCondition::Clear);
        assert_eq!(
            WeatherCondition::from_wmo_code(2),
            WeatherCondition::PartlyCloudy
        );
        assert_eq!(WeatherCondition::from_wmo_code(63), WeatherCondition::Rain);
        assert_eq!(
            WeatherCondition::from_wmo_code(95),
            WeatherCondition::Thunderstorm
        );

        let dew = compute_dew_point_celsius(14.0, 71.0);
        assert!(
            (dew - 8.8).abs() < 0.6,
            "dew point at 14C/71% should be ~8.8C, got {dew}"
        );

        assert_eq!(compass_cardinal_label(0), "N");
        assert_eq!(compass_cardinal_label(90), "E");
        assert_eq!(compass_cardinal_label(245), "WSW");

        let presets = SavedLocation::default_presets();
        let report = build_simulated_weather(&presets[0], &presets);
        assert_eq!(report.daily_10.len(), 10);
        let (lo, hi) = report.ten_day_bounds();
        assert!(hi > lo);
    }
}

#[cfg(test)]
mod trust_tests {
    use std::time::Instant;

    use chrono::NaiveDate;

    use super::accounts::{IntegrationApp, SystemPreferences, TempUnit};
    use super::prefs_store::PersistedPrefs;
    use super::qr_portal::{
        account_from_portal_form, parse_form_urlencoded, CodeCheck, PairingRegistry, PairingTarget,
        CODE_LIFETIME, MAX_FAILED_ATTEMPTS,
    };
    use super::weather::{
        build_simulated_weather_at, range_bar_fractions, whole_degrees, SavedLocation,
        SolarEventKind,
    };

    #[test]
    fn range_bar_fractions_are_ordered_even_at_the_extremes() {
        // A day whose low sits at the very top of the range used to panic in `f32::clamp`.
        let (start, end) = range_bar_fractions(19.8, 20.0, 0.0, 20.0);
        assert!(start <= end && (0.0..=1.0).contains(&start) && (0.0..=1.0).contains(&end));
        assert!((end - 1.0).abs() < f32::EPSILON);

        // Degenerate and out-of-range inputs stay inside the track.
        for (lo, hi, min, max) in [
            (5.0, 5.0, 5.0, 5.0),
            (-40.0, 60.0, 0.0, 10.0),
            (12.0, 3.0, 0.0, 20.0),
            (f32::NAN, f32::NAN, 0.0, 10.0),
            (4.0, 8.0, f32::NAN, f32::NAN),
        ] {
            let (start, end) = range_bar_fractions(lo, hi, min, max);
            assert!(start <= end, "{lo} {hi} {min} {max}");
            assert!((0.0..=1.0).contains(&start) && (0.0..=1.0).contains(&end));
        }
    }

    #[test]
    fn temperatures_never_render_as_negative_zero() {
        assert_eq!(whole_degrees(-0.3), 0);
        assert_eq!(TempUnit::Celsius.whole(-0.3), "0°");
        assert_eq!(TempUnit::Celsius.whole(-0.6), "-1°");
        assert_eq!(TempUnit::Celsius.format_with_unit(-0.04), "0.0°C");
        assert_eq!(TempUnit::Fahrenheit.whole(-17.9), "0°");
        assert_eq!(TempUnit::Celsius.format_degree_only(21.0), "21.0°");
    }

    #[test]
    fn pairing_code_must_match_and_is_single_use() {
        let mut reg = PairingRegistry::default();
        let target = PairingTarget::App(IntegrationApp::Eufy);

        // Nothing issued yet: everything is refused.
        assert_eq!(reg.check(target, "000000"), CodeCheck::Wrong);

        let code = reg.issue(target);
        assert_eq!(code.len(), 6);
        let wrong = if code == "000000" { "111111" } else { "000000" };
        assert_eq!(reg.check(target, wrong), CodeCheck::Wrong);
        // A code for one integration does not unlock another.
        assert_eq!(
            reg.check(PairingTarget::App(IntegrationApp::Spotify), &code),
            CodeCheck::Wrong
        );
        assert_eq!(reg.check(target, &code), CodeCheck::Valid);

        reg.consume(target);
        assert_eq!(reg.check(target, &code), CodeCheck::Wrong);
    }

    #[test]
    fn pairing_code_expires_and_locks_after_repeated_failures() {
        let mut reg = PairingRegistry::default();
        let target = PairingTarget::Hub;
        let issued = Instant::now();

        let code = reg.issue_at(target, issued);
        assert_eq!(
            reg.check_at(target, &code, issued + CODE_LIFETIME),
            CodeCheck::Expired
        );
        // Once expired it is gone, not merely stale.
        assert_eq!(reg.check_at(target, &code, issued), CodeCheck::Wrong);

        let code = reg.issue_at(target, issued);
        let wrong = if code == "000000" { "111111" } else { "000000" };
        for _ in 0..MAX_FAILED_ATTEMPTS {
            assert_eq!(reg.check_at(target, wrong, issued), CodeCheck::Wrong);
        }
        assert_eq!(
            reg.check_at(target, &code, issued),
            CodeCheck::Wrong,
            "the right code must stop working after too many wrong guesses"
        );
    }

    #[test]
    fn portal_form_stores_no_secret_and_limits_field_length() {
        let long_name = "x".repeat(500);
        let form = parse_form_urlencoded(&format!(
            "display_name={long_name}&account_id=me%40example.com&auth_secret=hunter2&password=hunter2"
        ));
        let account = account_from_portal_form(IntegrationApp::Eufy, &form);
        assert_eq!(account.display_name.chars().count(), 80);
        assert_eq!(account.account_id, "me@example.com");

        let json = serde_json::to_string(&account).expect("serialize account");
        assert!(
            !json.contains("hunter2"),
            "submitted secrets must never be stored"
        );
        assert!(!json.contains("auth_secret"));
    }

    #[test]
    fn preferences_round_trip_through_disk() {
        let dir = std::env::temp_dir().join(format!("homeview-prefs-test-{}", std::process::id()));
        let path = dir.join("preferences.json");
        let _ = std::fs::remove_dir_all(&dir);

        // Missing file: defaults.
        assert_eq!(PersistedPrefs::load(&path), PersistedPrefs::default());

        let prefs = PersistedPrefs {
            system: SystemPreferences {
                temp_unit: TempUnit::Fahrenheit,
                use_24h_time: false,
                brightness_percent: 55,
                ..SystemPreferences::default()
            },
            large_text: true,
            weather_cities: SavedLocation::default_presets(),
            active_city: Some("London".into()),
            ..PersistedPrefs::default()
        };
        prefs.save(&path).expect("save preferences");

        let loaded = PersistedPrefs::load(&path);
        assert_eq!(loaded.system.temp_unit, TempUnit::Fahrenheit);
        assert!(!loaded.system.use_24h_time);
        assert_eq!(loaded.system.brightness_percent, 55);
        assert!(loaded.large_text);
        assert_eq!(loaded.active_city.as_deref(), Some("London"));
        assert_eq!(loaded.weather_cities.len(), 5);

        // A corrupt file falls back to defaults instead of failing startup.
        std::fs::write(&path, "{ not json").expect("write corrupt file");
        assert_eq!(PersistedPrefs::load(&path), PersistedPrefs::default());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn simulated_weather_follows_the_clock() {
        let presets = SavedLocation::default_presets();
        let at = |h: u32, m: u32| {
            NaiveDate::from_ymd_opt(2026, 11, 18)
                .and_then(|d| d.and_hms_opt(h, m, 0))
                .expect("valid time")
        };

        let afternoon = build_simulated_weather_at(&presets[0], &presets, at(14, 0));
        assert!(afternoon.is_day && afternoon.next_solar_is_sunset);
        assert!(afternoon
            .hourly
            .iter()
            .any(|h| h.solar_event == Some(SolarEventKind::Sunset)));

        // After sunset the same city is in night mode and the sunset slot is gone.
        let evening = build_simulated_weather_at(&presets[0], &presets, at(16, 53));
        assert!(!evening.is_day && !evening.next_solar_is_sunset);
        assert!(evening
            .hourly
            .iter()
            .all(|h| h.solar_event != Some(SolarEventKind::Sunset)));
        assert_eq!(evening.uv_index, 0.0);
    }
}
