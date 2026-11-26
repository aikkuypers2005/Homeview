//! Room temperature sensor and thermostat.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use homeview_core::events::{HomeCommand, HomeEvent};
use homeview_core::models::HvacMode;
use serde_json::json;

use crate::common::*;

/// Takes about 30 s: the sensor file is read every 30 s, and the test waits for the read that
/// finds it gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sensor_file_gives_the_room_temperature_and_goes_offline_when_removed() {
    let scratch = TempDir::new("w1-sensor");
    let file = scratch.path.join("w1_slave");
    std::fs::write(
        &file,
        "6e 01 4b 46 7f ff 02 10 71 : crc=71 YES\n6e 01 4b 46 7f ff 02 10 71 t=22875\n",
    )
    .unwrap();
    let path = file.to_string_lossy().to_string();
    let mut hub = HubSetup::new("climate-sensor")
        .cfg(|c| c.climate.pi_sensor_path = path)
        .spawn();

    let climate = hub
        .events
        .climate("ClimateUpdated with the sensor online", WAIT, |c| {
            c.pi_sensor.online
        })
        .await;
    assert!(
        (climate.pi_sensor.temperature_c - 22.9).abs() < 0.01,
        "22.875 °C is shown as 22.9, got {}",
        climate.pi_sensor.temperature_c
    );
    assert_eq!(climate.history_24h.len(), 1, "one history point so far");
    assert!((climate.history_24h[0] - 22.9).abs() < 0.01);
    assert!(!climate.pi_sensor.updated_at.is_empty());
    assert!(!climate.thermostat_available, "no thermostat is configured");

    // With no thermostat there is nothing to set.
    hub.events.mark();
    hub.send(HomeCommand::SetTargetTemperature { celsius: 25.0 });
    hub.send(HomeCommand::AdjustTargetTemperature { delta: 1.0 });
    hub.send(HomeCommand::SetHvacMode {
        mode: HvacMode::Off,
    });
    let snapshot = hub.snapshot().await;
    assert_eq!(snapshot.climate.target_celsius, 21.0);
    assert_eq!(snapshot.climate.mode, HvacMode::Auto);
    assert!(!snapshot.climate.api_pending_sync);
    assert!(
        !hub.events
            .since_mark()
            .iter()
            .any(|e| matches!(e, HomeEvent::ClimateUpdated(_))),
        "thermostat commands without a thermostat must not publish anything"
    );

    std::fs::remove_file(&file).unwrap();
    hub.events.mark();
    hub.events
        .climate(
            "ClimateUpdated with the sensor offline at the next read",
            Duration::from_secs(35),
            |c| !c.pi_sensor.online,
        )
        .await;
}

fn sensors() -> serde_json::Value {
    json!([
        { "id": "living", "label": "Living Room", "source": "ExternalApi", "temperature_c": 20.5,
          "humidity_percent": 41.0, "is_outdoor": false, "online": true, "updated_at": "10:00" },
        { "id": "garden", "label": "Garden", "source": "ExternalApi", "temperature_c": 4.0,
          "humidity_percent": null, "is_outdoor": true, "online": true, "updated_at": "10:00" }
    ])
}

fn setpoints(thermostat: &MockHttp) -> Vec<Recorded> {
    thermostat.matching(|r| r.is("POST", "/setpoint"))
}

