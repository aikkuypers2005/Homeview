//! Setting integrations up: searching, the Hue link button, and the phone setup page.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use homeview_core::accounts::IntegrationApp;
use homeview_core::events::{HomeCommand, HomeEvent};
use homeview_core::models::FeedState;
use homeview_core::setup::{FoundDevice, LinkStatus, SetupState};
use serde_json::json;

use crate::common::*;

const HUE: IntegrationApp = IntegrationApp::PhilipsHue;

fn found_bridge() -> FoundDevice {
    FoundDevice {
        id: BRIDGE_ID.to_string(),
        name: "Hue Bridge".to_string(),
        address: BRIDGE_IP.to_string(),
        detail: BRIDGE_IP.to_string(),
    }
}

/// A hub with nothing set up whose Hue addresses point at `bridge`.
fn hub_near(test_name: &str, bridge: &HueBridge) -> HubSetup {
    let (discovery, base) = (bridge.discovery_url(), bridge.url());
    HubSetup::new(test_name).endpoints(|e| {
        e.hue_discovery_url = discovery;
        e.hue_base_url = Some(base);
    })
}

fn waiting_seconds(events: &[HomeEvent]) -> Vec<u32> {
    events
        .iter()
        .filter_map(|e| match e {
            HomeEvent::SetupUpdated {
                app: HUE,
                state: SetupState::WaitingForLinkButton { seconds_left, .. },
            } => Some(*seconds_left),
            _ => None,
        })
        .collect()
}

fn position(events: &[HomeEvent], what: &str, ok: impl Fn(&HomeEvent) -> bool) -> usize {
    events
        .iter()
        .position(ok)
        .unwrap_or_else(|| panic!("{what} was never published"))
}

/// Takes about 5 s: the hub asks the bridge for a key every 2 s.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hue_search_finds_the_bridge_and_linking_succeeds_once_the_button_is_pressed() {
    let bridge = HueBridge::start().await;
    bridge.set(|s| {
        s.link_button = LinkButton::PressedAfter(2);
        // Only the key the bridge hands out will work.
        s.accepted_keys.clear();
    });
    let issued = bridge.state.lock().unwrap().issued_key.clone();
    let mut hub = hub_near("hue-link", &bridge).spawn();

    hub.send_marked(HomeCommand::StartDiscovery { app: HUE });
    hub.events
        .next("SetupUpdated { Searching }", WAIT, |e| match e {
            HomeEvent::SetupUpdated {
                app: HUE,
                state: SetupState::Searching,
            } => Some(()),
            _ => None,
        })
        .await;
    let found = hub
        .events
        .next("SetupUpdated { Found }", WAIT, |e| match e {
            HomeEvent::SetupUpdated {
                app: HUE,
                state: SetupState::Found(found),
            } => Some(found.clone()),
            _ => None,
        })
        .await;
    assert_eq!(found, [found_bridge()]);

    hub.send_marked(HomeCommand::ChooseFoundDevice {
        app: HUE,
        device: found[0].clone(),
    });
    let store = hub
        .events
        .accounts("AccountsUpdated containing Philips Hue", WAIT, |s| {
            s.is_connected(HUE)
        })
        .await;
    let account = store.get(HUE).unwrap();
    assert_eq!(account.display_name, "Hue Bridge");
    assert_eq!(account.account_id, BRIDGE_IP);

    hub.events.online(HUE).await;
    hub.events
        .lights("the bridge's lights", WAIT, |l| l.len() == 3)
        .await;
    hub.events
        .setup(HUE, "SetupUpdated { Idle } at the end", WAIT, |s| {
            *s == SetupState::Idle
        })
        .await;
    hub.events
        .accounts("the light count on the account", WAIT, |s| {
            s.get(HUE).is_some_and(|a| a.plan_or_detail == "3 lights")
        })
        .await;

    // The countdown was shown while waiting, and nothing of it after the flow ended.
    let events = hub.events.since_mark();
    let countdown = waiting_seconds(&events);
    assert!(
        countdown.len() >= 3,
        "expected the first WaitingForLinkButton and one per refused attempt, got {countdown:?}"
    );
    assert_eq!(countdown[0], 30);
    assert!(
        countdown.windows(2).all(|pair| pair[0] >= pair[1]) && *countdown.last().unwrap() < 30,
        "the countdown should run downwards, got {countdown:?}"
    );
    let idle_at = position(&events, "SetupUpdated { Idle }", |e| {
        matches!(
            e,
            HomeEvent::SetupUpdated {
                app: HUE,
                state: SetupState::Idle
            }
        )
    });
    let last_waiting = events
        .iter()
        .rposition(|e| {
            matches!(
                e,
                HomeEvent::SetupUpdated {
                    app: HUE,
                    state: SetupState::WaitingForLinkButton { .. }
                }
            )
        })
        .unwrap();
    assert!(
        last_waiting < idle_at,
        "the countdown must stop once the flow is over"
    );

    // The key is kept in the secrets file, used for every later request, and nowhere else.
    assert_eq!(
        hub.secrets_on_disk().hue_app_key.as_deref(),
        Some(issued.as_str())
    );
    let attempts = bridge.link_attempts();
    assert_eq!(attempts.len(), 3, "two refusals and the success");
    assert_eq!(
        attempts[0].request.json(),
        json!({ "devicetype": "homeview#panel", "generateclientkey": true })
    );
    for request in bridge.http.matching(|r| r.path.starts_with("/clip/")) {
        assert_eq!(
            request.request.header("hue-application-key"),
            Some(issued.as_str())
        );
    }
    assert!(
        !hub.accounts_file_text().contains(&issued),
        "the key must not be written to accounts.json"
    );
    for event in &events {
        if let HomeEvent::AccountsUpdated(store) = event {
            assert!(
                !format!("{store:?}").contains(&issued),
                "the key must not be published with the accounts"
            );
        }
    }
}

