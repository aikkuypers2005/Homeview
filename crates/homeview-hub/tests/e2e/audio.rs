//! Sonos speaker and Spotify account.

use std::time::{Duration, Instant};

use homeview_core::accounts::IntegrationApp;
use homeview_core::events::{HomeCommand, HomeEvent};
use homeview_core::models::{AudioSourceKind, TransportAction, TransportState, NEUTRAL_PALETTE};
use homeview_core::secrets::{OAuthTokens, Secrets};
use homeview_core::setup::LinkStatus;
use serde_json::json;

use crate::common::*;

// ---- Sonos ----------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn saved_sonos_speaker_shows_what_is_playing_and_goes_online() {
    let speaker = FakeSonos::start().await;
    speaker.set(|s| {
        s.volume = 33;
        s.muted = true;
    });
    let mut hub = with_sonos(HubSetup::new("sonos-start"), &speaker).spawn();

    hub.events.online(IntegrationApp::Sonos).await;
    let state = hub
        .events
        .sonos("SonosUpdated with online = true", WAIT, |s| s.online)
        .await;
    assert_eq!(state.speaker_name, "Living Room");
    assert_eq!(state.track_title, SONOS_TITLE);
    assert_eq!(state.artist, SONOS_ARTIST);
    assert_eq!(state.album, "Greatest Hits");
    assert_eq!(state.volume, 33);
    assert!(state.muted);
    assert_eq!(state.transport, TransportState::Playing);
    assert_eq!(state.source, AudioSourceKind::Spotify);
    assert_eq!(state.duration_secs, 201);
    assert!(
        (65..=67).contains(&state.position_secs),
        "position should be the reported 1:05, got {} s",
        state.position_secs
    );
    assert!(state.album_art.is_none(), "this track names no cover");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dragging_volume_sends_few_changes_one_at_a_time_ending_on_the_last_value() {
    let speaker = FakeSonos::start().await;
    speaker.set(|s| {
        s.delays
            .insert("SetVolume".to_string(), Duration::from_millis(150));
    });
    let mut hub = with_sonos(HubSetup::new("sonos-volume-drag"), &speaker).spawn();
    hub.events
        .sonos("the speaker online", WAIT, |s| s.online)
        .await;

    hub.events.mark();
    for step in 1..=10u8 {
        hub.send(HomeCommand::SetSonosVolume { volume: step * 5 });
    }
    let last = speaker
        .http
        .wait_for_request("SetVolume with the final value 50", WAIT, |r| {
            soap_action(r) == "SetVolume" && r.body.contains("<DesiredVolume>50</DesiredVolume>")
        })
        .await;
    // Let a full status check pass after the last change, so a stale reading would show.
    speaker.wait_for_poll_after(last.finished.unwrap()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    let calls = speaker.calls("SetVolume");
    let values = speaker.values("SetVolume", "DesiredVolume");
    assert!(
        calls.len() <= 3,
        "ten slider steps should be merged into far fewer SetVolume calls, the speaker got {values:?}"
    );
    assert_eq!(
        values.last().map(String::as_str),
        Some("50"),
        "the last SetVolume must carry the last value, the speaker got {values:?}"
    );
    assert_one_at_a_time("SetVolume calls", &calls);

    // The display follows the slider upwards and never jumps back to an older reading.
    let shown: Vec<u8> = hub
        .events
        .since_mark()
        .iter()
        .filter_map(|e| match e {
            HomeEvent::SonosUpdated(s) => Some(s.volume),
            _ => None,
        })
        .collect();
    assert_eq!(shown.last(), Some(&50), "volumes shown: {shown:?}");
    assert!(
        shown.windows(2).all(|pair| pair[0] <= pair[1]),
        "the volume shown must never jump back while dragging up; shown: {shown:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transport_commands_send_the_matching_sonos_actions_and_a_fault_raises_a_notice() {
    let speaker = FakeSonos::start().await;
    let mut hub = with_sonos(HubSetup::new("sonos-transport"), &speaker).spawn();
    hub.events
        .sonos("the speaker playing", WAIT, |s| {
            s.online && s.transport == TransportState::Playing
        })
        .await;

    // Playing: toggle means pause.
    hub.send_marked(HomeCommand::SonosTransport(
        TransportAction::TogglePlayPause,
    ));
    let pause = speaker.wait_for_call("Pause").await;
    hub.events
        .sonos("the speaker shown paused", WAIT, |s| {
            s.transport == TransportState::Paused
        })
        .await;
    // Any status check that was under way when Pause was sent has been taken in once a newer
    // one has started, so the hub now knows the speaker is paused.
    speaker.wait_for_poll_after(pause.finished.unwrap()).await;

    // Paused: toggle means play.
    hub.send_marked(HomeCommand::SonosTransport(
        TransportAction::TogglePlayPause,
    ));
    speaker.wait_for_call("Play").await;
    hub.events
        .sonos("the speaker shown playing", WAIT, |s| {
            s.transport == TransportState::Playing
        })
        .await;

    hub.send(HomeCommand::SonosTransport(TransportAction::Next));
    speaker.wait_for_call("Next").await;
    hub.send(HomeCommand::SonosTransport(TransportAction::Previous));
    speaker.wait_for_call("Previous").await;
    assert_eq!(
        speaker.transport_commands(),
        ["Pause", "Play", "Next", "Previous"]
    );

    // A speaker grouped under another one refuses transport commands with UPnP error 701.
    speaker.set(|s| {
        s.faults.insert("Next".to_string(), 701);
    });
    hub.send_marked(HomeCommand::SonosTransport(TransportAction::Next));
    let message = hub.events.notice("Next did not work", WAIT).await;
    assert!(
        message.contains("701"),
        "the notice should carry the speaker's error, got {message:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cover_art_is_downloaded_once_and_tints_the_palette() {
    let speaker = FakeSonos::start().await;
    speaker.set(|s| s.has_art = true);
    let mut hub = with_sonos(HubSetup::new("sonos-cover"), &speaker).spawn();

    let state = hub
        .events
        .sonos("SonosUpdated with album_art", WAIT, |s| {
            s.album_art.is_some()
        })
        .await;
    let art = state.album_art.unwrap();
    assert_eq!((art.width, art.height), (8, 8));
    assert_eq!(
        &art.data[..4],
        &[220, 30, 30, 255],
        "the cover is solid red"
    );
    assert_ne!(
        state.palette, NEUTRAL_PALETTE,
        "the palette should come from the cover"
    );
    assert!(
        state.palette[0][0] > 0.7 && state.palette[0][1] < 0.3,
        "the main colour should be the cover's red, got {:?}",
        state.palette[0]
    );

    // Later checks report the same cover address; it must not be downloaded again.
    speaker.wait_for_poll_after(Instant::now()).await;
    let downloads = speaker.http.count(|r| r.path.starts_with("/getaa"));
    assert_eq!(downloads, 1, "the cover was downloaded {downloads} times");
}

/// Takes about 5 s: two regular checks, 2 s apart, have to notice the change.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn speaker_that_goes_away_is_offline_and_comes_back() {
    let speaker = FakeSonos::start().await;
    let mut hub = with_sonos(HubSetup::new("sonos-offline"), &speaker).spawn();
    hub.events.online(IntegrationApp::Sonos).await;
    hub.events
        .sonos("the speaker online", WAIT, |s| s.online)
        .await;

    hub.events.mark();
    speaker.set(|s| s.down = true);
    hub.events
        .link(IntegrationApp::Sonos, "Sonos Offline", WAIT, |s| {
            matches!(s, LinkStatus::Offline(_))
        })
        .await;
    hub.events
        .sonos("SonosUpdated with online = false", WAIT, |s| !s.online)
        .await;

    hub.events.mark();
    speaker.set(|s| s.down = false);
    hub.events.online(IntegrationApp::Sonos).await;
    hub.events
        .sonos("the speaker online again", WAIT, |s| s.online)
        .await;
}

/// Takes about 9 s: the stand-in needs longer for one status check than the 2 s between checks.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_checks_do_not_pile_up_on_a_slow_speaker() {
    let speaker = FakeSonos::start().await;
    speaker.set(|s| {
        for action in ["GetTransportInfo", "GetVolume", "GetMute"] {
            s.delays
                .insert(action.to_string(), Duration::from_millis(1200));
        }
    });
    let mut hub = with_sonos(HubSetup::new("sonos-slow"), &speaker).spawn();
    hub.events
        .sonos("the speaker online", Duration::from_secs(15), |s| s.online)
        .await;

    speaker
        .http
        .wait_for("three status checks", Duration::from_secs(20), |all| {
            (all.iter()
                .filter(|r| r.finished.is_some() && soap_action(&r.request) == "GetMute")
                .count()
                >= 3)
                .then_some(())
        })
        .await;

    let begins = speaker.calls("GetTransportInfo");
    let ends = speaker.calls("GetMute");
    for (n, end) in ends.iter().enumerate() {
        let Some(next) = begins.get(n + 1) else { break };
        let Some(finished) = end.finished else { break };
        assert!(
            next.started >= finished,
            "status check {} began {:?} before check {} had finished",
            n + 2,
            finished.duration_since(next.started),
            n + 1
        );
    }
}

/// Takes about 5 s (two regular checks).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_idle_speaker_is_not_republished_while_nothing_changes() {
    let speaker = FakeSonos::start().await;
    // Paused, so not even the position moves.
    speaker.set(|s| s.transport = "PAUSED_PLAYBACK".to_string());
    let mut hub = with_sonos(HubSetup::new("sonos-quiet"), &speaker).spawn();
    hub.events
        .sonos("the speaker online and paused", WAIT, |s| {
            s.online && s.transport == TransportState::Paused
        })
        .await;
    // Let the first check settle completely, then watch two more.
    speaker.wait_for_poll_after(Instant::now()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    hub.events.mark();
    speaker.wait_for_poll_after(Instant::now()).await;
    speaker.wait_for_poll_after(Instant::now()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    let repeats = hub
        .events
        .since_mark()
        .iter()
        .filter(|e| matches!(e, HomeEvent::SonosUpdated(_)))
        .count();
    assert_eq!(
        repeats, 0,
        "nothing about the speaker changed during two status checks, yet SonosUpdated was published {repeats} times"
    );
}

// ---- Spotify --------------------------------------------------------------------------------

fn spotify_hub(test_name: &str, spotify: &FakeSpotify) -> HubSetup {
    with_spotify(HubSetup::new(test_name), spotify).secrets(spotify_secrets())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signed_in_spotify_shows_the_library_and_attaches_covers_later() {
    let spotify = FakeSpotify::start().await;
    let mut hub = spotify_hub("spotify-start", &spotify).spawn();

    hub.events.online(IntegrationApp::Spotify).await;
    let catalog = hub
        .events
        .spotify("SpotifyUpdated with authenticated = true", WAIT, |c| {
            c.authenticated
        })
        .await;
    assert_eq!(catalog.account_label, "Aik");
    let playlists: Vec<(&str, &str, u32)> = catalog
        .playlists
        .iter()
        .map(|p| (p.name.as_str(), p.uri.as_str(), p.track_count))
        .collect();
    assert_eq!(
        playlists,
        [
            ("Morning", "spotify:playlist:pl1", 42),
            ("Evening", "spotify:playlist:pl2", 0)
        ]
    );
    let tracks: Vec<&str> = catalog.tracks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(tracks, ["Never Gonna Give You Up", "Together Forever"]);
    assert!(!catalog.searching && catalog.search_results.is_empty());

    let with_covers = hub
        .events
        .spotify(
            "a later SpotifyUpdated with every cover attached",
            WAIT,
            |c| {
                !c.playlists.is_empty()
                    && c.playlists.iter().all(|p| p.art.is_some())
                    && c.tracks.iter().all(|t| t.art.is_some())
            },
        )
        .await;
    let art = with_covers.playlists[0].art.clone().unwrap();
    assert_eq!((art.width, art.height), (4, 4));

    hub.events
        .accounts("the saved account's plan", WAIT, |store| {
            store
                .get(IntegrationApp::Spotify)
                .is_some_and(|a| a.plan_or_detail == "Premium")
        })
        .await;
    for request in spotify.http.matching(|r| r.path.starts_with("/v1/")) {
        assert_eq!(
            request.request.header("authorization"),
            Some("Bearer access-1"),
            "{}",
            request.request.path
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn playing_a_playlist_targets_the_spotify_device_named_like_the_sonos_speaker() {
    let speaker = FakeSonos::start().await;
    let spotify = FakeSpotify::start().await;
    spotify.set(|s| {
        s.devices = json!({ "devices": [
            { "id": "dev-kitchen", "is_active": true, "name": "Kitchen", "type": "Speaker", "volume_percent": 20 },
            { "id": "dev-living", "is_active": false, "name": "living room ", "type": "Speaker", "volume_percent": 30 }
        ] });
    });
    let mut hub = with_sonos(spotify_hub("spotify-play", &spotify), &speaker).spawn();
    let catalog = hub
        .events
        .spotify("the library", WAIT, |c| {
            c.authenticated && !c.playlists.is_empty()
        })
        .await;
    assert_eq!(catalog.target_speaker, "Living Room");

    hub.send(HomeCommand::PlaySpotifyPlaylist {
        playlist_id: "pl1".to_string(),
    });
    let play = spotify
        .http
        .wait_for_request("PUT /v1/me/player/play", WAIT, |r| {
            r.is("PUT", "/v1/me/player/play")
        })
        .await;
    assert_eq!(
        play.request.query().get("device_id").map(String::as_str),
        Some("dev-living"),
        "the device named like the Sonos speaker must be chosen over the active one"
    );
    assert_eq!(
        play.request.json(),
        json!({ "context_uri": "spotify:playlist:pl1" })
    );

    hub.send(HomeCommand::PlaySpotifyTrack {
        track_id: "t2".to_string(),
    });
    let play = spotify
        .http
        .wait_for_request(
            "a second PUT /v1/me/player/play, for the track",
            WAIT,
            |r| r.is("PUT", "/v1/me/player/play") && r.body.contains("uris"),
        )
        .await;
    assert_eq!(play.request.json(), json!({ "uris": ["spotify:track:t2"] }));
    assert_eq!(
        play.request.query().get("device_id").map(String::as_str),
        Some("dev-living")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn playing_with_no_spotify_device_explains_it_in_a_notice() {
    let spotify = FakeSpotify::start().await;
    let mut hub = spotify_hub("spotify-no-device", &spotify).spawn();
    hub.events
        .spotify("the library", WAIT, |c| {
            c.authenticated && !c.playlists.is_empty()
        })
        .await;

    hub.send_marked(HomeCommand::PlaySpotifyPlaylist {
        playlist_id: "pl2".to_string(),
    });
    let message = hub.events.notice("Play did not work", WAIT).await;
    assert!(
        message.contains("cannot see a speaker"),
        "the notice should say that Spotify sees no speaker, got {message:?}"
    );
    assert_eq!(
        spotify.http.count(|r| r.is("PUT", "/v1/me/player/play")),
        0,
        "nothing may be started without a device"
    );
}

fn searches_received(spotify: &FakeSpotify) -> Vec<String> {
    spotify
        .http
        .matching(|r| r.is("GET", "/v1/search"))
        .iter()
        .map(|r| r.request.query().get("q").cloned().unwrap_or_default())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn typing_a_search_publishes_only_the_last_querys_results() {
    let spotify = FakeSpotify::start().await;
    // The answer for the first keystroke arrives after the answer for the last one.
    spotify.set(|s| {
        s.search_delays
            .insert("a".to_string(), Duration::from_millis(600));
    });
    let mut hub = spotify_hub("spotify-search", &spotify).spawn();
    // Wait for the covers too, so that nothing but the search changes the catalogue below.
    hub.events
        .spotify("the library with its covers", WAIT, |c| {
            c.authenticated
                && c.playlists.iter().all(|p| p.art.is_some())
                && c.tracks.iter().all(|t| t.art.is_some())
        })
        .await;

    hub.events.mark();
    for query in ["a", "ab", "abc"] {
        hub.send(HomeCommand::SearchSpotify {
            query: query.to_string(),
        });
    }
    let done = hub
        .events
        .spotify("the results for \"abc\"", WAIT, |c| {
            c.search_query == "abc" && !c.searching
        })
        .await;
    let titles: Vec<&str> = done
        .search_results
        .iter()
        .map(|t| t.title.as_str())
        .collect();
    assert_eq!(titles, ["Result for abc"]);

    // Give the late answer for "a" time to arrive and be (wrongly) shown.
    let events = hub.events.collect_for(Duration::from_millis(1200)).await;
    let catalogs: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            HomeEvent::SpotifyUpdated(c) => Some(c),
            _ => None,
        })
        .collect();
    let trace: Vec<String> = catalogs
        .iter()
        .map(|c| {
            format!(
                "query={:?} results={} searching={}",
                c.search_query,
                c.search_results.len(),
                c.searching
            )
        })
        .collect();
    assert!(
        catalogs.first().is_some_and(|c| c.searching),
        "the first update after typing should show searching = true; got {trace:?}"
    );
    for catalog in &catalogs {
        assert!(
            catalog.search_query.is_empty() || catalog.search_query == "abc",
            "results for an abandoned query were published; got {trace:?}"
        );
        assert!(
            catalog
                .search_results
                .iter()
                .all(|t| t.title == "Result for abc"),
            "results for an abandoned query were published; got {trace:?}"
        );
    }
    let last = catalogs.last().unwrap();
    assert!(
        !last.searching && last.search_query == "abc" && last.search_results.len() == 1,
        "the search should end on the results for \"abc\"; got {trace:?}"
    );

    hub.send_marked(HomeCommand::SearchSpotify {
        query: "  ".to_string(),
    });
    hub.events
        .spotify("the search cleared", WAIT, |c| {
            c.search_query.is_empty() && c.search_results.is_empty() && !c.searching
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn typing_a_search_asks_spotify_only_for_the_last_query() {
    let spotify = FakeSpotify::start().await;
    let mut hub = spotify_hub("spotify-search-requests", &spotify).spawn();
    // Wait for the covers too, so that nothing but the search changes the catalogue below.
    hub.events
        .spotify("the library with its covers", WAIT, |c| {
            c.authenticated
                && c.playlists.iter().all(|p| p.art.is_some())
                && c.tracks.iter().all(|t| t.art.is_some())
        })
        .await;

    hub.events.mark();
    for query in ["a", "ab", "abc"] {
        hub.send(HomeCommand::SearchSpotify {
            query: query.to_string(),
        });
    }
    hub.events
        .spotify("the results for \"abc\"", WAIT, |c| {
            c.search_query == "abc" && !c.searching
        })
        .await;
    tokio::time::sleep(Duration::from_millis(800)).await;

    assert_eq!(
        searches_received(&spotify),
        ["abc"],
        "typing must pause before a search is sent, so keystrokes that were overtaken within the pause should never reach Spotify"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_expired_access_token_is_renewed_and_saved_to_disk() {
    let spotify = FakeSpotify::start().await;
    // Only tokens handed out by the stand-in's login server work.
    spotify.set(|s| s.accepted_tokens.clear());
    let mut hub = with_spotify(HubSetup::new("spotify-refresh"), &spotify)
        .secrets(Secrets {
            spotify_client_id: Some(CLIENT_ID.to_string()),
            spotify_tokens: Some(OAuthTokens {
                access_token: "stale-access".to_string(),
                refresh_token: "refresh-1".to_string(),
                expires_at_unix: unix_now() - 60,
            }),
            ..Default::default()
        })
        .spawn();

    // The hub checks for renewed tokens every 10 s.
    let saved = hub
        .wait_for_secrets("the renewed Spotify tokens", Duration::from_secs(15), |s| {
            s.spotify_tokens
                .as_ref()
                .is_some_and(|t| t.access_token == "access-2")
        })
        .await;
    let tokens = saved.spotify_tokens.unwrap();
    assert_eq!(tokens.refresh_token, "refresh-2");
    assert!(
        tokens.expires_at_unix > unix_now() + 3000,
        "the new expiry should be about an hour away"
    );
    assert_eq!(saved.spotify_client_id.as_deref(), Some(CLIENT_ID));

    let renewals = spotify.token_requests();
    assert_eq!(renewals.len(), 1, "one renewal is enough");
    let form = renewals[0].request.form();
    assert_eq!(
        form.get("grant_type").map(String::as_str),
        Some("refresh_token")
    );
    assert_eq!(
        form.get("refresh_token").map(String::as_str),
        Some("refresh-1")
    );
    assert_eq!(form.get("client_id").map(String::as_str), Some(CLIENT_ID));

    hub.events.online(IntegrationApp::Spotify).await;
    hub.events
        .spotify("the library", WAIT, |c| {
            c.authenticated && c.account_label == "Aik"
        })
        .await;
    assert!(
        !hub.accounts_file_text().contains("access-2")
            && !hub.accounts_file_text().contains("refresh-2"),
        "tokens must never be written to accounts.json"
    );
}

/// Takes about 4 s: Spotify's player is asked every 3 s.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_sonos_spotifys_own_player_is_shown_and_controlled() {
    let spotify = FakeSpotify::start().await;
    let playback = spotify.playing_on("Kitchen", 35);
    spotify.set(|s| s.playback = Some(playback));
    let mut hub = spotify_hub("spotify-only", &spotify).spawn();

    let state = hub
        .events
        .sonos("SonosUpdated filled from Spotify's playback", WAIT, |s| {
            s.online
        })
        .await;
    assert_eq!(state.track_title, "Never Gonna Give You Up");
    assert_eq!(state.artist, "Rick Astley");
    assert_eq!(state.album, "Whenever You Need Somebody");
    assert_eq!(state.speaker_name, "Kitchen");
    assert_eq!(state.volume, 35);
    assert_eq!(state.transport, TransportState::Playing);
    assert_eq!(state.source, AudioSourceKind::Spotify);
    assert_eq!(state.duration_secs, 213);
    assert!((65..=67).contains(&state.position_secs));
    assert!(
        spotify.http.count(|r| r.is("GET", "/v1/me/player")) >= 1,
        "the hub should ask Spotify what is playing"
    );

    hub.send_marked(HomeCommand::SonosTransport(TransportAction::Pause));
    spotify
        .http
        .wait_for_request("PUT /v1/me/player/pause", WAIT, |r| {
            r.is("PUT", "/v1/me/player/pause")
        })
        .await;
    hub.events
        .sonos("playback shown paused", WAIT, |s| {
            s.transport == TransportState::Paused
        })
        .await;

    hub.send(HomeCommand::SetSonosVolume { volume: 50 });
    let volume = spotify
        .http
        .wait_for_request("PUT /v1/me/player/volume", WAIT, |r| {
            r.is("PUT", "/v1/me/player/volume")
        })
        .await;
    assert_eq!(
        volume
            .request
            .query()
            .get("volume_percent")
            .map(String::as_str),
        Some("50")
    );
}

/// Takes about 2 s.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_status_check_under_way_when_pausing_does_not_flip_the_display_back_to_playing() {
    let speaker = FakeSonos::start().await;
    let mut hub = with_sonos(HubSetup::new("sonos-stale-transport"), &speaker).spawn();
    hub.events
        .sonos("the speaker playing", WAIT, |s| {
            s.online && s.transport == TransportState::Playing
        })
        .await;

    // From now on the speaker takes 700 ms to say what it is doing, so the next status check
    // is still on its way (carrying "playing") when Pause is sent.
    speaker.set(|s| {
        s.delays
            .insert("GetTransportInfo".to_string(), Duration::from_millis(700));
    });
    let slow_from = Instant::now();
    let stale = speaker
        .http
        .wait_for("a status check to be under way", WAIT, |all| {
            all.iter()
                .find(|r| r.started > slow_from && soap_action(&r.request) == "GetTransportInfo")
                .cloned()
        })
        .await;
    hub.send_marked(HomeCommand::SonosTransport(
        TransportAction::TogglePlayPause,
    ));
    speaker.wait_for_call("Pause").await;
    hub.events
        .sonos("the speaker shown paused", WAIT, |s| {
            s.transport == TransportState::Paused
        })
        .await;

    // Let the stale answer ("playing") arrive and be taken in.
    speaker
        .http
        .wait_for("the stale status check to finish", WAIT, |all| {
            all.iter()
                .find(|r| {
                    r.started > stale.started
                        && r.finished.is_some()
                        && soap_action(&r.request) == "GetMute"
                })
                .map(|_| ())
        })
        .await;
    hub.events
        .none_for(
            "SonosUpdated showing Playing again after Pause",
            Duration::from_millis(300),
            |e| matches!(e, HomeEvent::SonosUpdated(s) if s.transport == TransportState::Playing),
        )
        .await;

    // So the next toggle means play, not a second pause.
    hub.send(HomeCommand::SonosTransport(
        TransportAction::TogglePlayPause,
    ));
    speaker.wait_for_call("Play").await;
    assert_eq!(speaker.transport_commands(), ["Pause", "Play"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mute_and_seek_reach_the_speaker_and_show_at_once() {
    let speaker = FakeSonos::start().await;
    let mut hub = with_sonos(HubSetup::new("sonos-mute-seek"), &speaker).spawn();
    hub.events
        .sonos("the speaker online", WAIT, |s| s.online && !s.muted)
        .await;

    hub.send_marked(HomeCommand::SetSonosMute { muted: true });
    hub.events.sonos("shown muted", WAIT, |s| s.muted).await;
    speaker.wait_for_call("SetMute").await;
    assert_eq!(speaker.values("SetMute", "DesiredMute"), ["1"]);

    hub.send_marked(HomeCommand::SeekSonosPosition { position_secs: 90 });
    hub.events
        .sonos("the position shown at 1:30", WAIT, |s| {
            (90..=91).contains(&s.position_secs)
        })
        .await;
    speaker.wait_for_call("Seek").await;
    assert_eq!(speaker.values("Seek", "Target"), ["0:01:30"]);
    assert_eq!(speaker.values("Seek", "Unit"), ["REL_TIME"]);

    // A position past the end of the 3:21 track is held at the end.
    hub.send(HomeCommand::SeekSonosPosition {
        position_secs: 9999,
    });
    speaker
        .http
        .wait_for_request("a second Seek", WAIT, |r| {
            soap_action(r) == "Seek" && !r.body.contains("0:01:30")
        })
        .await;
    assert_eq!(speaker.values("Seek", "Target")[1], "0:03:21");

    hub.send_marked(HomeCommand::SetSonosMute { muted: false });
    hub.events.sonos("shown unmuted", WAIT, |s| !s.muted).await;
    speaker
        .http
        .wait_for_request("SetMute off", WAIT, |r| {
            soap_action(r) == "SetMute" && r.body.contains("<DesiredMute>0</DesiredMute>")
        })
        .await;
}

/// Takes about 3 s: the first account's playlists are answered late on purpose.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_library_load_from_before_signing_out_is_not_shown_for_the_next_account() {
    let spotify = FakeSpotify::start().await;
    spotify.set(|s| {
        // The first sign-in's library takes 2 s to load ...
        s.playlist_delays
            .insert("access-1".to_string(), Duration::from_millis(2000));
        // ... and whoever signs in next is somebody else.
        s.names
            .insert("access-from-code".to_string(), "Bea".to_string());
    });
    let mut hub = spotify_hub("spotify-stale-library", &spotify).spawn();
    let old_load = spotify
        .http
        .wait_for("the first library load to be under way", WAIT, |all| {
            all.iter()
                .find(|r| r.request.is("GET", "/v1/me/playlists"))
                .cloned()
        })
        .await;

    hub.send_marked(HomeCommand::SignOutApp {
        app: IntegrationApp::Spotify,
    });
    hub.events
        .link(IntegrationApp::Spotify, "Spotify NotSetUp", WAIT, |s| {
            *s == LinkStatus::NotSetUp
        })
        .await;
    // Signing out shows a fresh code of its own; let it pass before asking for ours.
    hub.events
        .seen("the pairing code published by signing out", WAIT, |e| {
            matches!(e, HomeEvent::PairingSessionUpdated(_)).then_some(())
        })
        .await;

    // Sign in again from the phone; the client ID is still known, so the box stays empty.
    let code = hub.open_portal(IntegrationApp::Spotify).await;
    let port = hub.portal_port;
    let page = portal_post(
        port,
        "/pair/spotify/submit",
        &[("code", &code), ("client_id", "")],
    )
    .await;
    let link = page
        .split("href=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .map(html_unescape)
        .find(|link| link.contains("/authorize?"))
        .unwrap_or_else(|| panic!("an empty client ID should reuse the saved one:\n{page}"));
    let state = parse_form(link.split_once('?').unwrap().1)["state"].clone();
    hub.events.mark();
    let pasted = format!("http://127.0.0.1:8900/callback?code=NEW&state={state}");
    let page = portal_post(
        port,
        "/pair/spotify/submit",
        &[("code", &code), ("redirect", &pasted)],
    )
    .await;
    assert!(page.contains("Signed in as Bea"), "{page}");
    assert!(
        spotify.http.requests()[..]
            .iter()
            .find(|r| r.started == old_load.started)
            .is_some_and(|r| r.finished.is_none()),
        "test timing: the first account's library load should still be under way after the second sign-in"
    );

    // The new account's own library is loaded and shown ...
    let catalog = hub
        .events
        .spotify("the new account's library", WAIT, |c| {
            c.authenticated && !c.playlists.is_empty()
        })
        .await;
    assert_eq!(catalog.account_label, "Bea");
    // ... and the old load, when it finally answers, changes nothing.
    spotify
        .http
        .wait_for("the first library load to finish", WAIT, |all| {
            all.iter()
                .find(|r| r.started == old_load.started && r.finished.is_some())
                .map(|_| ())
        })
        .await;
    hub.events
        .none_for(
            "anything of the previous account after the new sign-in",
            Duration::from_millis(800),
            |e| match e {
                HomeEvent::SpotifyUpdated(c) => c.authenticated && c.account_label != "Bea",
                HomeEvent::LinkStatusChanged {
                    app: IntegrationApp::Spotify,
                    status,
                } => matches!(status, LinkStatus::Offline(_) | LinkStatus::NotSetUp),
                _ => false,
            },
        )
        .await;
    assert!(
        spotify.http.count(|r| r.is("GET", "/v1/me/playlists")
            && r.header("authorization") == Some("Bearer access-from-code"))
            >= 1,
        "the new account's playlists must be asked for"
    );
}
