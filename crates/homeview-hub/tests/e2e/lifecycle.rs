//! Signing out, restarting on saved files, snapshots, and behaviour when things go wrong
//! around the edges.

use std::time::{Duration, Instant};

use homeview_core::accounts::{AccountStore, IntegrationApp};
use homeview_core::events::{HomeCommand, HomeEvent};
use homeview_core::setup::{FoundDevice, LinkStatus, SetupState};
use homeview_hub::HubPaths;

use crate::common::*;

const HUE: IntegrationApp = IntegrationApp::PhilipsHue;

fn sign_out(app: IntegrationApp) -> HomeCommand {
    HomeCommand::SignOutApp { app }
}

async fn signed_out_events(hub: &mut TestHub, app: IntegrationApp) {
    hub.events
        .accounts(&format!("AccountsUpdated without {app:?}"), WAIT, |s| {
            !s.is_connected(app)
        })
        .await;
    hub.events
        .link(app, &format!("{app:?} NotSetUp"), WAIT, |s| {
            *s == LinkStatus::NotSetUp
        })
        .await;
    // The setup pane is shown again straight away, so it gets a fresh code.
    hub.events
        .seen(
            &format!("a fresh pairing code for {app:?}"),
            WAIT,
            |e| match e {
                HomeEvent::PairingSessionUpdated(session) if session.app == app => Some(()),
                _ => None,
            },
        )
        .await;
    assert!(!hub.store().is_connected(app));
    assert!(
        !hub.accounts_file_text().contains(&format!("{app:?}")),
        "accounts.json still mentions {app:?}: {}",
        hub.accounts_file_text()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forgetting_everything_signs_every_family_out_and_leaves_no_key_or_id() {
    // Keys and an ID on disk, as a display that was set up and signed out of Spotify has.
    let mut hub = HubSetup::new("forget-everything")
        .secrets(homeview_core::secrets::Secrets {
            hue_app_key: Some("hue-key".into()),
            spotify_client_id: Some("client-id".into()),
            spotify_tokens: Some(homeview_core::secrets::OAuthTokens {
                access_token: "access".into(),
                refresh_token: "refresh".into(),
                expires_at_unix: 4_000_000_000,
            }),
        })
        .spawn();

    hub.send_marked(HomeCommand::ForgetEverything);
    hub.events
        .accounts("AccountsUpdated with nothing connected", WAIT, |s| {
            s.connected_count() == 0
        })
        .await;
    let secrets = hub
        .wait_for_secrets("nothing at all", WAIT, |s| {
            *s == homeview_core::secrets::Secrets::default()
        })
        .await;
    assert_eq!(
        secrets.spotify_client_id, None,
        "the Client ID is forgotten too"
    );
    assert_eq!(hub.store().connected_count(), 0);
}
/// Takes about 7 s: it watches longer than the 5 s between polls for a poll that must not come.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_out_of_hue_forgets_the_key_empties_the_lights_and_stops_polling() {
    let bridge = HueBridge::start().await;
    let mut hub = hub_with_hue("signout-hue", &bridge).spawn();
    hub.events.online(HUE).await;
    hub.events
        .lights("the lights", WAIT, |l| l.len() == 3)
        .await;

    hub.send_marked(sign_out(HUE));
    signed_out_events(&mut hub, HUE).await;
    hub.events
        .lights("an empty list of lights", WAIT, |l| l.is_empty())
        .await;
    hub.wait_for_secrets("the Hue key cleared", WAIT, |s| s.hue_app_key.is_none())
        .await;

    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = bridge.http.requests().len();
    tokio::time::sleep(Duration::from_millis(6500)).await;
    assert_eq!(
        bridge.http.requests().len(),
        before,
        "the bridge was still asked after signing out: {:?}",
        &bridge.http.summary()[before..]
    );
    let snapshot = hub.snapshot().await;
    assert!(snapshot.lights.is_empty());
    assert_eq!(snapshot.link(HUE), LinkStatus::NotSetUp);
}

/// Takes about 4 s (it watches for a status check that must not come).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_out_of_sonos_clears_now_playing_and_stops_polling() {
    let speaker = FakeSonos::start().await;
    let mut hub = with_sonos(HubSetup::new("signout-sonos"), &speaker).spawn();
    hub.events
        .sonos("the speaker online", WAIT, |s| s.online)
        .await;

    hub.send_marked(sign_out(IntegrationApp::Sonos));
    signed_out_events(&mut hub, IntegrationApp::Sonos).await;
    let state = hub
        .events
        .sonos("SonosUpdated with nothing playing", WAIT, |s| !s.online)
        .await;
    assert!(state.track_title.is_empty() && state.speaker_name.is_empty());
    assert_eq!(state.volume, 0);

    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = speaker.http.requests().len();
    tokio::time::sleep(Duration::from_millis(3500)).await;
    assert_eq!(
        speaker.http.requests().len(),
        before,
        "the speaker was still asked after signing out"
    );
    assert!(!hub.snapshot().await.sonos.online);
}