/// Takes about 5 s: the setpoint is sent about a second after the dial stops, and the test then
/// watches for a second POST that must not come.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn thermostat_gets_one_setpoint_with_the_final_value_after_the_dial_stops() {
    let thermostat = MockHttp::start(|request| {
        if request.is("POST", "/setpoint") {
            Reply::json(200, &json!({}))
        } else if request.method == "GET" {
            Reply::json(200, &sensors())
        } else {
            Reply::new(404, "")
        }
    })
    .await;
    let url = thermostat.url.clone();
    let mut hub = HubSetup::new("climate-thermostat")
        .cfg(|c| c.climate.thermostat_api_url = url)
        .spawn();

    let climate = hub
        .events
        .climate("ClimateUpdated with the thermostat's sensors", WAIT, |c| {
            c.external_sensors.len() == 2
        })
        .await;
    assert!(climate.thermostat_available);
    let labels: Vec<&str> = climate
        .external_sensors
        .iter()
        .map(|s| s.label.as_str())
        .collect();
    assert_eq!(labels, ["Living Room", "Garden"]);
    assert_eq!(climate.outdoor_celsius(), Some(4.0));
    assert_eq!(climate.target_celsius, 21.0);

    hub.events.mark();
    for _ in 0..3 {
        hub.send(HomeCommand::AdjustTargetTemperature { delta: 0.5 });
    }
    let turned_at = Instant::now();
    hub.events
        .next(
            "the new target shown as waiting to be sent",
            WAIT,
            |e| match e {
                HomeEvent::ClimateUpdated(c) if c.api_pending_sync && c.target_celsius == 22.5 => {
                    Some(())
                }
                _ => None,
            },
        )
        .await;

    let post = thermostat
        .wait_for_request("POST /setpoint", WAIT, |r| r.is("POST", "/setpoint"))
        .await;
    assert_eq!(
        post.request.json(),
        json!({ "target_celsius": 22.5, "mode": "Auto" })
    );
    let waited = post.started.duration_since(turned_at);
    assert!(
        (Duration::from_millis(900)..Duration::from_millis(2300)).contains(&waited),
        "the setpoint should be sent about a second after the dial stopped, it went {waited:?} after"
    );
    hub.events
        .next("the target shown as sent", WAIT, |e| match e {
            HomeEvent::ClimateUpdated(c) if !c.api_pending_sync && c.target_celsius == 22.5 => {
                Some(())
            }
            _ => None,
        })
        .await;

    tokio::time::sleep(Duration::from_millis(2200)).await;
    let posts = setpoints(&thermostat);
    assert_eq!(
        posts.len(),
        1,
        "three quick steps make one setpoint, the thermostat got {:?}",
        posts
            .iter()
            .map(|p| p.request.body.clone())
            .collect::<Vec<_>>()
    );

    // A mode change goes out with the current target, and targets stay inside the limits.
    hub.send_marked(HomeCommand::SetHvacMode {
        mode: HvacMode::Eco,
    });
    let post = thermostat
        .wait_for_request("POST /setpoint with the new mode", WAIT, |r| {
            r.is("POST", "/setpoint") && r.body.contains("Eco")
        })
        .await;
    assert_eq!(
        post.request.json(),
        json!({ "target_celsius": 22.5, "mode": "Eco" })
    );
    hub.send_marked(HomeCommand::SetTargetTemperature { celsius: 99.0 });
    hub.events
        .climate("the target held at the maximum", WAIT, |c| {
            c.target_celsius == c.max_celsius
        })
        .await;
}

/// Takes about 7 s (it gives the hub 5 s to stop showing the change as pending).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_setpoint_the_thermostat_refuses_raises_a_notice_and_does_not_stay_pending() {
    let refuse = Arc::new(AtomicBool::new(true));
    let refusing = refuse.clone();
    let thermostat = MockHttp::start(move |request| {
        if request.is("POST", "/setpoint") {
            if refusing.load(Ordering::SeqCst) {
                Reply::new(500, "boiler fault")
            } else {
                Reply::json(200, &json!({}))
            }
        } else {
            Reply::json(200, &sensors())
        }
    })
    .await;
    let url = thermostat.url.clone();
    let mut hub = HubSetup::new("climate-setpoint-fails")
        .cfg(|c| c.climate.thermostat_api_url = url)
        .spawn();
    hub.events
        .climate("the thermostat's sensors", WAIT, |c| {
            c.external_sensors.len() == 2
        })
        .await;

    hub.send_marked(HomeCommand::SetTargetTemperature { celsius: 23.0 });
    hub.events
        .climate("the new target shown as waiting to be sent", WAIT, |c| {
            c.api_pending_sync && c.target_celsius == 23.0
        })
        .await;
    hub.events
        .notice("Thermostat did not take the change", WAIT)
        .await;

    // The change did not reach the thermostat. The display must not go on claiming that it is
    // on its way: either it is shown as failed (not pending), or it is sent again.
    refuse.store(false, Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let retried = setpoints(&thermostat).len() > 1;
        let cleared = hub.events.since_mark().iter().rev().find_map(|e| match e {
            HomeEvent::ClimateUpdated(c) => Some(!c.api_pending_sync),
            _ => None,
        }) == Some(true);
        if retried || cleared {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "5 s after the thermostat refused the setpoint, the display still shows the change as pending and it was not sent again"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
