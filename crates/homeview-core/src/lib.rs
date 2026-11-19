pub mod accounts;
pub mod config;
pub mod events;
pub mod models;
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
