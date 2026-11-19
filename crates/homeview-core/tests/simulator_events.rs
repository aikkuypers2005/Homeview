//! Behaviour of the device simulator's event stream.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use homeview_core::accounts::AccountStore;
use homeview_core::config::HomeviewConfig;
use homeview_core::events::{EventBus, HomeCommand, HomeEvent};
use homeview_core::simulator::spawn_simulator;
use tokio::sync::broadcast::error::TryRecvError;
use tokio::sync::broadcast::Receiver;

/// Empties the receiver and returns how many camera frames were waiting.
fn drain_frames(events: &mut Receiver<HomeEvent>) -> usize {
    let mut frames = 0;
    loop {
        match events.try_recv() {
            Ok(HomeEvent::CameraFrame { .. }) => frames += 1,
            Ok(_) => {}
            Err(TryRecvError::Lagged(_)) => panic!("the event channel overflowed"),
            Err(_) => return frames,
        }
    }
}

#[tokio::test]
async fn camera_frames_only_flow_while_previewing_and_never_flood() {
    let (bus, commands) = EventBus::new();
    let mut events = bus.subscribe();
    spawn_simulator(
        HomeviewConfig::default(),
        bus.clone(),
        commands,
        Arc::new(Mutex::new(AccountStore::default())),
        None,
        "127.0.0.1".to_string(),
    );

    // With no camera on screen, no frames are produced at all.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(drain_frames(&mut events), 0);

    // Turning the preview on after that pause must resume at the normal rate (two cameras at
    // ten frames a second), not replay the fifteen ticks that were skipped.
    bus.send_command(HomeCommand::SetCameraPreview(true));
    tokio::time::sleep(Duration::from_millis(350)).await;
    let frames = drain_frames(&mut events);
    assert!(frames >= 2, "preview produced only {frames} frames");
    assert!(frames < 20, "preview burst {frames} frames after a pause");

    // A doorbell ring gets through while frames are flowing.
    bus.send_command(HomeCommand::TriggerMockDoorbell);
    let rang = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match events.recv().await {
                Ok(HomeEvent::DoorbellRang(alert)) => return alert,
                Ok(_) => {}
                Err(err) => panic!("event stream failed: {err}"),
            }
        }
    })
    .await
    .expect("the doorbell event arrives promptly");
    assert!(!rang.camera_name.is_empty());

    // And the preview stops again when asked, even with the doorbell dismissed.
    bus.send_command(HomeCommand::DismissDoorbell);
    bus.send_command(HomeCommand::SetCameraPreview(false));
    tokio::time::sleep(Duration::from_millis(250)).await;
    drain_frames(&mut events);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(drain_frames(&mut events), 0);
}

#[tokio::test]
async fn a_resync_request_republishes_the_whole_state() {
    let (bus, commands) = EventBus::new();
    let mut events = bus.subscribe();
    spawn_simulator(
        HomeviewConfig::default(),
        bus.clone(),
        commands,
        Arc::new(Mutex::new(AccountStore::default())),
        None,
        "127.0.0.1".to_string(),
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    while events.try_recv().is_ok() {}

    bus.send_command(HomeCommand::RequestSnapshot);
    tokio::time::sleep(Duration::from_millis(200)).await;

    let (mut snapshot, mut doorbell, mut accounts) = (false, false, false);
    while let Ok(event) = events.try_recv() {
        match event {
            HomeEvent::SnapshotReady(_) => snapshot = true,
            HomeEvent::DoorbellUpdated(None) => doorbell = true,
            HomeEvent::AccountsUpdated(_) => accounts = true,
            _ => {}
        }
    }
    assert!(snapshot && doorbell && accounts);
}