/// Takes about 5 s (it watches for a request that must not come).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_out_of_spotify_drops_the_tokens_but_keeps_the_client_id() {
    let spotify = FakeSpotify::start().await;
    let playback = spotify.playing_on("Kitchen", 35);
    spotify.set(|s| s.playback = Some(playback));
    let mut hub = with_spotify(HubSetup::new("signout-spotify"), &spotify)
        .secrets(spotify_secrets())
        .spawn();
    hub.events
        .spotify("the library", WAIT, |c| {
            c.authenticated && !c.playlists.is_empty()
        })
        .await;
    hub.events
        .sonos("Spotify's playback shown", WAIT, |s| s.online)
        .await;

    hub.send_marked(sign_out(IntegrationApp::Spotify));
    signed_out_events(&mut hub, IntegrationApp::Spotify).await;
    let catalog = hub
        .events
        .spotify("SpotifyUpdated signed out", WAIT, |c| !c.authenticated)
        .await;
    assert!(catalog.playlists.is_empty() && catalog.tracks.is_empty());
    assert!(catalog.account_label.is_empty());
    hub.events
        .sonos("now-playing emptied", WAIT, |s| {
            !s.online && s.track_title.is_empty()
        })
        .await;

    let secrets = hub
        .wait_for_secrets("the Spotify tokens cleared", WAIT, |s| {
            s.spotify_tokens.is_none()
        })
        .await;
    assert_eq!(
        secrets.spotify_client_id.as_deref(),
        Some(CLIENT_ID),
        "the client ID stays so it need not be typed again"
    );

    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = spotify.http.requests().len();
    tokio::time::sleep(Duration::from_millis(4500)).await;
    assert_eq!(
        spotify.http.requests().len(),
        before,
        "Spotify was still asked after signing out: {:?}",
        &spotify.http.summary()[before..]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_out_of_wiz_and_eufy_removes_their_devices() {
    let helper = FakeEufy::start().await;
    let mut hub = HubSetup::new("signout-wiz-eufy")
        .account(IntegrationApp::Wiz, "WiZ Lights", "This Wi-Fi network")
        // Nothing answers at this address; the bulb only needs to be saved.
        .wiz_bulb("a8bb50000009", "127.0.0.49", "Shelf", "Office")
        .account(IntegrationApp::Eufy, "Eufy Security", &helper.url)
        .spawn();
    hub.events
        .lights("the saved bulb", WAIT, |l| l.len() == 1)
        .await;
    hub.events
        .cameras("the helper's two devices", WAIT, |c| c.len() == 2)
        .await;

    hub.send_marked(sign_out(IntegrationApp::Wiz));
    signed_out_events(&mut hub, IntegrationApp::Wiz).await;
    hub.events
        .lights("an empty list of lights", WAIT, |l| l.is_empty())
        .await;
    assert!(
        hub.store().wiz_bulbs.is_empty(),
        "the saved bulbs are forgotten"
    );

    hub.send_marked(sign_out(IntegrationApp::Eufy));
    signed_out_events(&mut hub, IntegrationApp::Eufy).await;
    hub.events
        .cameras("an empty list of cameras", WAIT, |c| c.is_empty())
        .await;
    let snapshot = hub.snapshot().await;
    assert!(snapshot.lights.is_empty() && snapshot.cameras.is_empty());
}

/// Takes about 7 s: it waits for a regular poll to be under way before signing out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn answers_that_arrive_after_signing_out_are_dropped() {
    let bridge = HueBridge::start().await;
    bridge.set(|s| {
        s.get_delay = Duration::from_millis(800);
        s.put_delay = Duration::from_millis(800);
    });
    let mut hub = hub_with_hue("signout-in-flight", &bridge).spawn();
    hub.events.online(HUE).await;
    hub.events
        .lights("the lights", WAIT, |l| l.len() == 3)
        .await;

    // Sign out while a poll and a change are both on their way to the bridge.
    let polls = bridge.polls();
    bridge
        .http
        .wait_for("the next poll to be under way", WAIT, |all| {
            let begun = all
                .iter()
                .filter(|r| r.request.is("GET", "/clip/v2/resource/light"))
                .count();
            (begun > polls).then_some(())
        })
        .await;
    hub.send(HomeCommand::ToggleLight { id: hue_id(SOFA) });
    bridge
        .http
        .wait_for("the change to be under way", WAIT, |all| {
            all.iter().find(|r| r.request.method == "PUT").map(|_| ())
        })
        .await;
    hub.send_marked(sign_out(HUE));
    signed_out_events(&mut hub, HUE).await;
    hub.events
        .lights("an empty list of lights", WAIT, |l| l.is_empty())
        .await;

    hub.events.mark();
    hub.events
        .none_for(
            "lights, link changes or notices from answers that arrived after signing out",
            Duration::from_millis(2000),
            |e| match e {
                HomeEvent::LightsUpdated(l) => !l.is_empty(),
                HomeEvent::LinkStatusChanged { app: HUE, .. } => true,
                HomeEvent::Notice { .. } => true,
                HomeEvent::AccountsUpdated(store) => store.is_connected(HUE),
                _ => false,
            },
        )
        .await;
    let snapshot = hub.snapshot().await;
    assert!(snapshot.lights.is_empty());
    assert_eq!(snapshot.link(HUE), LinkStatus::NotSetUp);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn snapshot_request_republishes_lights_accounts_and_the_doorbell() {
    let bridge = HueBridge::start().await;
    let mut hub = hub_with_hue("snapshot", &bridge).spawn();
    hub.events.online(HUE).await;
    hub.events
        .lights("the lights", WAIT, |l| l.len() == 3)
        .await;

    // Nothing ringing.
    hub.send_marked(HomeCommand::RequestSnapshot);
    let snapshot = hub
        .events
        .seen("SnapshotReady", WAIT, |e| match e {
            HomeEvent::SnapshotReady(s) => Some((**s).clone()),
            _ => None,
        })
        .await;
    assert_eq!(snapshot.lights.len(), 3);
    assert!(light(&snapshot.lights, &hue_id(SOFA)).on);
    assert_eq!(snapshot.link(HUE), LinkStatus::Online);
    for app in [
        IntegrationApp::Spotify,
        IntegrationApp::Sonos,
        IntegrationApp::Eufy,
        IntegrationApp::Wiz,
    ] {
        assert_eq!(snapshot.link(app), LinkStatus::NotSetUp, "{app:?}");
    }
    assert!(!snapshot.sonos.online && !snapshot.spotify.authenticated);
    let store = hub
        .events
        .accounts("AccountsUpdated with the snapshot", WAIT, |_| true)
        .await;
    assert!(store.is_connected(HUE) && store.connected_count() == 1);
    hub.events
        .seen("DoorbellUpdated(None) with the snapshot", WAIT, |e| {
            matches!(e, HomeEvent::DoorbellUpdated(None)).then_some(())
        })
        .await;

    // While the doorbell rings, the snapshot carries the alert.
    hub.send(HomeCommand::TestDoorbell);
    hub.events
        .seen("DoorbellRang", WAIT, |e| {
            matches!(e, HomeEvent::DoorbellRang(_)).then_some(())
        })
        .await;
    hub.send_marked(HomeCommand::RequestSnapshot);
    hub.events
        .seen("SnapshotReady", WAIT, |e| {
            matches!(e, HomeEvent::SnapshotReady(_)).then_some(())
        })
        .await;
    hub.events
        .seen(
            "DoorbellUpdated(Some) with the snapshot",
            WAIT,
            |e| match e {
                HomeEvent::DoorbellUpdated(Some(alert)) => Some(alert.clone()),
                _ => None,
            },
        )
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hub_task_ends_when_the_command_channel_closes() {
    let mut hub = HubSetup::new("hub-ends").spawn();
    hub.events
        .seen("the first snapshot", WAIT, |e| {
            matches!(e, HomeEvent::SnapshotReady(_)).then_some(())
        })
        .await;

    // The test's sender is the only one the app would hold.
    drop(hub.bus.take());
    let ended = tokio::time::timeout(Duration::from_secs(5), &mut hub.task).await;
    assert!(
        ended.is_ok(),
        "the hub is documented to run until the command channel closes, but its task was still running 5 s after the last command sender was dropped"
    );
}

/// Takes about 3 s.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restarted_hub_comes_up_connected_from_the_saved_files() {
    let bridge = HueBridge::start().await;
    bridge.set(|s| s.accepted_keys.clear());
    let issued = bridge.state.lock().unwrap().issued_key.clone();
    let (discovery, base) = (bridge.discovery_url(), bridge.url());
    let endpoints = |e: &mut homeview_hub::HubEndpoints| {
        e.hue_discovery_url = discovery.clone();
        e.hue_base_url = Some(base.clone());
    };

    // First run: link the bridge.
    let mut first = HubSetup::new("restart").endpoints(endpoints).spawn();
    first.send_marked(HomeCommand::ChooseFoundDevice {
        app: HUE,
        device: FoundDevice {
            id: BRIDGE_ID.to_string(),
            name: "Hue Bridge".to_string(),
            address: BRIDGE_IP.to_string(),
            detail: BRIDGE_IP.to_string(),
        },
    });
    first.events.online(HUE).await;
    first
        .events
        .accounts("the light count saved", WAIT, |s| {
            s.get(HUE).is_some_and(|a| a.plan_or_detail == "3 lights")
        })
        .await;

    // Stop it the way the app does: by dropping the command sender.
    drop(first.bus.take());
    tokio::time::timeout(Duration::from_secs(5), &mut first.task)
        .await
        .expect("the first hub should end within 5 s of its command sender being dropped")
        .expect("the first hub's task should end cleanly");
    let link_attempts = bridge.link_attempts().len();
    let requests_before = bridge.http.requests().len();

    // Second run on the same two files, loaded the way the app loads them.
    let mut again = HubSetup::new("restart-second").endpoints(endpoints);
    again.paths = HubPaths {
        accounts: first.paths.accounts.clone(),
        secrets: first.paths.secrets.clone(),
    };
    again.store = AccountStore::load_or_seed(first.accounts_path(), false);
    assert!(
        again.store.is_connected(HUE),
        "accounts.json should hold the linked bridge: {}",
        first.accounts_file_text()
    );
    let mut second = again.spawn();
    second.events.online(HUE).await;
    let lights = second
        .events
        .lights("the bridge's lights", WAIT, |l| l.len() == 3)
        .await;
    assert!(light(&lights, &hue_id(SOFA)).reachable);

    assert_eq!(
        bridge.link_attempts().len(),
        link_attempts,
        "no new key may be asked for after a restart"
    );
    for request in &bridge.http.requests()[requests_before..] {
        assert_eq!(
            request.request.header("hue-application-key"),
            Some(issued.as_str()),
            "the saved key is used again"
        );
    }
    assert!(
        !second
            .events
            .since_mark()
            .iter()
            .any(|e| matches!(e, HomeEvent::SetupUpdated { .. })),
        "a restart must not go through setup again"
    );
    let started = Instant::now();
    let snapshot = second.snapshot().await;
    assert_eq!(
        snapshot.link(HUE),
        LinkStatus::Online,
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn files_that_cannot_be_written_do_not_stop_the_hub() {
    let bridge = HueBridge::start().await;
    let (discovery, base) = (bridge.discovery_url(), bridge.url());
    let mut setup = HubSetup::new("unwritable").endpoints(|e| {
        e.hue_discovery_url = discovery;
        e.hue_base_url = Some(base);
    });
    // A file where the hub expects a directory: every save fails.
    let blocker = setup.dir.path.join("blocker");
    std::fs::write(&blocker, "not a directory").unwrap();
    setup.paths = HubPaths {
        accounts: Some(blocker.join("accounts.json")),
        secrets: Some(blocker.join("secrets.json")),
    };
    let mut hub = setup.spawn();

    hub.send_marked(HomeCommand::ChooseFoundDevice {
        app: HUE,
        device: FoundDevice {
            id: BRIDGE_ID.to_string(),
            name: "Hue Bridge".to_string(),
            address: BRIDGE_IP.to_string(),
            detail: BRIDGE_IP.to_string(),
        },
    });
    hub.events.online(HUE).await;
    hub.events
        .setup(HUE, "SetupUpdated { Idle }", WAIT, |s| {
            *s == SetupState::Idle
        })
        .await;
    hub.events
        .lights("the lights", WAIT, |l| l.len() == 3)
        .await;
    assert!(
        hub.store().is_connected(HUE),
        "the account is kept in memory"
    );

    // It keeps working for this run.
    hub.send(HomeCommand::ToggleLight { id: hue_id(SOFA) });
    bridge.wait_for_put("the toggle", SOFA, |_| true).await;
    hub.send_marked(sign_out(HUE));
    hub.events
        .link(HUE, "Hue NotSetUp", WAIT, |s| *s == LinkStatus::NotSetUp)
        .await;
    assert!(hub.snapshot().await.lights.is_empty());
}

/// Takes about 6 s: one regular poll of the bridge has to pass.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unchanged_lights_are_not_republished_on_every_poll() {
    let bridge = HueBridge::start().await;
    let mut hub = hub_with_hue("lights-quiet", &bridge).spawn();
    hub.events.online(HUE).await;
    hub.events
        .lights("the lights", WAIT, |l| l.len() == 3)
        .await;
    hub.events
        .accounts("the light count saved", WAIT, |s| {
            s.get(HUE).is_some_and(|a| a.plan_or_detail == "3 lights")
        })
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    hub.events.mark();
    let polls = bridge.polls();
    bridge
        .http
        .wait_for("the next regular poll", WAIT, |_| {
            (bridge.polls() > polls).then_some(())
        })
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    let repeats = hub
        .events
        .since_mark()
        .iter()
        .filter(|e| matches!(e, HomeEvent::LightsUpdated(_)))
        .count();
    assert_eq!(
        repeats, 0,
        "the bridge reported the same lights again, yet LightsUpdated was published {repeats} more times"
    );
}
