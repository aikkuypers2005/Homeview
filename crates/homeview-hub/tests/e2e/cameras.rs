//! Eufy cameras through the helper, plain RTSP cameras, live video and the doorbell.

use std::path::Path;
use std::time::{Duration, Instant};

use homeview_core::accounts::IntegrationApp;
use homeview_core::config::CameraFeedConfig;
use homeview_core::events::{HomeCommand, HomeEvent};
use homeview_core::models::{FeedState, RgbaFrame};
use homeview_core::setup::LinkStatus;

use crate::common::*;

/// A hub already connected to `helper`, decoding video with the stand-in decoder.
fn eufy_hub(test_name: &str, helper: &FakeEufy) -> HubSetup {
    let decoder = fake_decoder_path();
    HubSetup::new(test_name)
        .account(IntegrationApp::Eufy, "Eufy Security", &helper.url)
        .cfg(|c| c.cameras.ffmpeg_path = decoder)
}

fn rtsp_hub(test_name: &str, url: &str) -> HubSetup {
    let decoder = fake_decoder_path();
    let url = url.to_string();
    HubSetup::new(test_name).cfg(|c| {
        c.cameras.ffmpeg_path = decoder;
        c.cameras.feeds = vec![CameraFeedConfig {
            id: "garage".to_string(),
            name: "Garage".to_string(),
            is_doorbell: false,
            rtsp_url: url,
        }];
    })
}

fn select(id: Option<&str>) -> HomeCommand {
    HomeCommand::SelectActiveCamera {
        camera_id: id.map(str::to_string),
    }
}