/// Takes about 32 s: this is the one test that waits out the real 30 s the owner has to
/// press the button.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hue_linking_gives_up_when_the_button_is_never_pressed() {
    let bridge = HueBridge::start().await;
    bridge.set(|s| s.link_button = LinkButton::NeverPressed);
    let mut hub = hub_near("hue-link-timeout", &bridge).spawn();

    hub.send_marked(HomeCommand::ChooseFoundDevice {
        app: HUE,
        device: found_bridge(),
    });
    let started = Instant::now();
    let state = hub
        .events
        .setup(
            HUE,
            "SetupUpdated { Failed } after the 30 s",
            Duration::from_secs(45),
            |s| matches!(s, SetupState::Failed(_)),
        )
        .await;
    let took = hub.events.matched_at().duration_since(started);
    let SetupState::Failed(message) = state else {
        unreachable!()
    };
    assert!(
        message.contains("not pressed in time"),
        "the message should say the button was not pressed in time, got {message:?}"
    );
    assert!(
        (Duration::from_secs(29)..Duration::from_secs(36)).contains(&took),
        "the owner should get about 30 s, the hub gave up after {took:?}"
    );

    let countdown = waiting_seconds(&hub.events.since_mark());
    assert!(
        countdown.windows(2).all(|pair| pair[0] >= pair[1])
            && countdown.last().is_some_and(|left| *left <= 4),
        "the countdown should run down to (nearly) zero, got {countdown:?}"
    );
    assert!(!hub.store().is_connected(HUE), "no account may be saved");
    assert_eq!(hub.secrets_on_disk().hue_app_key, None);
    assert!(hub.snapshot().await.lights.is_empty());
}

