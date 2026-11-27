//! Eufy cameras and doorbell (through the eufy-security-ws helper) and plain RTSP cameras.
//!
//! Live video is only requested for the camera someone is looking at, or the doorbell while it
//! is ringing. Battery cameras drain quickly if they are streamed all the time.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use chrono::Local;
use homeview_cameras::decode::{self, DecoderConfig, FrameStream};
use homeview_cameras::eufy_ws::{self, EufyDevice, EufyEvent, EufyHandle};
use homeview_core::accounts::IntegrationApp;
use homeview_core::config::{CameraFeedConfig, HomeviewConfig};
use homeview_core::events::HomeEvent;
use homeview_core::models::{CameraFeedInfo, DoorbellAlert, FeedState};
use homeview_core::setup::LinkStatus;
use homeview_i18n::{tr, trf};
use tokio::sync::mpsc;

use crate::lights::device_count_label;
use crate::{Hub, HubMsg};

/// A camera that has not produced a picture this long after being asked is given up on.
const STREAM_START_TIMEOUT: Duration = Duration::from_secs(25);

fn no_decoder_message() -> &'static str {
    tr("Live video needs ffmpeg, which is not installed on this device.")
}

pub(crate) enum CamerasMsg {
    /// An event from the helper connection numbered connection.
    Eufy {
        connection: u64,
        event: EufyEvent,
    },
    DecoderChecked(bool),
    /// The first picture of a stream arrived.
    FeedLive(String),
    /// The decoder for this camera stopped producing pictures.
    DecoderEnded(String),
}

struct Stream {
    /// Created when the first video data arrives (Eufy) or straight away (RTSP).
    decoder: Option<FrameStream>,
    requested_at: Instant,
    live: bool,
}

pub(crate) struct Cameras {
    eufy: Option<EufyHandle>,
    /// Counts helper connections, so late events from one that was replaced are ignored.
    eufy_connection: u64,
    eufy_devices: Vec<EufyDevice>,
    rtsp: Vec<CameraFeedConfig>,
    decoder: DecoderConfig,
    /// `None` until the check at startup has finished.
    decoder_ok: Option<bool>,
    streams: HashMap<String, Stream>,
    /// The camera open on screen, if any.
    watching: Option<String>,
    feeds: HashMap<String, FeedState>,
    auto_dismiss_secs: u32,
}

impl Cameras {
    pub(crate) fn new(cfg: &HomeviewConfig) -> Self {
        Self {
            eufy: None,
            eufy_connection: 0,
            eufy_devices: Vec::new(),
            rtsp: cfg.cameras.feeds.clone(),
            decoder: DecoderConfig {
                program: cfg.cameras.ffmpeg_path.clone(),
                ..DecoderConfig::default()
            },
            decoder_ok: None,
            streams: HashMap::new(),
            watching: None,
            feeds: HashMap::new(),
            auto_dismiss_secs: cfg.cameras.doorbell_auto_dismiss_secs.max(10),
        }
    }

    fn is_eufy(&self, id: &str) -> bool {
        self.eufy_devices.iter().any(|d| d.serial == id)
    }
}

impl Hub {
    pub(crate) fn start_cameras(&mut self) {
        let program = self.cameras.decoder.program.clone();
        self.spawn_job(async move {
            HubMsg::Cameras(CamerasMsg::DecoderChecked(
                decode::decoder_available(&program).await,
            ))
        });
        self.rebuild_camera_list();
        if let Some(account) = self.account(IntegrationApp::Eufy) {
            self.connect_eufy(&account.account_id);
        }
    }