async fn frame_from(events: &mut Events, camera: &str, pixel: [u8; 4]) -> RgbaFrame {
    events
        .seen(
            &format!("a CameraFrame from {camera} with pixels {pixel:?}"),
            WAIT,
            |e| match e {
                HomeEvent::CameraFrame { camera_id, frame }
                    if camera_id == camera && frame.data[..4] == pixel =>
                {
                    Some(frame.clone())
                }
                _ => None,
            },
        )
        .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn watching_an_eufy_camera_shows_live_frames_until_it_is_closed() {
    let helper = FakeEufy::start().await;
    let mut hub = eufy_hub("eufy-live", &helper).spawn();
    hub.events.online(IntegrationApp::Eufy).await;
    hub.events
        .cameras("the helper's two devices, online", WAIT, |c| {
            c.len() == 2 && c.iter().all(|c| c.online)
        })
        .await;

    hub.send_marked(select(Some(CAM)));
    hub.events
        .cameras("the garden camera Connecting", WAIT, |c| {
            feed_of(c, CAM) == Some(FeedState::Connecting)
        })
        .await;
    helper
        .wait_for_command("device.start_livestream", CAM, 1)
        .await;
    assert_eq!(
        helper.count("device.start_livestream", BELL),
        0,
        "only the camera being watched is streamed"
    );

    // The stand-in decoder turns every four bytes of video into one frame of that colour.
    helper.video(CAM, &[10, 20, 30, 40]);
    let frame = frame_from(&mut hub.events, CAM, [10, 20, 30, 40]).await;
    assert_eq!((frame.width, frame.height), (640, 360));
    assert_eq!(frame.data.len(), 640 * 360 * 4);
    assert!(frame.data.chunks_exact(4).all(|p| p == [10, 20, 30, 40]));
    hub.events
        .cameras("the garden camera Live", WAIT, |c| {
            feed_of(c, CAM) == Some(FeedState::Live)
        })
        .await;

    hub.events.mark();
    helper.video(CAM, &[1, 2, 3, 4]);
    frame_from(&mut hub.events, CAM, [1, 2, 3, 4]).await;

    hub.send_marked(select(None));
    hub.events
        .cameras("the garden camera Idle", WAIT, |c| {
            feed_of(c, CAM) == Some(FeedState::Idle)
        })
        .await;
    helper
        .wait_for_command("device.stop_livestream", CAM, 1)
        .await;

    // Video that still trickles in after closing is not shown.
    tokio::time::sleep(Duration::from_millis(300)).await;
    hub.events.mark();
    helper.video(CAM, &[5, 6, 7, 8]);
    hub.events
        .none_for(
            "CameraFrame after the camera was closed",
            Duration::from_millis(700),
            |e| matches!(e, HomeEvent::CameraFrame { .. }),
        )
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_ffmpeg_the_feed_is_unavailable_and_says_why() {
    let helper = FakeEufy::start().await;
    let mut hub = HubSetup::new("eufy-no-ffmpeg")
        .account(IntegrationApp::Eufy, "Eufy Security", &helper.url)
        .cfg(|c| c.cameras.ffmpeg_path = "no-such-ffmpeg-program".to_string())
        .spawn();
    hub.events
        .cameras("the helper's two devices", WAIT, |c| c.len() == 2)
        .await;

    hub.send_marked(select(Some(CAM)));
    let cameras = hub
        .events
        .cameras("the garden camera Unavailable", WAIT, |c| {
            matches!(feed_of(c, CAM), Some(FeedState::Unavailable(_)))
        })
        .await;
    let Some(FeedState::Unavailable(reason)) = feed_of(&cameras, CAM) else {
        unreachable!()
    };
    assert!(
        reason.contains("needs ffmpeg"),
        "the reason should say that ffmpeg is missing, got {reason:?}"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        helper.count("device.start_livestream", CAM),
        0,
        "a camera should not be woken up for video that cannot be shown"
    );
}

async fn file_len(path: &Path) -> u64 {
    tokio::fs::metadata(path)
        .await
        .map(|m| m.len())
        .unwrap_or(0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rtsp_camera_goes_live_and_its_decoder_is_stopped_when_closed() {
    let scratch = TempDir::new("rtsp-beat");
    // The stand-in decoder writes one frame, then adds a byte to this file every 20 ms for as
    // long as it runs.
    let beat = scratch.path.join("beat.txt");
    let mut hub = rtsp_hub("rtsp-live", &format!("beat://{}", beat.display())).spawn();

    let cameras = hub
        .events
        .cameras("the configured camera", WAIT, |c| c.len() == 1)
        .await;
    assert_eq!(cameras[0].id, "garage");
    assert_eq!(cameras[0].name, "Garage");
    assert!(cameras[0].online);
    assert_eq!(cameras[0].resolution_label, "RTSP");
    assert_eq!(cameras[0].feed, FeedState::Idle);

    hub.send_marked(select(Some("garage")));
    frame_from(&mut hub.events, "garage", [1, 2, 3, 4]).await;
    hub.events
        .cameras("the garage camera Live", WAIT, |c| {
            feed_of(c, "garage") == Some(FeedState::Live)
        })
        .await;
    let running = file_len(&beat).await;

    hub.send_marked(select(None));
    hub.events
        .cameras("the garage camera Idle", WAIT, |c| {
            feed_of(c, "garage") == Some(FeedState::Idle)
        })
        .await;

    // The decoder process must be gone: its heartbeat file stops growing.
    let deadline = Instant::now() + WAIT;
    loop {
        let before = file_len(&beat).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let after = file_len(&beat).await;
        if before == after {
            assert!(after >= running);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the decoder is still running {WAIT:?} after the camera was closed"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rtsp_camera_that_cannot_be_opened_shows_the_decoders_reason_and_can_be_retried() {
    let mut hub = rtsp_hub("rtsp-fails", "fail://the-garage-stream").spawn();
    hub.events
        .cameras("the configured camera", WAIT, |c| c.len() == 1)
        .await;

    hub.send_marked(select(Some("garage")));
    let cameras = hub
        .events
        .cameras("the garage camera Unavailable", WAIT, |c| {
            matches!(feed_of(c, "garage"), Some(FeedState::Unavailable(_)))
        })
        .await;
    let Some(FeedState::Unavailable(reason)) = feed_of(&cameras, "garage") else {
        unreachable!()
    };
    assert!(
        reason.contains("cannot open the-garage-stream"),
        "the reason should carry what the decoder reported, got {reason:?}"
    );

    // Tapping the camera again tries again.
    hub.send_marked(select(Some("garage")));
    hub.events
        .next("the garage camera Connecting again", WAIT, |e| match e {
            HomeEvent::CamerasMetaUpdated(c)
                if feed_of(c, "garage") == Some(FeedState::Connecting) =>
            {
                Some(())
            }
            _ => None,
        })
        .await;
    hub.events
        .cameras("the garage camera Unavailable again", WAIT, |c| {
            matches!(feed_of(c, "garage"), Some(FeedState::Unavailable(_)))
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_camera_that_ends_its_live_view_is_unavailable_until_tapped_again() {
    let helper = FakeEufy::start().await;
    let mut hub = eufy_hub("eufy-stream-ended", &helper).spawn();
    hub.events
        .cameras("the helper's two devices", WAIT, |c| c.len() == 2)
        .await;

    hub.send_marked(select(Some(CAM)));
    helper
        .wait_for_command("device.start_livestream", CAM, 1)
        .await;
    helper.video(CAM, &[9, 9, 9, 9]);
    hub.events
        .cameras("the garden camera Live", WAIT, |c| {
            feed_of(c, CAM) == Some(FeedState::Live)
        })
        .await;

    // Battery cameras end their stream on their own after a while.
    hub.events.mark();
    helper.event(serde_json::json!({ "source": "device", "event": "livestream stopped", "serialNumber": CAM }));
    hub.events
        .cameras("the garden camera Unavailable", WAIT, |c| {
            matches!(feed_of(c, CAM), Some(FeedState::Unavailable(_)))
        })
        .await;

    hub.send_marked(select(Some(CAM)));
    helper
        .wait_for_command("device.start_livestream", CAM, 2)
        .await;
    hub.events
        .cameras("the garden camera Connecting again", WAIT, |c| {
            feed_of(c, CAM) == Some(FeedState::Connecting)
        })
        .await;
}

/// Takes about 3 s: the Eufy client retries 2 s after losing the helper.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn helper_that_restarts_is_offline_and_then_online_again() {
    let helper = FakeEufy::start().await;
    let mut hub = eufy_hub("eufy-helper-restart", &helper).spawn();
    hub.events.online(IntegrationApp::Eufy).await;
    hub.events
        .cameras("the helper's two devices, online", WAIT, |c| {
            c.len() == 2 && c.iter().all(|c| c.online)
        })
        .await;

    hub.events.mark();
    helper.close_connection();
    hub.events
        .link(IntegrationApp::Eufy, "Eufy Offline", WAIT, |s| {
            matches!(s, LinkStatus::Offline(_))
        })
        .await;
    hub.events
        .cameras("both cameras shown offline", WAIT, |c| {
            c.len() == 2 && c.iter().all(|c| !c.online)
        })
        .await;

    hub.events.mark();
    hub.events.online(IntegrationApp::Eufy).await;
    hub.events
        .cameras("both cameras online again", WAIT, |c| {
            c.len() == 2 && c.iter().all(|c| c.online)
        })
        .await;
    assert_eq!(helper.connections(), 2);
    // The saved account is untouched by the hiccup.
    assert!(hub.store().is_connected(IntegrationApp::Eufy));
}

/// Takes about 10 s: the doorbell screen stays for at least 10 s whatever is configured.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_ring_counts_down_each_second_and_dismisses_itself() {
    let mut hub = HubSetup::new("doorbell-countdown")
        .cfg(|c| c.cameras.doorbell_auto_dismiss_secs = 3)
        .spawn();
    hub.events
        .seen("the first snapshot", WAIT, |e| {
            matches!(e, HomeEvent::SnapshotReady(_)).then_some(())
        })
        .await;

    hub.send_marked(HomeCommand::TestDoorbell);
    let alert = hub
        .events
        .seen("DoorbellRang", WAIT, |e| match e {
            HomeEvent::DoorbellRang(alert) => Some(alert.clone()),
            _ => None,
        })
        .await;
    let rang_at = hub.events.matched_at();
    assert_eq!(
        alert.remaining_secs, 10,
        "the configured 3 s is raised to the minimum of 10 s"
    );
    assert_eq!(alert.camera_name, "Doorbell");
    assert!(!alert.chime_muted);
    assert!(!alert.triggered_at.is_empty());
    hub.events
        .seen("PlayLocalChime", WAIT, |e| {
            matches!(e, HomeEvent::PlayLocalChime).then_some(())
        })
        .await;

    hub.send(HomeCommand::MuteDoorbellChime);
    hub.events
        .seen("DoorbellUpdated with chime_muted", WAIT, |e| match e {
            HomeEvent::DoorbellUpdated(Some(alert)) if alert.chime_muted => Some(()),
            _ => None,
        })
        .await;
    let muted_at = hub.events.matched_at();

    hub.events
        .seen(
            "DoorbellUpdated(None) when the time is up",
            Duration::from_secs(15),
            |e| matches!(e, HomeEvent::DoorbellUpdated(None)).then_some(()),
        )
        .await;
    let took = hub.events.matched_at().duration_since(rang_at);
    assert!(
        (Duration::from_millis(9000)..Duration::from_millis(11500)).contains(&took),
        "the doorbell screen should dismiss itself after about 10 s, it took {took:?}"
    );

    let updates: Vec<(Instant, u32, bool)> = hub
        .events
        .timed_since_mark()
        .iter()
        .filter_map(|(at, e)| match e {
            HomeEvent::DoorbellUpdated(Some(alert)) => {
                Some((*at, alert.remaining_secs, alert.chime_muted))
            }
            _ => None,
        })
        .collect();
    let mut countdown: Vec<u32> = updates.iter().map(|(_, left, _)| *left).collect();
    countdown.dedup();
    // Muting before the first tick repeats the starting value.
    if countdown.first() == Some(&10) {
        countdown.remove(0);
    }
    assert_eq!(
        countdown,
        [9, 8, 7, 6, 5, 4, 3, 2, 1],
        "the countdown should tick down one second at a time"
    );
    for (at, left, muted) in &updates {
        if *at > muted_at {
            assert!(
                *muted,
                "the chime stays muted for the rest of the ring (at {left} s left)"
            );
        }
    }
    assert_eq!(
        hub.events
            .since_mark()
            .iter()
            .filter(|e| matches!(e, HomeEvent::PlayLocalChime))
            .count(),
        1,
        "the chime plays once per ring"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn helper_that_is_not_signed_in_to_eufy_is_offline_until_it_is() {
    let helper = FakeEufy::start().await;
    helper.set_logged_in(false);
    let mut hub = eufy_hub("eufy-needs-attention", &helper).spawn();

    let status = hub
        .events
        .link(IntegrationApp::Eufy, "Eufy Offline", WAIT, |s| {
            matches!(s, LinkStatus::Offline(_))
        })
        .await;
    assert!(
        matches!(&status, LinkStatus::Offline(reason) if reason.contains("not signed in to Eufy")),
        "the reason should say that the helper itself needs signing in, got {status:?}"
    );
    assert!(hub.snapshot().await.cameras.is_empty());
    assert!(
        hub.store().is_connected(IntegrationApp::Eufy),
        "the saved helper stays saved"
    );

    // The owner signs the helper in; it announces that and then reports its devices.
    hub.events.mark();
    helper.set_logged_in(true);
    helper.event(serde_json::json!({ "source": "driver", "event": "connected" }));
    hub.events.online(IntegrationApp::Eufy).await;
    hub.events
        .cameras("the helper's two devices, online", WAIT, |c| {
            c.len() == 2 && c.iter().all(|c| c.online)
        })
        .await;
}
