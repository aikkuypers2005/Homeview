//! Philips Hue and WiZ lights.

use std::time::{Duration, Instant};

use homeview_core::accounts::IntegrationApp;
use homeview_core::events::{HomeCommand, HomeEvent};
use homeview_core::models::LightBackend;
use homeview_core::setup::LinkStatus;
use serde_json::json;

use crate::common::*;

fn brightness_of(put: &Recorded) -> Option<f64> {
    put.request.json()["dimming"]["brightness"].as_f64()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn saved_hue_bridge_shows_its_lights_with_rooms_and_goes_online() {
    let bridge = HueBridge::start().await;
    let mut hub = hub_with_hue("hue-start", &bridge).spawn();

    hub.events.online(IntegrationApp::PhilipsHue).await;
    let lights = hub
        .events
        .lights("LightsUpdated with the bridge's three lights", WAIT, |l| {
            l.len() == 3
        })
        .await;

    // Sorted by room, then name.
    let summary: Vec<(&str, &str, &str)> = lights
        .iter()
        .map(|l| (l.id.as_str(), l.name.as_str(), l.room.as_str()))
        .collect();
    assert_eq!(
        summary,
        [
            (hue_id(SPOT).as_str(), "Hallway spot", "Hallway"),
            (hue_id(SOFA).as_str(), "Sofa lamp", "Living room"),
            (hue_id(READING).as_str(), "Reading lamp", "Other"),
        ],
        "ids carry the hue: prefix and every light has its room"
    );
    let sofa = light(&lights, &hue_id(SOFA));
    assert!(sofa.on && sofa.reachable);
    assert_eq!(sofa.brightness, 59);
    assert_eq!(sofa.backend, LightBackend::PhilipsHue);
    assert!(!light(&lights, &hue_id(SPOT)).on);

    // The saved account's second line becomes the number of lights, in memory and on disk.
    hub.events
        .accounts("AccountsUpdated with the light count", WAIT, |store| {
            store
                .get(IntegrationApp::PhilipsHue)
                .is_some_and(|a| a.plan_or_detail == "3 lights")
        })
        .await;
    assert_eq!(
        hub.store()
            .get(IntegrationApp::PhilipsHue)
            .map(|a| a.plan_or_detail.clone())
            .as_deref(),
        Some("3 lights")
    );
    assert!(
        hub.accounts_file_text().contains("3 lights"),
        "accounts.json should hold the light count, it holds: {}",
        hub.accounts_file_text()
    );

    for request in bridge.http.requests() {
        assert_eq!(
            request.request.header("hue-application-key"),
            Some(APP_KEY),
            "{} {} was sent without the saved key",
            request.request.method,
            request.request.path
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn toggling_a_light_shows_at_once_and_sends_one_off_to_the_bridge() {
    let bridge = HueBridge::start().await;
    // A slow bridge: the display must not wait for it.
    bridge.set(|s| s.put_delay = Duration::from_millis(400));
    let mut hub = hub_with_hue("hue-toggle", &bridge).spawn();
    let sofa = hue_id(SOFA);
    hub.events
        .lights("the sofa lamp on", WAIT, |l| is_on(l, &sofa) == Some(true))
        .await;

    hub.send_marked(HomeCommand::ToggleLight { id: sofa.clone() });
    hub.events
        .lights("LightsUpdated showing the sofa lamp off", WAIT, |l| {
            is_on(l, &sofa) == Some(false)
        })
        .await;
    let shown_at = hub.events.matched_at();

    let put = bridge
        .wait_for_put("a change for the sofa lamp", SOFA, |_| true)
        .await;
    assert!(
        shown_at < put.finished.unwrap(),
        "the display must show the change before the bridge has answered; it was shown {:?} after",
        shown_at.duration_since(put.finished.unwrap())
    );
    assert_eq!(put.request.json(), json!({ "on": { "on": false } }));
    assert_eq!(put.request.header("hue-application-key"), Some(APP_KEY));

    // Nothing else follows.
    tokio::time::sleep(Duration::from_millis(400)).await;
    let puts = bridge.puts();
    assert_eq!(
        puts.len(),
        1,
        "exactly one change should reach the bridge, got {:?}",
        puts.iter()
            .map(|p| format!("{} {}", p.request.path, p.request.body))
            .collect::<Vec<_>>()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dragging_brightness_sends_few_changes_one_at_a_time_ending_on_the_last_value() {
    let bridge = HueBridge::start().await;
    bridge.set(|s| s.put_delay = Duration::from_millis(150));
    let mut hub = hub_with_hue("hue-drag", &bridge).spawn();
    let sofa = hue_id(SOFA);
    hub.events
        .lights("the lights", WAIT, |l| l.len() == 3)
        .await;

    hub.events.mark();
    let started = Instant::now();
    for step in 1..=10u8 {
        hub.send(HomeCommand::SetLightBrightness {
            id: sofa.clone(),
            brightness: step * 10,
        });
    }
    assert!(
        started.elapsed() < Duration::from_millis(50),
        "the ten commands should go out within 50 ms, took {:?}",
        started.elapsed()
    );

    bridge
        .wait_for_put("the final brightness of 100", SOFA, |body| {
            body["dimming"]["brightness"].as_f64() == Some(100.0)
        })
        .await;
    tokio::time::sleep(Duration::from_millis(400)).await;

    let puts = bridge.puts_for(SOFA);
    let values: Vec<Option<f64>> = puts.iter().map(brightness_of).collect();
    assert!(
        puts.len() <= 3,
        "ten slider steps should be merged into far fewer changes, the bridge got {} with brightness {values:?}",
        puts.len()
    );
    assert_eq!(
        values.last().copied().flatten(),
        Some(100.0),
        "the last change must carry the last value, the bridge got {values:?}"
    );
    assert_one_at_a_time("changes for the sofa lamp", &puts);

    // The display followed the slider and ended on the last value.
    let shown = hub
        .events
        .lights("the sofa lamp at 100 %", WAIT, |l| {
            light(l, &sofa).brightness == 100
        })
        .await;
    assert!(light(&shown, &sofa).on);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn brightness_then_power_off_leaves_the_light_off() {
    let bridge = HueBridge::start().await;
    let mut hub = hub_with_hue("hue-dim-then-off", &bridge).spawn();
    let sofa = hue_id(SOFA);
    hub.events
        .lights("the lights", WAIT, |l| l.len() == 3)
        .await;

    hub.events.mark();
    hub.send(HomeCommand::SetLightBrightness {
        id: sofa.clone(),
        brightness: 40,
    });
    hub.send(HomeCommand::SetLightPower {
        id: sofa.clone(),
        on: false,
    });

    bridge
        .wait_for_put("the power-off", SOFA, |body| {
            body["on"]["on"].as_bool() == Some(false)
        })
        .await;
    tokio::time::sleep(Duration::from_millis(400)).await;

    let puts = bridge.puts_for(SOFA);
    let bodies: Vec<String> = puts.iter().map(|p| p.request.body.clone()).collect();
    assert_eq!(
        puts.last().map(|p| p.request.json()),
        Some(json!({ "on": { "on": false } })),
        "the last thing the bridge receives must be a plain off; it received {bodies:?}"
    );
    let shown = hub.events.since_mark();
    let last_shown = shown
        .iter()
        .rev()
        .find_map(|e| match e {
            HomeEvent::LightsUpdated(l) => is_on(l, &sofa),
            _ => None,
        })
        .expect("a LightsUpdated after the commands");
    assert!(!last_shown, "the display must end with the sofa lamp off");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn power_off_while_a_brightness_change_is_on_its_way_still_ends_off() {
    let bridge = HueBridge::start().await;
    bridge.set(|s| s.put_delay = Duration::from_millis(300));
    let mut hub = hub_with_hue("hue-off-in-flight", &bridge).spawn();
    let sofa = hue_id(SOFA);
    hub.events
        .lights("the lights", WAIT, |l| l.len() == 3)
        .await;

    hub.send(HomeCommand::SetLightBrightness {
        id: sofa.clone(),
        brightness: 40,
    });
    // Wait until the bridge is busy with the first change.
    bridge
        .http
        .wait_for("the first brightness change", WAIT, |all| {
            all.iter().find(|r| r.request.method == "PUT").map(|_| ())
        })
        .await;
    hub.send(HomeCommand::SetLightBrightness {
        id: sofa.clone(),
        brightness: 80,
    });
    hub.send(HomeCommand::SetLightPower {
        id: sofa.clone(),
        on: false,
    });

    bridge
        .wait_for_put("the power-off", SOFA, |body| {
            body["on"]["on"].as_bool() == Some(false)
        })
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    let puts = bridge.puts_for(SOFA);
    let bodies: Vec<String> = puts.iter().map(|p| p.request.body.clone()).collect();
    assert_eq!(
        puts.last().map(|p| p.request.json()),
        Some(json!({ "on": { "on": false } })),
        "no brightness may follow the off; the bridge received {bodies:?}"
    );
    assert_eq!(
        puts.len(),
        2,
        "the queued brightness of 80 is replaced by the off, so two changes are expected; the bridge received {bodies:?}"
    );
    assert_one_at_a_time("changes for the sofa lamp", &puts);
}

/// Takes about 11 s: the hub asks the bridge every 5 s and ignores what it reports for 3 s
/// after a change, and both have to pass in real time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fresh_change_is_not_undone_by_a_poll_but_the_bridge_wins_later() {
    let bridge = HueBridge::start().await;
    // The bridge accepts changes but keeps reporting the old state, like a lamp that has not
    // caught up yet (and, later in the test, like one that never obeyed).
    bridge.set(|s| s.apply_puts = false);
    let mut hub = hub_with_hue("hue-settle", &bridge).spawn();
    let sofa = hue_id(SOFA);
    hub.events
        .lights("the sofa lamp on", WAIT, |l| is_on(l, &sofa) == Some(true))
        .await;

    // Time the change so that the next poll comes about 2 s after it.
    let polls = bridge.polls();
    bridge
        .http
        .wait_for("the next regular poll", WAIT, |_| {
            (bridge.polls() > polls).then_some(())
        })
        .await;
    tokio::time::sleep(Duration::from_secs(3)).await;

    hub.send_marked(HomeCommand::ToggleLight { id: sofa.clone() });
    let changed_at = Instant::now();
    hub.events
        .next(
            "LightsUpdated showing the sofa lamp off",
            WAIT,
            |e| match e {
                HomeEvent::LightsUpdated(l) if is_on(l, &sofa) == Some(false) => Some(()),
                _ => None,
            },
        )
        .await;

    // The next poll still reports "on". The display must stay as it is (the hub publishes
    // nothing when nothing it shows has changed).
    let polls = bridge.polls();
    bridge
        .http
        .wait_for("the poll that follows the change", WAIT, |_| {
            (bridge.polls() > polls).then_some(())
        })
        .await;
    let poll_delay = changed_at.elapsed();
    assert!(
        poll_delay < Duration::from_millis(2900),
        "test timing: the poll was meant to land inside the 3 s after the change but came {poll_delay:?} after it"
    );
    hub.events
        .none_for(
            "LightsUpdated showing the sofa lamp on again right after the change",
            Duration::from_millis(400),
            |e| matches!(e, HomeEvent::LightsUpdated(l) if is_on(l, &sofa) == Some(true)),
        )
        .await;
    assert_eq!(
        is_on(&hub.snapshot().await.lights, &sofa),
        Some(false),
        "a poll {poll_delay:?} after the change reported the old state and the display jumped back to it"
    );

    // Once the change is no longer fresh, what the bridge reports is the truth.
    hub.events
        .next(
            "the sofa lamp shown on again, as the bridge reports",
            WAIT,
            |e| match e {
                HomeEvent::LightsUpdated(l) if is_on(l, &sofa) == Some(true) => Some(()),
                _ => None,
            },
        )
        .await;
    let back_after = hub.events.matched_at().duration_since(changed_at);
    assert!(
        back_after >= Duration::from_secs(3),
        "the bridge's state replaced the change after only {back_after:?}"
    );
}

/// Takes about 10 s: two regular polls, 5 s apart, have to notice the change.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bridge_that_stops_answering_goes_offline_and_comes_back() {
    let bridge = HueBridge::start().await;
    let mut hub = hub_with_hue("hue-offline", &bridge).spawn();
    hub.events.online(IntegrationApp::PhilipsHue).await;
    hub.events
        .lights("three reachable lights", WAIT, |l| {
            l.len() == 3 && l.iter().all(|l| l.reachable)
        })
        .await;

    hub.events.mark();
    bridge.set(|s| s.down = true);
    let status = hub
        .events
        .link(IntegrationApp::PhilipsHue, "Hue Offline", WAIT, |s| {
            matches!(s, LinkStatus::Offline(_))
        })
        .await;
    let LinkStatus::Offline(reason) = status else {
        unreachable!()
    };
    assert!(
        reason.contains("did not answer"),
        "the reason should say the bridge did not answer, got {reason:?}"
    );
    hub.events
        .lights("all three lights marked unreachable", WAIT, |l| {
            l.len() == 3 && l.iter().all(|l| !l.reachable)
        })
        .await;

    hub.events.mark();
    bridge.set(|s| s.down = false);
    hub.events.online(IntegrationApp::PhilipsHue).await;
    hub.events
        .lights("all three lights reachable again", WAIT, |l| {
            l.len() == 3 && l.iter().all(|l| l.reachable)
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_the_bridge_rejects_raises_a_notice_and_restores_the_real_state() {
    let bridge = HueBridge::start().await;
    bridge.set(|s| s.reject_puts = true);
    let mut hub = hub_with_hue("hue-put-fails", &bridge).spawn();
    let sofa = hue_id(SOFA);
    hub.events
        .lights("the sofa lamp on", WAIT, |l| is_on(l, &sofa) == Some(true))
        .await;

    hub.send_marked(HomeCommand::ToggleLight { id: sofa.clone() });
    hub.events
        .next("the sofa lamp shown off at once", WAIT, |e| match e {
            HomeEvent::LightsUpdated(l) if is_on(l, &sofa) == Some(false) => Some(()),
            _ => None,
        })
        .await;
    let message = hub.events.notice("Light did not respond", WAIT).await;
    assert!(
        message.contains("Sofa lamp") && message.contains("communication issues"),
        "the notice should name the light and pass on the bridge's reason, got {message:?}"
    );
    let noticed_at = hub.events.matched_at();

    // The real state is asked for straight away, not at the next regular poll.
    let put = bridge
        .wait_for_put("the rejected change", SOFA, |_| true)
        .await;
    let refetch = bridge
        .http
        .wait_for(
            "a GET of the lights after the rejected change",
            WAIT,
            |all| {
                all.iter()
                    .find(|r| {
                        r.request.is("GET", "/clip/v2/resource/light")
                            && r.started >= put.finished.unwrap()
                    })
                    .cloned()
            },
        )
        .await;
    let waited = refetch.started.duration_since(put.finished.unwrap());
    assert!(
        waited < Duration::from_millis(1500),
        "the lights should be asked for again promptly after a failed change, it took {waited:?}"
    );

    hub.events
        .lights("the sofa lamp shown on again", WAIT, |l| {
            is_on(l, &sofa) == Some(true)
        })
        .await;
    let restored = hub.events.matched_at().duration_since(noticed_at);
    assert!(
        restored < Duration::from_secs(2),
        "the real state should be back within 2 s of the notice, it took {restored:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn room_power_all_off_reaches_every_light_and_a_named_room_only_its_own() {
    let bridge = HueBridge::start().await;
    let mut hub = hub_with_hue("hue-room-power", &bridge).spawn();
    hub.events
        .lights("the lights", WAIT, |l| l.len() == 3)
        .await;

    hub.send_marked(HomeCommand::SetRoomPower {
        room: "All".to_string(),
        on: false,
    });
    for rid in [SOFA, SPOT, READING] {
        let put = bridge
            .wait_for_put("an off for every light", rid, |_| true)
            .await;
        assert_eq!(
            put.request.json(),
            json!({ "on": { "on": false } }),
            "{rid}"
        );
    }
    hub.events
        .lights("every light shown off", WAIT, |l| l.iter().all(|l| !l.on))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(bridge.puts().len(), 3, "one change per light");

    hub.send_marked(HomeCommand::SetRoomPower {
        room: "Living room".to_string(),
        on: true,
    });
    bridge
        .wait_for_put("the sofa lamp switched on", SOFA, |body| {
            body["on"]["on"].as_bool() == Some(true)
        })
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let puts = bridge.puts();
    assert_eq!(
        puts.len(),
        4,
        "only the light in the living room may be switched on, the bridge received {:?}",
        puts.iter()
            .map(|p| format!("{} {}", p.request.path, p.request.body))
            .collect::<Vec<_>>()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn commands_for_unknown_lights_are_ignored() {
    let bridge = HueBridge::start().await;
    let mut hub = hub_with_hue("hue-unknown-light", &bridge).spawn();
    hub.events
        .lights("the lights", WAIT, |l| l.len() == 3)
        .await;

    hub.events.mark();
    hub.send(HomeCommand::ToggleLight {
        id: "hue:no-such-light".to_string(),
    });
    hub.send(HomeCommand::SetLightBrightness {
        id: "wiz:ffffffffffff".to_string(),
        brightness: 50,
    });
    hub.send(HomeCommand::SetLightRgb {
        id: String::new(),
        rgb: [1, 2, 3],
    });
    hub.send(HomeCommand::SetRoomPower {
        room: "No such room".to_string(),
        on: true,
    });
    // The hub still answers, and nothing was sent anywhere.
    let snapshot = hub.snapshot().await;
    assert_eq!(snapshot.lights.len(), 3);
    assert!(bridge.puts().is_empty());
}

// ---- WiZ ------------------------------------------------------------------------------------

const DESK_MAC: &str = "a8bb50a1b2c3";

async fn bulb_on(ip: &str, mac: &str) -> FakeBulb {
    FakeBulb::start(ip, mac).await.unwrap_or_else(|err| {
        panic!(
            "could not listen on {ip}:38899 for a stand-in WiZ bulb ({err}). The hub always \
             talks to WiZ bulbs on port 38899, so this test needs that port on a loopback address."
        )
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn saved_wiz_bulb_is_shown_with_its_saved_name_and_can_be_switched() {
    let bulb = bulb_on("127.0.0.31", DESK_MAC).await;
    let mut hub = HubSetup::new("wiz-start")
        .account(IntegrationApp::Wiz, "WiZ Lights", "This Wi-Fi network")
        .wiz_bulb(DESK_MAC, &bulb.ip, "Desk lamp", "Office")
        .spawn();
    let id = format!("wiz:{DESK_MAC}");

    hub.events.online(IntegrationApp::Wiz).await;
    let lights = hub
        .events
        .lights("the desk lamp, reachable", WAIT, |l| {
            l.iter().any(|l| l.id == id && l.reachable)
        })
        .await;
    assert_eq!(lights.len(), 1);
    let desk = light(&lights, &id);
    assert_eq!(
        (desk.name.as_str(), desk.room.as_str()),
        ("Desk lamp", "Office")
    );
    assert_eq!(desk.backend, LightBackend::Wiz);
    assert!(desk.on);
    assert_eq!(desk.brightness, 72);
    assert_eq!(desk.color_temp_kelvin, 3000);

    hub.send_marked(HomeCommand::ToggleLight { id: id.clone() });
    hub.events
        .lights("the desk lamp shown off", WAIT, |l| {
            is_on(l, &id) == Some(false)
        })
        .await;
    let sent = bulb
        .wait_for("setPilot", WAIT, |r| r["method"] == "setPilot")
        .await;
    assert_eq!(sent["params"], json!({ "state": false }));

    hub.send_marked(HomeCommand::SetLightBrightness {
        id: id.clone(),
        brightness: 35,
    });
    let sent = bulb
        .wait_for("setPilot with dimming 35", WAIT, |r| {
            r["method"] == "setPilot" && r["params"]["dimming"] == 35
        })
        .await;
    assert_eq!(sent["params"], json!({ "state": true, "dimming": 35 }));
}

/// Takes about 21 s: bulbs are asked every 10 s and one missed answer is forgiven.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wiz_bulb_that_stops_answering_is_unreachable_after_two_missed_checks() {
    const MAC: &str = "a8bb50d4e5f6";
    let bulb = bulb_on("127.0.0.32", MAC).await;
    let mut hub = HubSetup::new("wiz-unreachable")
        .account(IntegrationApp::Wiz, "WiZ Lights", "This Wi-Fi network")
        .wiz_bulb(MAC, &bulb.ip, "Shelf", "Office")
        .spawn();
    let id = format!("wiz:{MAC}");
    hub.events
        .lights("the shelf light, reachable", WAIT, |l| {
            l.iter().any(|l| l.id == id && l.reachable)
        })
        .await;

    bulb.go_silent();
    let asked_before = bulb.received("getPilot").len();
    let unplugged_at = Instant::now();

    // Wait for the next check, which now goes unanswered (the hub gives a bulb 1.5 s), and
    // see that this one miss changes nothing on the display.
    bulb.wait_for_count("getPilot", asked_before + 1, Duration::from_secs(15))
        .await;
    hub.events.mark();
    hub.events
        .none_for(
            "an unreachable shelf light after a single missed check",
            Duration::from_millis(2500),
            |e| matches!(e, HomeEvent::LightsUpdated(l) if l.iter().any(|l| l.id == id && !l.reachable)),
        )
        .await;
    let after_first_miss = hub.snapshot().await.lights;
    assert!(
        light(&after_first_miss, &id).reachable,
        "one missed check should be forgiven, but the light was marked unreachable {:?} after it stopped answering",
        unplugged_at.elapsed()
    );

    hub.events
        .lights(
            "the shelf light marked unreachable",
            Duration::from_secs(15),
            |l| l.iter().any(|l| l.id == id && !l.reachable),
        )
        .await;
    // With its only bulb silent, WiZ as a whole is reported as not reachable.
    let link = hub.snapshot().await.link(IntegrationApp::Wiz);
    assert!(
        matches!(link, LinkStatus::Offline(_)),
        "WiZ should be Offline once its only bulb is unreachable, it is {link:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn colour_temperature_and_colour_changes_reach_the_bridge_and_show_at_once() {
    use homeview_core::models::ColorMode;
    let bridge = HueBridge::start().await;
    let mut hub = hub_with_hue("hue-colour", &bridge).spawn();
    let spot = hue_id(SPOT);
    hub.events
        .lights("the lights", WAIT, |l| l.len() == 3)
        .await;

    // The hallway spot is off; choosing a white switches it on.
    hub.send_marked(HomeCommand::SetLightKelvin {
        id: spot.clone(),
        kelvin: 2700,
    });
    let shown = hub
        .events
        .lights("the spot shown warm white and on", WAIT, |l| {
            light(l, &spot).color_temp_kelvin == 2700
        })
        .await;
    assert!(light(&shown, &spot).on);
    assert_eq!(light(&shown, &spot).color_mode, ColorMode::Temperature);
    let put = bridge
        .wait_for_put("the colour temperature", SPOT, |body| {
            body.get("color_temperature").is_some()
        })
        .await;
    assert_eq!(
        put.request.json(),
        json!({ "on": { "on": true }, "color_temperature": { "mirek": 370 } })
    );

    // Values outside what lamps can show are brought into range (9000 K becomes 6500 K,
    // which is mirek 153, the coolest this lamp reports).
    hub.send_marked(HomeCommand::SetLightKelvin {
        id: spot.clone(),
        kelvin: 9000,
    });
    hub.events
        .lights("the spot shown at 6500 K", WAIT, |l| {
            light(l, &spot).color_temp_kelvin == 6500
        })
        .await;
    bridge
        .wait_for_put("the coolest white", SPOT, |body| {
            body["color_temperature"]["mirek"] == 153
        })
        .await;

    hub.send_marked(HomeCommand::SetLightRgb {
        id: spot.clone(),
        rgb: [255, 0, 0],
    });
    let shown = hub
        .events
        .lights("the spot shown red", WAIT, |l| {
            light(l, &spot).rgb == [255, 0, 0]
        })
        .await;
    assert_eq!(light(&shown, &spot).color_mode, ColorMode::Rgb);
    let put = bridge
        .wait_for_put("the colour", SPOT, |body| body.get("color").is_some())
        .await;
    let body = put.request.json();
    assert_eq!(body["on"], json!({ "on": true }));
    assert!(
        body.get("color_temperature").is_none(),
        "a colour replaces the white: {body}"
    );
    let (x, y) = (
        body["color"]["xy"]["x"].as_f64().unwrap(),
        body["color"]["xy"]["y"].as_f64().unwrap(),
    );
    assert!(
        x > 0.6 && y < 0.35,
        "red should be sent as a point in the red corner, got x={x} y={y}"
    );
}