    /// Starts (or restarts) the connection to the Eufy helper at `url`.
    pub(crate) fn connect_eufy(&mut self, url: &str) {
        self.disconnect_eufy();
        let (handle, mut events) = eufy_ws::spawn_eufy_client(url.to_string());
        self.cameras.eufy = Some(handle);
        self.cameras.eufy_connection += 1;
        let connection = self.cameras.eufy_connection;
        self.set_link(IntegrationApp::Eufy, LinkStatus::Connecting);
        let tx = self.tx.clone();
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                let msg = HubMsg::Cameras(CamerasMsg::Eufy { connection, event });
                if tx.send(msg).is_err() {
                    break;
                }
            }
        });
    }

    pub(crate) fn disconnect_eufy(&mut self) {
        if let Some(handle) = self.cameras.eufy.take() {
            handle.shutdown();
        }
        let eufy_ids: Vec<String> = self
            .cameras
            .eufy_devices
            .drain(..)
            .map(|d| d.serial)
            .collect();
        for id in eufy_ids {
            self.cameras.streams.remove(&id);
            self.cameras.feeds.remove(&id);
        }
        self.rebuild_camera_list();
    }

    pub(crate) fn stop_cameras(&mut self) {
        self.cameras.streams.clear();
        if let Some(handle) = self.cameras.eufy.take() {
            handle.shutdown();
        }
    }

    // ---- What to stream ------------------------------------------------------------------

    /// The camera sheet opened on `camera_id`, or closed (`None`).
    pub(crate) fn watch_camera(&mut self, camera_id: Option<String>) {
        // "all" is the overview grid: no single camera is being watched.
        let camera_id = camera_id.filter(|id| self.state.cameras.iter().any(|c| &c.id == id));
        // Tapping the camera again after its stream ended asks for it again.
        if let Some(id) = &camera_id {
            if !self.cameras.streams.contains_key(id) {
                self.cameras.feeds.remove(id);
            }
        }
        self.cameras.watching = camera_id;
        self.sync_streams();
    }

    fn wanted_streams(&self) -> Vec<String> {
        let mut wanted: Vec<String> = Vec::new();
        if let Some(id) = &self.cameras.watching {
            wanted.push(id.clone());
        }
        if let Some(alert) = &self.doorbell {
            if !alert.camera_id.is_empty() && !wanted.contains(&alert.camera_id) {
                wanted.push(alert.camera_id.clone());
            }
        }
        wanted
    }

    /// Starts the streams that are wanted and stops the ones that no longer are.
    pub(crate) fn sync_streams(&mut self) {
        let wanted = self.wanted_streams();
        let running: Vec<String> = self.cameras.streams.keys().cloned().collect();
        for id in running {
            if !wanted.contains(&id) {
                self.stop_stream(&id, FeedState::Idle);
            }
        }
        for id in wanted {
            let ended = matches!(self.cameras.feeds.get(&id), Some(FeedState::Unavailable(_)));
            if !self.cameras.streams.contains_key(&id) && !ended {
                self.start_stream(&id);
            }
        }
        self.rebuild_camera_list();
    }

    fn start_stream(&mut self, id: &str) {
        if self.cameras.decoder_ok == Some(false) {
            self.cameras.feeds.insert(
                id.to_string(),
                FeedState::Unavailable(no_decoder_message().into()),
            );
            return;
        }
        let mut stream = Stream {
            decoder: None,
            requested_at: Instant::now(),
            live: false,
        };
        if self.cameras.is_eufy(id) {
            let Some(handle) = &self.cameras.eufy else {
                return;
            };
            handle.start_livestream(id);
        } else if let Some(feed) = self.cameras.rtsp.iter().find(|f| f.id == id) {
            match decode::spawn_url_decoder(self.cameras.decoder.clone(), &feed.rtsp_url) {
                Ok(decoder) => stream.decoder = Some(self.forward_frames(id, decoder)),
                Err(err) => {
                    self.cameras.feeds.insert(
                        id.to_string(),
                        FeedState::Unavailable(trf!(
                            "The video could not be opened. {reason}",
                            reason = format!("{err:#}")
                        )),
                    );
                    return;
                }
            }
        } else {
            return;
        }
        self.cameras.streams.insert(id.to_string(), stream);
        self.cameras
            .feeds
            .insert(id.to_string(), FeedState::Connecting);
    }

    fn stop_stream(&mut self, id: &str, feed: FeedState) {
        if self.cameras.streams.remove(id).is_some() && self.cameras.is_eufy(id) {
            if let Some(handle) = &self.cameras.eufy {
                handle.stop_livestream(id);
            }
        }
        self.cameras.feeds.insert(id.to_string(), feed);
    }

    /// Sends a decoder's pictures to the screens. Returns the decoder, which must be kept
    /// alive for as long as the stream should run.
    fn forward_frames(&self, id: &str, mut decoder: FrameStream) -> FrameStream {
        let (_closed, placeholder) = mpsc::channel(1);
        let mut frames = std::mem::replace(&mut decoder.frames, placeholder);
        let bus = self.bus.clone();
        let tx = self.tx.clone();
        let camera_id = id.to_string();
        tokio::spawn(async move {
            let mut first = true;
            while let Some(frame) = frames.recv().await {
                if first {
                    first = false;
                    let _ = tx.send(HubMsg::Cameras(CamerasMsg::FeedLive(camera_id.clone())));
                }
                bus.publish_event(HomeEvent::CameraFrame {
                    camera_id: camera_id.clone(),
                    frame,
                });
            }
            let _ = tx.send(HubMsg::Cameras(CamerasMsg::DecoderEnded(camera_id)));
        });
        decoder
    }

    // ---- Doorbell ------------------------------------------------------------------------

    /// Shows the doorbell screen. `serial` is the camera that rang; `None` is a test ring.
    pub(crate) fn ring_doorbell(&mut self, serial: Option<String>) {
        let cameras = &self.state.cameras;
        let camera = match &serial {
            Some(serial) => cameras.iter().find(|c| &c.id == serial),
            None => cameras
                .iter()
                .find(|c| c.is_doorbell)
                .or_else(|| cameras.first()),
        };
        let alert = DoorbellAlert {
            camera_id: camera.map(|c| c.id.clone()).unwrap_or_default(),
            camera_name: camera
                .map(|c| c.name.clone())
                .unwrap_or_else(|| tr("Doorbell").into()),
            triggered_at: Local::now().format("%H:%M:%S").to_string(),
            chime_muted: false,
            remaining_secs: self.cameras.auto_dismiss_secs,
        };
        // A new ring gets a fresh attempt at the picture.
        if !alert.camera_id.is_empty() && !self.cameras.streams.contains_key(&alert.camera_id) {
            self.cameras.feeds.remove(&alert.camera_id);
        }
        self.doorbell = Some(alert.clone());
        self.publish(HomeEvent::DoorbellRang(alert));
        self.publish(HomeEvent::PlayLocalChime);
        self.sync_streams();
    }

    pub(crate) fn dismiss_doorbell(&mut self) {
        if self.doorbell.take().is_some() {
            self.publish(HomeEvent::DoorbellUpdated(None));
            self.sync_streams();
        }
    }

    pub(crate) fn tick_doorbell(&mut self) {
        let Some(alert) = self.doorbell.as_mut() else {
            return;
        };
        if alert.remaining_secs > 1 {
            alert.remaining_secs -= 1;
            let alert = alert.clone();
            self.publish(HomeEvent::DoorbellUpdated(Some(alert)));
        } else {
            self.dismiss_doorbell();
        }
    }

    // ---- Timers and results --------------------------------------------------------------

    pub(crate) fn tick_cameras(&mut self) {
        let stalled: Vec<String> = self
            .cameras
            .streams
            .iter()
            .filter(|(_, s)| !s.live && s.requested_at.elapsed() > STREAM_START_TIMEOUT)
            .map(|(id, _)| id.clone())
            .collect();
        if stalled.is_empty() {
            return;
        }
        for id in stalled {
            self.stop_stream(
                &id,
                FeedState::Unavailable(tr("The camera did not start its live view.").into()),
            );
        }
        self.rebuild_camera_list();
    }

    pub(crate) fn on_cameras_msg(&mut self, msg: CamerasMsg) {
        match msg {
            CamerasMsg::DecoderChecked(ok) => {
                self.cameras.decoder_ok = Some(ok);
                if !ok {
                    tracing::warn!(
                        "'{}' could not be started; live camera video is unavailable",
                        self.cameras.decoder.program
                    );
                }
            }
            CamerasMsg::FeedLive(id) => {
                if let Some(stream) = self.cameras.streams.get_mut(&id) {
                    stream.live = true;
                    self.cameras.feeds.insert(id, FeedState::Live);
                    self.rebuild_camera_list();
                }
            }
            CamerasMsg::DecoderEnded(id) => {
                let Some(stream) = self.cameras.streams.get(&id) else {
                    return;
                };
                let reason = stream
                    .decoder
                    .as_ref()
                    .and_then(|d| d.failure())
                    .unwrap_or_else(|| tr("The video stopped.").into());
                self.stop_stream(&id, FeedState::Unavailable(reason));
                self.rebuild_camera_list();
            }
            CamerasMsg::Eufy { connection, event } => {
                if connection == self.cameras.eufy_connection {
                    self.on_eufy_event(event);
                }
            }
        }
    }

    fn on_eufy_event(&mut self, event: EufyEvent) {
        if self.cameras.eufy.is_none() {
            return;
        }
        match event {
            EufyEvent::Connected { devices } => {
                let count = devices.len();
                self.cameras.eufy_devices = devices;
                self.set_link(IntegrationApp::Eufy, LinkStatus::Online);
                self.finish_eufy_setup(Ok(count));
                self.set_account_detail(IntegrationApp::Eufy, device_count_label(count));
                self.rebuild_camera_list();
            }
            EufyEvent::Disconnected { reason } => {
                self.finish_eufy_setup(Err(trf!(
                    "No helper answered at that address. Check that eufy-security-ws is running. ({reason})",
                    reason = reason
                )));
                if self.cameras.eufy.is_some() {
                    self.set_link(
                        IntegrationApp::Eufy,
                        LinkStatus::Offline(trf!(
                            "The Eufy helper is not reachable. {reason}",
                            reason = reason
                        )),
                    );
                    self.rebuild_camera_list();
                }
            }
            EufyEvent::HelperNeedsAttention { reason } => {
                // The helper is there; it is the helper's own Eufy sign-in that needs fixing.
                self.finish_eufy_setup(Ok(0));
                self.set_link(
                    IntegrationApp::Eufy,
                    LinkStatus::Offline(trf!(
                        "The Eufy helper is not signed in to Eufy. {reason}",
                        reason = reason
                    )),
                );
                self.rebuild_camera_list();
            }
            EufyEvent::DeviceUpdated(device) => {
                match self
                    .cameras
                    .eufy_devices
                    .iter_mut()
                    .find(|d| d.serial == device.serial)
                {
                    Some(known) => *known = device,
                    None => self.cameras.eufy_devices.push(device),
                }
                self.set_account_detail(
                    IntegrationApp::Eufy,
                    device_count_label(self.cameras.eufy_devices.len()),
                );
                self.rebuild_camera_list();
            }
            EufyEvent::Ring { serial } => self.ring_doorbell(Some(serial)),
            EufyEvent::Motion { serial, active } => {
                if let Some(device) = self
                    .cameras
                    .eufy_devices
                    .iter_mut()
                    .find(|d| d.serial == serial)
                {
                    device.motion_detected = active;
                    self.rebuild_camera_list();
                }
            }
            EufyEvent::LivestreamStarted { .. } => {}
            EufyEvent::LivestreamStopped { serial } => {
                if self.cameras.streams.remove(&serial).is_some() {
                    self.cameras.feeds.insert(
                        serial,
                        FeedState::Unavailable(
                            tr("The camera ended the live view. Tap to start it again.").into(),
                        ),
                    );
                    self.rebuild_camera_list();
                }
            }
            EufyEvent::Video {
                serial,
                codec,
                data,
            } => {
                let Some(stream) = self.cameras.streams.get(&serial) else {
                    return;
                };
                if stream.decoder.is_none() {
                    match decode::spawn_pipe_decoder(self.cameras.decoder.clone(), codec) {
                        Ok(decoder) => {
                            let decoder = self.forward_frames(&serial, decoder);
                            if let Some(stream) = self.cameras.streams.get_mut(&serial) {
                                stream.decoder = Some(decoder);
                            }
                        }
                        Err(err) => {
                            self.stop_stream(
                                &serial,
                                FeedState::Unavailable(trf!(
                                    "The video could not be shown. {reason}",
                                    reason = format!("{err:#}")
                                )),
                            );
                            self.rebuild_camera_list();
                            return;
                        }
                    }
                }
                if let Some(decoder) = self
                    .cameras
                    .streams
                    .get(&serial)
                    .and_then(|s| s.decoder.as_ref())
                {
                    decoder.push(data);
                }
            }
            EufyEvent::CommandFailed {
                command,
                serial,
                message,
            } => {
                // A stream that is already running is what was wanted.
                if message == tr("The live view is already running.")
                    || message.contains("already running")
                {
                    return;
                }
                tracing::warn!("Eufy {command} for {serial} failed: {message}");
                if self.cameras.streams.remove(&serial).is_some() {
                    self.cameras
                        .feeds
                        .insert(serial, FeedState::Unavailable(message));
                    self.rebuild_camera_list();
                }
            }
        }
    }

    /// Publishes the camera list as it is now.
    pub(crate) fn rebuild_camera_list(&mut self) {
        let eufy_online = self.state.link(IntegrationApp::Eufy).is_online();
        let feed = |id: &str| self.cameras.feeds.get(id).cloned().unwrap_or_default();
        let mut list: Vec<CameraFeedInfo> = self
            .cameras
            .eufy_devices
            .iter()
            .map(|device| CameraFeedInfo {
                id: device.serial.clone(),
                name: device.name.clone(),
                is_doorbell: device.is_doorbell,
                online: eufy_online,
                battery_percent: device.battery_percent,
                motion_detected: device.motion_detected,
                resolution_label: device.model.clone(),
                feed: feed(&device.serial),
            })
            .collect();
        list.extend(self.cameras.rtsp.iter().map(|cam| CameraFeedInfo {
            id: cam.id.clone(),
            name: cam.name.clone(),
            is_doorbell: cam.is_doorbell,
            online: true,
            battery_percent: None,
            motion_detected: false,
            resolution_label: "RTSP".into(),
            feed: feed(&cam.id),
        }));
        // Doorbells first, then by name.
        list.sort_by(|a, b| {
            (!a.is_doorbell, a.name.to_lowercase()).cmp(&(!b.is_doorbell, b.name.to_lowercase()))
        });
        self.state.cameras = list.clone();
        self.publish(HomeEvent::CamerasMetaUpdated(list));
    }
}