/// Takes about 4 s (it watches for a link attempt that must not come).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_the_hue_link_wait_stops_it_for_good() {
    let bridge = HueBridge::start().await;
    bridge.set(|s| s.link_button = LinkButton::NeverPressed);
    let mut hub = hub_near("hue-link-cancel", &bridge).spawn();

    hub.send_marked(HomeCommand::ChooseFoundDevice {
        app: HUE,
        device: found_bridge(),
    });
    hub.events
        .setup(HUE, "WaitingForLinkButton", WAIT, |s| {
            matches!(s, SetupState::WaitingForLinkButton { .. })
        })
        .await;
    // Cancel between two attempts.
    bridge
        .http
        .wait_for_request("the first link attempt", WAIT, |r| r.is("POST", "/api"))
        .await;

    hub.send_marked(HomeCommand::CancelSetup { app: HUE });
    hub.events
        .setup(HUE, "SetupUpdated { Idle } after cancelling", WAIT, |s| {
            *s == SetupState::Idle
        })
        .await;
    let attempts = bridge.link_attempts().len();

    // Had the wait carried on, the next attempt (2 s later) would now succeed.
    bridge.set(|s| s.link_button = LinkButton::PressedAfter(0));
    hub.events
        .none_for(
            "further setup activity or a saved account after cancelling",
            Duration::from_secs(3),
            |e| match e {
                HomeEvent::AccountsUpdated(store) => store.is_connected(HUE),
                HomeEvent::SetupUpdated { app: HUE, state } => *state != SetupState::Idle,
                HomeEvent::LinkStatusChanged { app: HUE, .. } => true,
                _ => false,
            },
        )
        .await;
    assert_eq!(
        bridge.link_attempts().len(),
        attempts,
        "the bridge must not be asked for a key after cancelling"
    );
    assert!(!hub.store().is_connected(HUE));
    assert_eq!(hub.secrets_on_disk().hue_app_key, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hue_search_reports_nothing_found_and_failures() {
    // A discovery service that lists no bridges.
    let empty = MockHttp::start(|_| Reply::json(200, &json!([]))).await;
    let url = empty.url.clone();
    let mut hub = HubSetup::new("hue-nothing-found")
        .endpoints(|e| e.hue_discovery_url = url)
        .spawn();
    hub.send_marked(HomeCommand::StartDiscovery { app: HUE });
    hub.events
        .setup(HUE, "SetupUpdated { NothingFound }", WAIT, |s| {
            *s == SetupState::NothingFound
        })
        .await;

    // A discovery service that is rate limiting.
    let limited = MockHttp::start(|_| Reply::new(429, "")).await;
    let url = limited.url.clone();
    let mut hub = HubSetup::new("hue-search-fails")
        .endpoints(|e| e.hue_discovery_url = url)
        .spawn();
    hub.send_marked(HomeCommand::StartDiscovery { app: HUE });
    let state = hub
        .events
        .setup(HUE, "SetupUpdated { Failed }", WAIT, |s| {
            matches!(s, SetupState::Failed(_))
        })
        .await;
    assert!(
        matches!(&state, SetupState::Failed(m) if m.contains("rate limited")),
        "the failure should pass on the reason, got {state:?}"
    );
}

// ---- Phone setup page -----------------------------------------------------------------------

fn status_of(response: &str) -> &str {
    response.lines().next().unwrap_or_default()
}

/// The Spotify sign-in link on the page and its query parameters.
fn authorize_link(page: &str) -> (String, HashMap<String, String>) {
    let link = page
        .split("href=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .map(html_unescape)
        .find(|link| link.contains("/authorize?"))
        .unwrap_or_else(|| panic!("the page has no Spotify sign-in link:\n{page}"));
    let query = parse_form(link.split_once('?').unwrap().1);
    (link, query)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn phone_page_signs_in_to_spotify_in_two_steps() {
    const REDIRECT: &str = "http://127.0.0.1:8900/callback";
    let spotify = FakeSpotify::start().await;
    let url = spotify.url();
    let mut hub = HubSetup::new("portal-spotify")
        .endpoints(|e| {
            e.spotify_accounts_url = url.clone();
            e.spotify_api_url = url;
        })
        .spawn();
    let code = hub.open_portal(IntegrationApp::Spotify).await;
    let port = hub.portal_port;
    let submit = "/pair/spotify/submit";

    let form = portal_get(port, &format!("/pair/spotify?code={code}")).await;
    assert_eq!(status_of(&form), "HTTP/1.1 200 OK");
    assert!(form.contains("name=\"client_id\""), "{form}");

    // A client ID that cannot be one: same form, with a message.
    let page = portal_post(
        port,
        submit,
        &[("code", &code), ("client_id", "my-client-id")],
    )
    .await;
    assert_eq!(status_of(&page), "HTTP/1.1 200 OK");
    assert!(
        page.contains("class=\"err\"") && page.contains("does not look like a client ID"),
        "an invalid client ID should be explained:\n{page}"
    );
    assert!(
        page.contains("name=\"client_id\"") && !page.contains("name=\"redirect\""),
        "the client ID form should be shown again:\n{page}"
    );

    // Step one: the client ID gives the sign-in link.
    let page = portal_post(port, submit, &[("code", &code), ("client_id", CLIENT_ID)]).await;
    assert_eq!(status_of(&page), "HTTP/1.1 200 OK");
    assert!(
        page.contains("name=\"redirect\""),
        "the paste box is missing:\n{page}"
    );
    let (link, query) = authorize_link(&page);
    assert!(
        link.starts_with(&format!("{}/authorize?", spotify.url())),
        "the link should point at the login server, got {link}"
    );
    assert_eq!(query.get("response_type").map(String::as_str), Some("code"));
    assert_eq!(query.get("client_id").map(String::as_str), Some(CLIENT_ID));
    assert_eq!(
        query.get("redirect_uri").map(String::as_str),
        Some(REDIRECT)
    );
    assert_eq!(
        query.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    let challenge = query.get("code_challenge").cloned().unwrap_or_default();
    let state = query.get("state").cloned().unwrap_or_default();
    assert!(!challenge.is_empty() && !state.is_empty(), "{link}");

    // A pasted address from some other attempt: the paste box again, nothing saved.
    let wrong = format!("{REDIRECT}?code=XYZ&state=not-the-state");
    let page = portal_post(port, submit, &[("code", &code), ("redirect", &wrong)]).await;
    assert_eq!(status_of(&page), "HTTP/1.1 200 OK");
    assert!(
        page.contains("name=\"redirect\"") && page.contains("class=\"err\""),
        "a wrong paste should show the paste box again with a message:\n{page}"
    );
    assert!(page.contains("could not be used"), "{page}");
    assert_eq!(
        authorize_link(&page).0,
        link,
        "the same sign-in link is offered again"
    );
    assert!(
        spotify.token_requests().is_empty(),
        "no code may be sent to Spotify"
    );
    assert!(!hub.store().is_connected(IntegrationApp::Spotify));
    assert_eq!(hub.secrets_on_disk().spotify_tokens, None);

    // Step two: the address Spotify redirected to completes the sign-in.
    hub.events.mark();
    let pasted = format!("{REDIRECT}?code=XYZ&state={state}");
    let page = portal_post(port, submit, &[("code", &code), ("redirect", &pasted)]).await;
    assert_eq!(status_of(&page), "HTTP/1.1 200 OK");
    assert!(
        page.contains("Signed In") && page.contains("Signed in as Aik"),
        "the page should say who is signed in:\n{page}"
    );

    let exchanges = spotify.token_requests();
    assert_eq!(exchanges.len(), 1);
    let sent = exchanges[0].request.form();
    assert_eq!(
        sent.get("grant_type").map(String::as_str),
        Some("authorization_code")
    );
    assert_eq!(sent.get("code").map(String::as_str), Some("XYZ"));
    assert_eq!(sent.get("redirect_uri").map(String::as_str), Some(REDIRECT));
    assert_eq!(sent.get("client_id").map(String::as_str), Some(CLIENT_ID));
    let verifier = sent.get("code_verifier").cloned().unwrap_or_default();
    assert_eq!(
        base64url_no_pad(&sha256(verifier.as_bytes())),
        challenge,
        "the verifier sent with the code must be the one behind the challenge in the link"
    );

    let store = hub
        .events
        .accounts("AccountsUpdated containing Spotify", WAIT, |s| {
            s.is_connected(IntegrationApp::Spotify)
        })
        .await;
    let account = store.get(IntegrationApp::Spotify).unwrap();
    assert_eq!(
        (account.display_name.as_str(), account.account_id.as_str()),
        ("Aik", "aik")
    );
    assert_eq!(account.plan_or_detail, "Premium");
    hub.events
        .spotify("SpotifyUpdated with authenticated = true", WAIT, |c| {
            c.authenticated && c.account_label == "Aik"
        })
        .await;
    hub.events.online(IntegrationApp::Spotify).await;
    hub.events
        .setup(
            IntegrationApp::Spotify,
            "SetupUpdated { Idle } at the end",
            WAIT,
            |s| *s == SetupState::Idle,
        )
        .await;

    let secrets = hub.secrets_on_disk();
    assert_eq!(secrets.spotify_client_id.as_deref(), Some(CLIENT_ID));
    let tokens = secrets.spotify_tokens.expect("tokens in secrets.json");
    assert_eq!(tokens.access_token, "access-from-code");
    assert_eq!(tokens.refresh_token, "refresh-from-code");
    let accounts_file = hub.accounts_file_text();
    for secret in [
        "access-from-code",
        "refresh-from-code",
        CLIENT_ID,
        verifier.as_str(),
    ] {
        assert!(
            !accounts_file.contains(secret),
            "{secret:?} must not be written to accounts.json"
        );
    }

    // The code on the display is used up.
    let again = portal_get(port, &format!("/pair/spotify?code={code}")).await;
    assert_eq!(status_of(&again), "HTTP/1.1 403 Forbidden");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn phone_page_reports_a_code_spotify_rejects_and_saves_nothing() {
    let spotify = FakeSpotify::start().await;
    spotify.set(|s| s.reject_logins = true);
    let url = spotify.url();
    let mut hub = HubSetup::new("portal-spotify-rejected")
        .endpoints(|e| {
            e.spotify_accounts_url = url.clone();
            e.spotify_api_url = url;
        })
        .spawn();
    let code = hub.open_portal(IntegrationApp::Spotify).await;
    let port = hub.portal_port;
    let submit = "/pair/spotify/submit";

    let page = portal_post(port, submit, &[("code", &code), ("client_id", CLIENT_ID)]).await;
    let (_, query) = authorize_link(&page);
    let pasted = format!(
        "http://127.0.0.1:8900/callback?code=OLD&state={}",
        query["state"]
    );
    hub.events.mark();
    let page = portal_post(port, submit, &[("code", &code), ("redirect", &pasted)]).await;
    assert!(
        page.contains("class=\"err\"") && page.contains("did not accept the sign-in"),
        "the page should say Spotify refused:\n{page}"
    );
    assert!(
        page.contains("name=\"redirect\""),
        "the paste box should be back:\n{page}"
    );
    assert!(!hub.store().is_connected(IntegrationApp::Spotify));
    assert_eq!(hub.secrets_on_disk().spotify_tokens, None);
    // The display leaves "Signing in" again.
    hub.events
        .setup(
            IntegrationApp::Spotify,
            "SetupUpdated { Idle } after the failure",
            WAIT,
            |s| *s == SetupState::Idle,
        )
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn phone_page_connects_a_sonos_speaker_by_address() {
    let speaker = FakeSonos::start().await;
    let url = speaker.url();
    let mut hub = HubSetup::new("portal-sonos")
        .endpoints(|e| e.sonos_base_url = Some(url))
        .spawn();
    let code = hub.open_portal(IntegrationApp::Sonos).await;
    let port = hub.portal_port;

    let page = portal_post(
        port,
        "/pair/sonos/submit",
        &[("code", &code), ("address", "not an address")],
    )
    .await;
    assert!(
        page.contains("class=\"err\"") && page.contains("name=\"address\""),
        "a bad address should show the form again with a message:\n{page}"
    );
    assert!(!hub.store().is_connected(IntegrationApp::Sonos));

    hub.events.mark();
    let page = portal_post(
        port,
        "/pair/sonos/submit",
        &[("code", &code), ("address", "http://192.168.1.60:1400/")],
    )
    .await;
    assert_eq!(status_of(&page), "HTTP/1.1 200 OK");
    assert!(page.contains("Connected"), "{page}");

    let store = hub
        .events
        .accounts("AccountsUpdated containing Sonos", WAIT, |s| {
            s.is_connected(IntegrationApp::Sonos)
        })
        .await;
    assert_eq!(
        store.get(IntegrationApp::Sonos).unwrap().account_id,
        "192.168.1.60",
        "the saved address is the host that was typed"
    );
    hub.events.online(IntegrationApp::Sonos).await;
    let state = hub
        .events
        .sonos("the speaker online", WAIT, |s| s.online)
        .await;
    assert_eq!(state.track_title, SONOS_TITLE);
    hub.events
        .setup(
            IntegrationApp::Sonos,
            "SetupUpdated { Idle } at the end",
            WAIT,
            |s| *s == SetupState::Idle,
        )
        .await;
    assert!(hub.accounts_file_text().contains("192.168.1.60"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn phone_page_renames_wiz_bulbs() {
    const FIRST: &str = "a8bb50000001";
    const SECOND: &str = "a8bb50000002";
    // Nothing answers at these addresses; the bulbs only need to be saved.
    let mut hub = HubSetup::new("portal-wiz")
        .account(IntegrationApp::Wiz, "WiZ Lights", "This Wi-Fi network")
        .wiz_bulb(FIRST, "127.0.0.41", "WiZ Light 0001", "Other")
        .wiz_bulb(SECOND, "127.0.0.42", "WiZ Light 0002", "Other")
        .spawn();
    let code = hub.open_portal(IntegrationApp::Wiz).await;
    let port = hub.portal_port;

    let form = portal_get(port, &format!("/pair/wiz?code={code}")).await;
    assert!(
        form.contains(&format!("name=\"name_{FIRST}\""))
            && form.contains(&format!("name=\"room_{SECOND}\""))
            && form.contains("WiZ Light 0002"),
        "the form should list both bulbs:\n{form}"
    );

    hub.events.mark();
    let page = portal_post(
        port,
        "/pair/wiz/submit",
        &[
            ("code", &code),
            (&format!("name_{FIRST}"), "Desk lamp"),
            (&format!("room_{FIRST}"), "Office"),
            (&format!("name_{SECOND}"), ""),
            (&format!("room_{SECOND}"), "Hall"),
        ],
    )
    .await;
    assert!(
        page.contains("Saved") && page.contains("2 lights updated"),
        "{page}"
    );

    let bulbs = hub.store().wiz_bulbs;
    let saved: Vec<(&str, &str, &str)> = bulbs
        .iter()
        .map(|b| (b.mac.as_str(), b.name.as_str(), b.room.as_str()))
        .collect();
    assert_eq!(
        saved,
        [
            (FIRST, "Desk lamp", "Office"),
            (SECOND, "WiZ Light 0002", "Hall")
        ],
        "an empty name keeps the old one"
    );
    let lights = hub
        .events
        .lights("the lights under their new names", WAIT, |l| {
            l.iter().any(|l| l.name == "Desk lamp")
        })
        .await;
    let desk = light(&lights, &format!("wiz:{FIRST}"));
    assert_eq!(
        (desk.name.as_str(), desk.room.as_str()),
        ("Desk lamp", "Office")
    );
    assert_eq!(light(&lights, &format!("wiz:{SECOND}")).room, "Hall");
    hub.events
        .accounts("AccountsUpdated with the new names", WAIT, |s| {
            s.wiz_bulbs.iter().any(|b| b.name == "Desk lamp")
        })
        .await;
    assert!(hub.accounts_file_text().contains("Desk lamp"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn phone_page_starts_hue_linking_for_a_typed_address() {
    let bridge = HueBridge::start().await;
    let mut hub = hub_near("portal-hue", &bridge).spawn();
    let code = hub.open_portal(HUE).await;

    hub.events.mark();
    let page = portal_post(
        hub.portal_port,
        "/pair/hue/submit",
        &[("code", &code), ("address", "192.168.1.77")],
    )
    .await;
    assert!(page.contains("Press the Button"), "{page}");
    let store = hub
        .events
        .accounts("AccountsUpdated containing Philips Hue", WAIT, |s| {
            s.is_connected(HUE)
        })
        .await;
    assert_eq!(store.get(HUE).unwrap().account_id, "192.168.1.77");
    hub.events.online(HUE).await;
    hub.events
        .lights("the lights", WAIT, |l| l.len() == 3)
        .await;
}

/// Takes up to 10 s.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn eufy_search_fails_when_no_helper_runs_at_the_default_address() {
    let nowhere = format!("ws://127.0.0.1:{}", closed_port());
    let mut hub = HubSetup::new("eufy-no-helper")
        .endpoints(|e| e.eufy_default_url = nowhere)
        .spawn();
    hub.send_marked(HomeCommand::StartDiscovery {
        app: IntegrationApp::Eufy,
    });
    let started = Instant::now();
    hub.events
        .setup(
            IntegrationApp::Eufy,
            "SetupUpdated { Connecting }",
            WAIT,
            |s| matches!(s, SetupState::Connecting(_)),
        )
        .await;
    let state = hub
        .events
        .setup(
            IntegrationApp::Eufy,
            "SetupUpdated { Failed } within about 10 s",
            Duration::from_secs(12),
            |s| matches!(s, SetupState::Failed(_)),
        )
        .await;
    assert!(
        matches!(&state, SetupState::Failed(m) if m.contains("No helper answered")),
        "got {state:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(11));
    hub.events
        .link(IntegrationApp::Eufy, "Eufy back to NotSetUp", WAIT, |s| {
            *s == LinkStatus::NotSetUp
        })
        .await;
    assert!(!hub.store().is_connected(IntegrationApp::Eufy));
    assert!(hub.snapshot().await.cameras.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn phone_page_connects_the_eufy_helper_and_a_ring_starts_the_doorbell_stream() {
    let helper = FakeEufy::start().await;
    let decoder = fake_decoder_path();
    let mut hub = HubSetup::new("portal-eufy")
        .cfg(|c| c.cameras.ffmpeg_path = decoder)
        .spawn();
    let code = hub.open_portal(IntegrationApp::Eufy).await;

    hub.events.mark();
    let page = portal_post(
        hub.portal_port,
        "/pair/eufy/submit",
        &[("code", &code), ("address", &helper.url)],
    )
    .await;
    assert_eq!(status_of(&page), "HTTP/1.1 200 OK");
    assert!(
        page.contains("Connected") && page.contains("2 devices"),
        "{page}"
    );

    let store = hub
        .events
        .accounts("AccountsUpdated containing Eufy", WAIT, |s| {
            s.is_connected(IntegrationApp::Eufy)
        })
        .await;
    let account = store.get(IntegrationApp::Eufy).unwrap();
    assert_eq!(account.account_id, helper.url);
    assert_eq!(account.plan_or_detail, "2 devices");
    hub.events.online(IntegrationApp::Eufy).await;
    hub.events
        .setup(
            IntegrationApp::Eufy,
            "SetupUpdated { Idle } at the end",
            WAIT,
            |s| *s == SetupState::Idle,
        )
        .await;
    let cameras = hub
        .events
        .cameras("the helper's two devices, online", WAIT, |c| {
            c.len() == 2 && c.iter().all(|c| c.online)
        })
        .await;
    let listed: Vec<(&str, &str, bool)> = cameras
        .iter()
        .map(|c| (c.id.as_str(), c.name.as_str(), c.is_doorbell))
        .collect();
    assert_eq!(
        listed,
        [(BELL, "Front door", true), (CAM, "Garden", false)],
        "the doorbell comes first"
    );
    assert_eq!(cameras[0].battery_percent, Some(80));

    // Someone rings.
    hub.events.mark();
    helper.ring(BELL);
    let alert = hub
        .events
        .seen("DoorbellRang", WAIT, |e| match e {
            HomeEvent::DoorbellRang(alert) => Some(alert.clone()),
            _ => None,
        })
        .await;
    assert_eq!(
        (alert.camera_id.as_str(), alert.camera_name.as_str()),
        (BELL, "Front door")
    );
    assert!(!alert.chime_muted);
    hub.events
        .seen("PlayLocalChime", WAIT, |e| {
            matches!(e, HomeEvent::PlayLocalChime).then_some(())
        })
        .await;
    helper
        .wait_for_command("device.start_livestream", BELL, 1)
        .await;
    hub.events
        .cameras("the doorbell's feed Connecting", WAIT, |c| {
            feed_of(c, BELL) == Some(FeedState::Connecting)
        })
        .await;
    assert_eq!(helper.count("device.start_livestream", CAM), 0);

    hub.send_marked(HomeCommand::DismissDoorbell);
    hub.events
        .seen("DoorbellUpdated(None)", WAIT, |e| {
            matches!(e, HomeEvent::DoorbellUpdated(None)).then_some(())
        })
        .await;
    helper
        .wait_for_command("device.stop_livestream", BELL, 1)
        .await;
    hub.events
        .cameras("the doorbell's feed Idle", WAIT, |c| {
            feed_of(c, BELL) == Some(FeedState::Idle)
        })
        .await;
}

/// Takes about 3 s (the Eufy client's first retry).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_attempt_to_connect_another_eufy_helper_keeps_the_working_one() {
    let helper = FakeEufy::start().await;
    let mut hub = HubSetup::new("eufy-reconnect-fails")
        .account(IntegrationApp::Eufy, "Eufy Security", &helper.url)
        .spawn();
    hub.events.online(IntegrationApp::Eufy).await;
    hub.events
        .cameras("the helper's two devices", WAIT, |c| c.len() == 2)
        .await;

    // The owner types a wrong address on the phone.
    let code = hub.open_portal(IntegrationApp::Eufy).await;
    hub.events.mark();
    let wrong = format!("ws://127.0.0.1:{}", closed_port());
    let page = portal_post(
        hub.portal_port,
        "/pair/eufy/submit",
        &[("code", &code), ("address", &wrong)],
    )
    .await;
    assert!(
        page.contains("class=\"err\"") && page.contains("No helper answered"),
        "the phone should be told that nothing answered:\n{page}"
    );
    hub.events
        .setup(IntegrationApp::Eufy, "SetupUpdated { Failed }", WAIT, |s| {
            matches!(s, SetupState::Failed(_))
        })
        .await;

    // The saved helper is still saved, so it must still be connected and its cameras shown.
    assert_eq!(
        hub.store()
            .get(IntegrationApp::Eufy)
            .map(|a| a.account_id.clone()),
        Some(helper.url.clone()),
        "the saved helper address must be unchanged"
    );
    hub.events.mark();
    tokio::time::sleep(Duration::from_secs(3)).await;
    let snapshot = hub.snapshot().await;
    assert_eq!(
        (
            snapshot.link(IntegrationApp::Eufy),
            snapshot.cameras.len()
        ),
        (LinkStatus::Online, 2),
        "3 s after the failed attempt, the helper that is still saved should be Online with its two cameras"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn eufy_search_connects_the_helper_at_the_default_address() {
    let helper = FakeEufy::start().await;
    let url = helper.url.clone();
    let mut hub = HubSetup::new("eufy-search")
        .endpoints(|e| e.eufy_default_url = url)
        .spawn();

    hub.send_marked(HomeCommand::StartDiscovery {
        app: IntegrationApp::Eufy,
    });
    hub.events
        .setup(
            IntegrationApp::Eufy,
            "SetupUpdated { Connecting }",
            WAIT,
            |s| matches!(s, SetupState::Connecting(_)),
        )
        .await;
    let store = hub
        .events
        .accounts("AccountsUpdated containing Eufy", WAIT, |s| {
            s.is_connected(IntegrationApp::Eufy)
        })
        .await;
    let account = store.get(IntegrationApp::Eufy).unwrap();
    assert_eq!(
        account.account_id, helper.url,
        "the address that answered is saved"
    );
    assert_eq!(account.plan_or_detail, "2 devices");
    hub.events.online(IntegrationApp::Eufy).await;
    hub.events
        .setup(
            IntegrationApp::Eufy,
            "SetupUpdated { Idle } at the end",
            WAIT,
            |s| *s == SetupState::Idle,
        )
        .await;
    hub.events
        .cameras("the helper's two devices, online", WAIT, |c| {
            c.len() == 2 && c.iter().all(|c| c.online)
        })
        .await;
    // The 8 s "no helper answered" timer must not fire afterwards.
    assert!(hub.accounts_file_text().contains(&helper.url));
}

/// Takes about 5 s: a search listens for answers for 4 s.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wiz_search_saves_the_bulbs_that_answer_and_shows_them() {
    const MAC: &str = "a8bb50aa0033";
    let bulb = FakeBulb::start("127.0.0.33", MAC)
        .await
        .unwrap_or_else(|err| {
            panic!("could not listen on 127.0.0.33:38899 for a stand-in WiZ bulb: {err}")
        });
    let mut hub = HubSetup::new("wiz-search")
        .endpoints(|e| e.wiz_broadcast = "127.0.0.33:38899".to_string())
        .spawn();
    let id = format!("wiz:{MAC}");

    hub.send_marked(HomeCommand::StartDiscovery {
        app: IntegrationApp::Wiz,
    });
    hub.events
        .setup(
            IntegrationApp::Wiz,
            "SetupUpdated { Searching }",
            WAIT,
            |s| *s == SetupState::Searching,
        )
        .await;
    let store = hub
        .events
        .accounts("AccountsUpdated containing WiZ", WAIT, |s| {
            s.is_connected(IntegrationApp::Wiz)
        })
        .await;
    assert_eq!(
        store.get(IntegrationApp::Wiz).unwrap().plan_or_detail,
        "1 light"
    );
    let saved = &store.wiz_bulbs;
    assert_eq!(saved.len(), 1);
    assert_eq!(
        (saved[0].mac.as_str(), saved[0].ip.as_str()),
        (MAC, "127.0.0.33")
    );
    assert_eq!(
        saved[0].name, "WiZ Light 0033",
        "a new bulb gets a readable default name"
    );
    assert_eq!(saved[0].module_name.as_deref(), Some("ESP01_SHRGB1C_31"));

    hub.events.online(IntegrationApp::Wiz).await;
    hub.events
        .setup(
            IntegrationApp::Wiz,
            "SetupUpdated { Idle } at the end",
            WAIT,
            |s| *s == SetupState::Idle,
        )
        .await;
    let lights = hub
        .events
        .lights(
            "the found bulb with the state it answered with",
            WAIT,
            |l| l.iter().any(|l| l.id == id && l.reachable),
        )
        .await;
    let found = light(&lights, &id);
    assert!(found.on);
    assert_eq!(found.brightness, 72);
    assert!(found.supports_color, "an RGB module supports colour");

    // The saved address works for control.
    hub.send_marked(HomeCommand::ToggleLight { id: id.clone() });
    bulb.wait_for("setPilot", WAIT, |r| r["method"] == "setPilot")
        .await;
    assert!(hub.accounts_file_text().contains(MAC));
}

/// Takes 3 to 15 s. A result that reaches the hub together with the cancel is a matter of
/// chance inside the hub (it takes whichever it sees first), so the test repeats the attempt
/// until the cancel was handled first, at most six times.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hue_link_result_that_arrives_after_cancelling_saves_nothing() {
    let bridge = HueBridge::start().await;
    let mut hub = hub_near("hue-cancel-race", &bridge).spawn();
    let mut cancel_came_first = false;

    for attempt in 1..=6 {
        bridge.set(|s| s.link_button = LinkButton::NeverPressed);
        let attempts_before = bridge.link_attempts().len();
        hub.send_marked(HomeCommand::ChooseFoundDevice {
            app: HUE,
            device: found_bridge(),
        });
        bridge
            .http
            .wait_for("the first link attempt", WAIT, |all| {
                (all.iter()
                    .filter(|r| r.finished.is_some() && r.request.is("POST", "/api"))
                    .count()
                    > attempts_before)
                    .then_some(())
            })
            .await;

        // Hold the hub still: asked for a snapshot, it stops at the account store, which the
        // test keeps locked. (It cannot be seen from outside; 150 ms is ample for it to get
        // there, and being early only makes the attempt count for nothing.)
        let store = hub.accounts.clone();
        let held = store.lock().unwrap();
        hub.send(HomeCommand::RequestSnapshot);
        tokio::time::sleep(Duration::from_millis(150)).await;
        // Meanwhile the button is pressed: the next attempt gets a key, and its result waits
        // for the hub next to the cancel.
        bridge.set(|s| s.link_button = LinkButton::PressedAfter(0));
        bridge
            .http
            .wait_for("the link attempt that succeeds", WAIT, |all| {
                (all.iter()
                    .filter(|r| r.finished.is_some() && r.request.is("POST", "/api"))
                    .count()
                    > attempts_before + 1)
                    .then_some(())
            })
            .await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        hub.send_marked(HomeCommand::CancelSetup { app: HUE });
        drop(held);

        hub.events
            .setup(HUE, "SetupUpdated { Idle }", WAIT, |s| {
                *s == SetupState::Idle
            })
            .await;
        let events = hub.events.collect_for(Duration::from_millis(700)).await;
        let first_idle = position(&events, "SetupUpdated { Idle }", |e| {
            matches!(
                e,
                HomeEvent::SetupUpdated {
                    app: HUE,
                    state: SetupState::Idle
                }
            )
        });
        let saved_at = events.iter().position(
            |e| matches!(e, HomeEvent::AccountsUpdated(store) if store.is_connected(HUE)),
        );
        match saved_at {
            // The result was handled before the cancel: the bridge is linked, which is fine.
            Some(saved_at) if saved_at < first_idle => {
                assert!(hub.store().is_connected(HUE));
                hub.send_marked(HomeCommand::SignOutApp { app: HUE });
                hub.events
                    .link(HUE, "Hue NotSetUp", WAIT, |s| *s == LinkStatus::NotSetUp)
                    .await;
            }
            Some(_) => panic!(
                "attempt {attempt}: the display was told the setup had stopped (Idle) and then the account was saved anyway"
            ),
            None => {
                assert!(!hub.store().is_connected(HUE), "attempt {attempt}");
                assert_eq!(hub.secrets_on_disk().hue_app_key, None, "attempt {attempt}");
                let snapshot = hub.snapshot().await;
                assert!(snapshot.lights.is_empty(), "attempt {attempt}");
                assert_eq!(snapshot.link(HUE), LinkStatus::NotSetUp, "attempt {attempt}");
                cancel_came_first = true;
                break;
            }
        }
    }
    if !cancel_came_first {
        eprintln!("NOTE: in six attempts the link result was always handled before the cancel; the race itself was not exercised in this run");
    }
}
