//! Client for the `eufy-security-ws` helper (bropat/eufy-security-ws), which logs in to Eufy
//! and exposes doorbells and cameras over a local WebSocket.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::time::Duration;

use futures::{Sink, SinkExt, Stream, StreamExt};
use homeview_i18n::{tr, trf};
use serde::de::{Deserializer, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

/// Highest helper API schema this client was written against.
pub const MAX_SCHEMA_VERSION: u32 = 21;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

const START_LIVESTREAM: &str = "device.start_livestream";
const STOP_LIVESTREAM: &str = "device.stop_livestream";

/// A camera or doorbell known to the helper.
#[derive(Debug, Clone, PartialEq)]
pub struct EufyDevice {
    pub serial: String,
    pub name: String,
    pub model: String,
    pub is_doorbell: bool,
    pub battery_percent: Option<u8>,
    pub motion_detected: bool,
}

/// Something the helper reported, or a change in the connection to it.
#[derive(Debug, Clone)]
pub enum EufyEvent {
    /// The helper answered and reported its devices. Sent again with the full list when the
    /// helper re-logs in to Eufy or a device is removed.
    Connected {
        devices: Vec<EufyDevice>,
    },
    /// The connection to the helper was lost or could not be made. The client keeps retrying.
    Disconnected {
        reason: String,
    },
    /// The helper is running but is not logged in to Eufy (needs a captcha or a 2FA code, or the login failed).
    HelperNeedsAttention {
        reason: String,
    },
    /// A device changed, or appeared after `Connected`.
    DeviceUpdated(EufyDevice),
    Ring {
        serial: String,
    },
    Motion {
        serial: String,
        active: bool,
    },
    LivestreamStarted {
        serial: String,
    },
    LivestreamStopped {
        serial: String,
    },
    /// One chunk of the camera's raw video stream (Annex-B H.264 or H.265), in arrival order.
    Video {
        serial: String,
        codec: VideoCodec,
        data: Vec<u8>,
    },
    /// A command the caller sent was refused; `message` is fit to show a person.
    CommandFailed {
        command: String,
        serial: String,
        message: String,
    },
}

/// The compression format of a livestream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    H265,
}

/// How long the client waits between connection attempts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientOptions {
    /// Delay after the first failure; it doubles after each further failure.
    pub retry_initial: Duration,
    /// Upper limit for the delay.
    pub retry_max: Duration,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            retry_initial: Duration::from_secs(2),
            retry_max: Duration::from_secs(30),
        }
    }
}

enum Command {
    Start(String),
    Stop(String),
    Shutdown,
}

/// Sends commands to a running client; cheap to clone.
#[derive(Clone)]
pub struct EufyHandle {
    commands: mpsc::UnboundedSender<Command>,
}

impl EufyHandle {
    /// Asks the camera to start streaming; video arrives as `EufyEvent::Video`.
    pub fn start_livestream(&self, serial: &str) {
        let _ = self.commands.send(Command::Start(serial.to_string()));
    }

    /// Asks the camera to stop streaming.
    pub fn stop_livestream(&self, serial: &str) {
        let _ = self.commands.send(Command::Stop(serial.to_string()));
    }

    /// Stops the client and closes the socket.
    pub fn shutdown(&self) {
        let _ = self.commands.send(Command::Shutdown);
    }
}

/// Connects to the helper at `ws_url` (e.g. "ws://127.0.0.1:3000") and keeps the connection alive,
/// retrying with a growing delay (2 s up to 30 s). Events arrive on the returned receiver.
/// Must be called from within a Tokio runtime. Dropping the receiver also stops the client.
pub fn spawn_eufy_client(ws_url: String) -> (EufyHandle, mpsc::UnboundedReceiver<EufyEvent>) {
    spawn_eufy_client_with(ws_url, ClientOptions::default())
}

/// Like [`spawn_eufy_client`], with explicit retry delays.
pub fn spawn_eufy_client_with(
    ws_url: String,
    options: ClientOptions,
) -> (EufyHandle, mpsc::UnboundedReceiver<EufyEvent>) {
    let (command_tx, command_rx) = mpsc::unbounded_channel();
    let (event_tx, event_rx) = mpsc::unbounded_channel();
    let inbox = Inbox {
        rx: command_rx,
        open: true,
    };
    tokio::spawn(run_client(ws_url, options, inbox, event_tx));
    (
        EufyHandle {
            commands: command_tx,
        },
        event_rx,
    )
}

/// True if `device_type` is one of the doorbell models in eufy-security-client's `DeviceType`.
pub fn is_doorbell_type(device_type: i64) -> bool {
    // Same set as `Device.isDoorbell` in eufy-security-client (src/http/device.ts): DOORBELL,
    // BATTERY_DOORBELL, BATTERY_DOORBELL_2, BATTERY_DOORBELL_PLUS, DOORBELL_SOLO,
    // BATTERY_DOORBELL_PLUS_E340, BATTERY_DOORBELL_C30, BATTERY_DOORBELL_C31, LOCK_85V0.
    matches!(device_type, 5 | 7 | 16 | 91 | 93 | 94 | 95 | 96 | 203)
}

// ---------------------------------------------------------------------------------------------
// Wire format
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct Incoming {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(rename = "messageId", default)]
    message_id: Option<String>,
    #[serde(default)]
    success: Option<bool>,
    #[serde(rename = "errorCode", default)]
    error_code: Option<String>,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    event: Option<IncomingEvent>,
    #[serde(rename = "maxSchemaVersion", default)]
    max_schema_version: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct IncomingEvent {
    #[serde(default)]
    source: String,
    #[serde(default)]
    event: String,
    #[serde(rename = "serialNumber", default)]
    serial_number: Option<String>,
    #[serde(default)]
    state: Option<Value>,
    #[serde(default)]
    name: Option<Value>,
    #[serde(default)]
    value: Option<Value>,
    #[serde(default)]
    buffer: Option<NodeBuffer>,
    #[serde(default)]
    metadata: Option<Value>,
    #[serde(default)]
    device: Option<Value>,
    #[serde(default)]
    error: Option<Value>,
}

/// A Node.js `Buffer` as `JSON.stringify` writes it: `{"type":"Buffer","data":[1,2,...]}`.
#[derive(Debug, Deserialize)]
struct NodeBuffer {
    data: ByteArray,
}

/// A JSON array of numbers read straight into bytes, without building a `serde_json::Value`.
#[derive(Debug)]
struct ByteArray(Vec<u8>);

impl<'de> Deserialize<'de> for ByteArray {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Bytes;

        impl<'de> Visitor<'de> for Bytes {
            type Value = ByteArray;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an array of byte values")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<ByteArray, A::Error> {
                // serde_json gives no length hint; start large enough for a typical video chunk.
                let mut bytes = Vec::with_capacity(seq.size_hint().unwrap_or(16 * 1024));
                while let Some(byte) = seq.next_element::<u8>()? {
                    bytes.push(byte);
                }
                Ok(ByteArray(bytes))
            }
        }

        deserializer.deserialize_seq(Bytes)
    }
}

// ---------------------------------------------------------------------------------------------
// Pure parsing helpers
// ---------------------------------------------------------------------------------------------

/// Whether a `start_listening` result says the helper is logged in to Eufy.
fn driver_connected(result: &Value) -> bool {
    result
        .pointer("/state/driver/connected")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

enum Listed {
    /// Schema 13+: only the serial number; properties are fetched separately.
    Serial(String),
    /// Schema 0-12: the whole device object.
    Full(EufyDevice),
}

fn listed_devices(result: &Value) -> Vec<Listed> {
    let Some(entries) = result.pointer("/state/devices").and_then(Value::as_array) else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|entry| match entry {
            Value::String(serial) => Some(Listed::Serial(serial.clone())),
            Value::Object(_) => {
                let serial = entry.get("serialNumber")?.as_str()?;
                Some(Listed::Full(device_from_properties(serial, entry)))
            }
            _ => None,
        })
        .collect()
}

fn serial_of(device: Option<&Value>) -> Option<String> {
    match device? {
        Value::String(serial) => Some(serial.clone()),
        other => Some(other.get("serialNumber")?.as_str()?.to_string()),
    }
}

fn is_doorbell(device_type: Option<i64>, model: &str, name: &str) -> bool {
    match device_type {
        Some(device_type) => is_doorbell_type(device_type),
        None => {
            model.to_lowercase().contains("doorbell") || name.to_lowercase().contains("doorbell")
        }
    }
}

fn percent(value: &Value) -> Option<u8> {
    let number = value.as_f64()?;
    Some(number.round().clamp(0.0, 100.0) as u8)
}

fn device_from_properties(serial: &str, properties: &Value) -> EufyDevice {
    let text = |key: &str| properties.get(key).and_then(Value::as_str);
    let name = text("name").unwrap_or(serial).to_string();
    let model = text("model").unwrap_or_default().to_string();
    let device_type = properties.get("type").and_then(Value::as_i64);
    EufyDevice {
        serial: serial.to_string(),
        is_doorbell: is_doorbell(device_type, &model, &name),
        name,
        model,
        battery_percent: properties.get("battery").and_then(percent),
        motion_detected: properties
            .get("motionDetected")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

fn apply_property(device: &mut EufyDevice, name: &str, value: &Value) {
    match name {
        "battery" => device.battery_percent = percent(value),
        "name" => {
            if let Some(text) = value.as_str() {
                device.name = text.to_string();
            }
        }
        "motionDetected" => {
            if let Some(active) = value.as_bool() {
                device.motion_detected = active;
            }
        }
        _ => {}
    }
}

/// The helper sends the name of eufy-security-client's `VideoCodec` enum member ("H264", "H265"
/// or "UNKNOWN"); the enum's numbers (0, 1) are accepted too.
fn video_codec(metadata: Option<&Value>) -> Option<VideoCodec> {
    match metadata?.get("videoCodec")? {
        Value::String(name) if name.eq_ignore_ascii_case("H264") => Some(VideoCodec::H264),
        Value::String(name) if name.eq_ignore_ascii_case("H265") => Some(VideoCodec::H265),
        Value::Number(number) => match number.as_i64() {
            Some(0) => Some(VideoCodec::H264),
            Some(1) => Some(VideoCodec::H265),
            _ => None,
        },
        _ => None,
    }
}

/// Turns one of the helper's error codes into a sentence fit to show a person.
fn describe_error(code: &str) -> String {
    match code {
        "device_not_found" => tr("The Eufy helper does not know this camera.").to_string(),
        "station_not_found" => {
            tr("The Eufy helper does not know this camera's base station.").to_string()
        }
        "station_not_connected" | "station_connection_timeout" => {
            tr("The camera's base station did not answer.").to_string()
        }
        "device_not_supported" => tr("This device does not support live video.").to_string(),
        "device_livestream_already_running" => tr("The live view is already running.").to_string(),
        "device_livestream_not_running" => tr("The live view is not running.").to_string(),
        "schema_incompatible" => {
            tr("The Eufy helper does not support this protocol version.").to_string()
        }
        "unknown_command" => tr("The Eufy helper does not know this command.").to_string(),
        "unknown_error" | "" => tr("The Eufy helper reported an unknown error.").to_string(),
        other => trf!(
            "The Eufy helper refused the command ({other}).",
            other = other
        ),
    }
}

// ---------------------------------------------------------------------------------------------
// Protocol state machine (no I/O)
// ---------------------------------------------------------------------------------------------

#[derive(Debug)]
enum Pending {
    SetSchema,
    StartListening,
    Properties {
        serial: String,
    },
    Livestream {
        command: &'static str,
        serial: String,
    },
}

#[derive(Debug)]
enum Output {
    /// A text message to send to the helper.
    Send(String),
    Event(EufyEvent),
    /// The connection is of no use and must be dropped.
    Fatal(String),
}

/// Everything the client knows about one connection to the helper.
#[derive(Default)]
struct Session {
    next_id: u64,
    pending: HashMap<String, Pending>,
    /// The helper accepted `start_listening`.
    listening: bool,
    /// `Connected` was emitted for the current device list.
    announced: bool,
    /// Serials in the order the helper listed them.
    order: Vec<String>,
    devices: HashMap<String, EufyDevice>,
    /// Devices whose properties are still awaited before `Connected` can be emitted.
    awaiting: Option<HashSet<String>>,
    streaming: BTreeSet<String>,
    warned_codec: bool,
}

impl Session {
    fn request(&mut self, pending: Pending, mut body: Value) -> Output {
        self.next_id += 1;
        let id = format!("homeview-{}", self.next_id);
        body["messageId"] = json!(id);
        self.pending.insert(id, pending);
        Output::Send(body.to_string())
    }

    fn request_properties(&mut self, serial: &str) -> Output {
        self.request(
            Pending::Properties {
                serial: serial.to_string(),
            },
            json!({ "command": "device.get_properties", "serialNumber": serial }),
        )
    }

    fn start_listening(&mut self) -> Output {
        self.request(
            Pending::StartListening,
            json!({ "command": "start_listening" }),
        )
    }

    /// Handles a livestream command from the caller.
    fn livestream_command(&mut self, command: &'static str, serial: &str) -> Vec<Output> {
        if self.listening {
            let pending = Pending::Livestream {
                command,
                serial: serial.to_string(),
            };
            vec![self.request(
                pending,
                json!({ "command": command, "serialNumber": serial }),
            )]
        } else if command == START_LIVESTREAM {
            vec![Output::Event(not_connected(serial))]
        } else {
            Vec::new()
        }
    }

    fn device_list(&self) -> Vec<EufyDevice> {
        self.order
            .iter()
            .filter_map(|serial| self.devices.get(serial).cloned())
            .collect()
    }

    /// Handles one text message from the helper.
    fn handle_text(&mut self, text: &str) -> Vec<Output> {
        let message: Incoming = match serde_json::from_str(text) {
            Ok(message) => message,
            Err(err) => {
                tracing::debug!("ignoring a message from eufy-security-ws: {err}");
                return Vec::new();
            }
        };
        let mut out = Vec::new();
        match message.kind.as_str() {
            "version" => {
                let schema = message
                    .max_schema_version
                    .unwrap_or(MAX_SCHEMA_VERSION)
                    .min(MAX_SCHEMA_VERSION);
                out.push(self.request(
                    Pending::SetSchema,
                    json!({ "command": "set_api_schema", "schemaVersion": schema }),
                ));
            }
            "result" => self.on_result(message, &mut out),
            "event" => {
                if let Some(event) = message.event {
                    self.on_event(event, &mut out);
                }
            }
            _ => {}
        }
        out
    }

    fn on_result(&mut self, message: Incoming, out: &mut Vec<Output>) {
        let Some(pending) = message
            .message_id
            .as_ref()
            .and_then(|id| self.pending.remove(id))
        else {
            return;
        };
        let ok = message.success == Some(true);
        let code = message.error_code.unwrap_or_default();
        match pending {
            Pending::SetSchema if ok => out.push(self.start_listening()),
            Pending::StartListening if ok => {
                self.listening = true;
                self.on_state(message.result.as_ref().unwrap_or(&Value::Null), out);
            }
            Pending::SetSchema | Pending::StartListening => out.push(Output::Fatal(trf!(
                "The Eufy helper refused to start: {reason}",
                reason = describe_error(&code)
            ))),
            Pending::Properties { serial } => {
                let properties = message
                    .result
                    .as_ref()
                    .filter(|_| ok)
                    .and_then(|result| result.get("properties"));
                self.on_properties(serial, properties, out);
            }
            Pending::Livestream { command, serial } => {
                let harmless =
                    command == STOP_LIVESTREAM && code == "device_livestream_not_running";
                if !ok && !harmless {
                    out.push(Output::Event(EufyEvent::CommandFailed {
                        command: command.to_string(),
                        serial,
                        message: describe_error(&code),
                    }));
                }
            }
        }
    }

    /// Handles the state returned by `start_listening`.
    fn on_state(&mut self, result: &Value, out: &mut Vec<Output>) {
        self.pending
            .retain(|_, pending| !matches!(pending, Pending::Properties { .. }));
        self.order.clear();
        self.devices.clear();
        self.awaiting = None;
        self.announced = false;

        if !driver_connected(result) {
            out.push(attention(tr(
                "The Eufy helper is running but is not logged in to Eufy.",
            )));
            return;
        }

        let mut awaiting = HashSet::new();
        for listed in listed_devices(result) {
            match listed {
                Listed::Serial(serial) => {
                    if awaiting.insert(serial.clone()) {
                        self.order.push(serial.clone());
                        out.push(self.request_properties(&serial));
                    }
                }
                Listed::Full(device) => {
                    self.order.push(device.serial.clone());
                    self.devices.insert(device.serial.clone(), device);
                }
            }
        }
        self.awaiting = Some(awaiting);
        self.finish_listing(out);
    }

    fn finish_listing(&mut self, out: &mut Vec<Output>) {
        if self.awaiting.as_ref().is_some_and(HashSet::is_empty) {
            self.awaiting = None;
            self.announced = true;
            out.push(Output::Event(EufyEvent::Connected {
                devices: self.device_list(),
            }));
        }
    }

    fn on_properties(&mut self, serial: String, properties: Option<&Value>, out: &mut Vec<Output>) {
        let initial = self
            .awaiting
            .as_mut()
            .is_some_and(|awaiting| awaiting.remove(&serial));
        match properties {
            Some(properties) => {
                let device = device_from_properties(&serial, properties);
                let previous = self.devices.insert(serial, device.clone());
                if !initial && previous.as_ref() != Some(&device) {
                    out.push(Output::Event(EufyEvent::DeviceUpdated(device)));
                }
            }
            None => {
                tracing::warn!("eufy-security-ws did not return the properties of {serial}");
                self.order.retain(|known| known != &serial);
            }
        }
        if initial {
            self.finish_listing(out);
        }
    }

    fn on_event(&mut self, event: IncomingEvent, out: &mut Vec<Output>) {
        let state = event.state.as_ref().and_then(Value::as_bool);
        match (event.source.as_str(), event.event.as_str()) {
            ("driver", "captcha request") => out.push(attention(tr(
                "Eufy is asking for a captcha before the helper can log in.",
            ))),
            ("driver", "verify code") => out.push(attention(tr(
                "Eufy is asking for a verification code before the helper can log in.",
            ))),
            ("driver", "connection error") => {
                // A JavaScript Error usually serialises to `{}`, so the detail is often missing.
                let detail = event
                    .error
                    .as_ref()
                    .and_then(|error| error.get("message"))
                    .and_then(Value::as_str);
                out.push(attention(&match detail {
                    Some(detail) => {
                        trf!(
                            "The Eufy helper could not log in to Eufy: {detail}",
                            detail = detail
                        )
                    }
                    None => tr("The Eufy helper could not log in to Eufy.").to_string(),
                }));
            }
            ("driver", "disconnected") => out.push(attention(tr(
                "The Eufy helper lost its connection to Eufy.",
            ))),
            ("driver", "connected") => {
                if self.listening {
                    out.push(self.start_listening());
                }
            }
            ("device", "device added") => {
                let Some(serial) = serial_of(event.device.as_ref()) else {
                    return;
                };
                let collecting = self.awaiting.is_some();
                if (collecting || self.announced) && !self.order.contains(&serial) {
                    self.order.push(serial.clone());
                    if let Some(awaiting) = self.awaiting.as_mut() {
                        awaiting.insert(serial.clone());
                    }
                    out.push(self.request_properties(&serial));
                }
            }
            ("device", "device removed") => {
                let Some(serial) = serial_of(event.device.as_ref()) else {
                    return;
                };
                self.order.retain(|known| known != &serial);
                self.devices.remove(&serial);
                self.streaming.remove(&serial);
                if let Some(awaiting) = self.awaiting.as_mut() {
                    awaiting.remove(&serial);
                    self.finish_listing(out);
                } else if self.announced {
                    out.push(Output::Event(EufyEvent::Connected {
                        devices: self.device_list(),
                    }));
                }
            }
            ("device", "rings") => {
                if let (Some(serial), Some(true)) = (event.serial_number, state) {
                    out.push(Output::Event(EufyEvent::Ring { serial }));
                }
            }
            ("device", "motion detected" | "person detected") => {
                if let (Some(serial), Some(active)) = (event.serial_number, state) {
                    out.push(Output::Event(EufyEvent::Motion { serial, active }));
                }
            }
            ("device", "property changed") => {
                let name = event.name.as_ref().and_then(Value::as_str);
                let (Some(serial), Some(name)) = (event.serial_number, name) else {
                    return;
                };
                let Some(device) = self.devices.get_mut(&serial) else {
                    return;
                };
                let before = device.clone();
                apply_property(device, name, event.value.as_ref().unwrap_or(&Value::Null));
                if *device != before {
                    out.push(Output::Event(EufyEvent::DeviceUpdated(device.clone())));
                }
            }
            ("device", "livestream started") => {
                if let Some(serial) = event.serial_number {
                    self.streaming.insert(serial.clone());
                    out.push(Output::Event(EufyEvent::LivestreamStarted { serial }));
                }
            }
            ("device", "livestream stopped") => {
                if let Some(serial) = event.serial_number {
                    self.streaming.remove(&serial);
                    out.push(Output::Event(EufyEvent::LivestreamStopped { serial }));
                }
            }
            ("device", "livestream video data") => {
                let (Some(serial), Some(buffer)) = (event.serial_number, event.buffer) else {
                    return;
                };
                let data = buffer.data.0;
                match video_codec(event.metadata.as_ref()) {
                    Some(_) if data.is_empty() => {}
                    Some(codec) => out.push(Output::Event(EufyEvent::Video {
                        serial,
                        codec,
                        data,
                    })),
                    None if !self.warned_codec => {
                        self.warned_codec = true;
                        tracing::warn!(
                            "dropping video from {serial}: unknown codec {:?}",
                            event.metadata
                        );
                    }
                    None => {}
                }
            }
            _ => {}
        }
    }
}

fn attention(reason: &str) -> Output {
    Output::Event(EufyEvent::HelperNeedsAttention {
        reason: reason.to_string(),
    })
}

fn not_connected(serial: &str) -> EufyEvent {
    EufyEvent::CommandFailed {
        command: START_LIVESTREAM.to_string(),
        serial: serial.to_string(),
        message: tr("The Eufy helper is not connected.").to_string(),
    }
}

// ---------------------------------------------------------------------------------------------
// Socket handling
// ---------------------------------------------------------------------------------------------

/// Commands from the handles; stays quiet forever once every handle is gone.
struct Inbox {
    rx: mpsc::UnboundedReceiver<Command>,
    open: bool,
}

impl Inbox {
    async fn next(&mut self) -> Command {
        if self.open {
            match self.rx.recv().await {
                Some(command) => return command,
                None => self.open = false,
            }
        }
        std::future::pending().await
    }
}

enum End {
    /// The caller asked to stop, or stopped listening.
    Stop,
    Lost(String),
}

type Events = mpsc::UnboundedSender<EufyEvent>;

/// Answers a command that arrives while there is no connection. Returns true on shutdown.
fn refuse_offline(command: Command, events: &Events) -> bool {
    match command {
        Command::Shutdown => true,
        Command::Start(serial) => events.send(not_connected(&serial)).is_err(),
        Command::Stop(_) => false,
    }
}

async fn run_client(url: String, options: ClientOptions, mut inbox: Inbox, events: Events) {
    let mut delay = options.retry_initial;
    loop {
        let mut reached_helper = false;
        let reason = match run_connection(&url, &mut inbox, &events, &mut reached_helper).await {
            End::Stop => return,
            End::Lost(reason) => reason,
        };
        if reached_helper {
            delay = options.retry_initial;
        }
        tracing::debug!("eufy-security-ws ({url}): {reason}; retrying in {delay:?}");
        if events.send(EufyEvent::Disconnected { reason }).is_err() {
            return;
        }

        let sleep = tokio::time::sleep(delay);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = &mut sleep => break,
                command = inbox.next() => {
                    if refuse_offline(command, &events) {
                        return;
                    }
                }
                _ = events.closed() => return,
            }
        }
        delay = delay.saturating_mul(2).min(options.retry_max);
    }
}

async fn run_connection(
    url: &str,
    inbox: &mut Inbox,
    events: &Events,
    reached_helper: &mut bool,
) -> End {
    let connecting = tokio::time::timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(url));
    tokio::pin!(connecting);
    let socket = loop {
        tokio::select! {
            result = &mut connecting => match result {
                Ok(Ok((socket, _))) => break socket,
                Ok(Err(err)) => {
                    return End::Lost(trf!(
                        "Could not reach the Eufy helper at {url}: {err}",
                        url = url,
                        err = err
                    ))
                }
                Err(_) => {
                    return End::Lost(trf!("The Eufy helper at {url} did not answer.", url = url))
                }
            },
            command = inbox.next() => {
                if refuse_offline(command, events) {
                    return End::Stop;
                }
            }
            _ = events.closed() => return End::Stop,
        }
    };
    tracing::info!("connected to eufy-security-ws at {url}");

    let (mut sink, mut stream) = socket.split();
    let mut session = Session::default();
    let end = pump(&mut sink, &mut stream, &mut session, inbox, events).await;
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, sink.close()).await;

    *reached_helper = session.listening;
    if matches!(end, End::Lost(_)) {
        for serial in std::mem::take(&mut session.streaming) {
            let _ = events.send(EufyEvent::LivestreamStopped { serial });
        }
    }
    end
}

/// Moves messages between the socket, the session and the caller until the connection ends.
async fn pump<W, R>(
    sink: &mut W,
    stream: &mut R,
    session: &mut Session,
    inbox: &mut Inbox,
    events: &Events,
) -> End
where
    W: Sink<Message, Error = WsError> + Unpin,
    R: Stream<Item = Result<Message, WsError>> + Unpin,
{
    let deadline = tokio::time::sleep(HANDSHAKE_TIMEOUT);
    tokio::pin!(deadline);
    loop {
        let outputs = tokio::select! {
            message = stream.next() => match message {
                Some(Ok(Message::Text(text))) => session.handle_text(&text),
                Some(Ok(Message::Close(_))) | None => {
                    return End::Lost(tr("The Eufy helper closed the connection.").to_string())
                }
                Some(Ok(_)) => Vec::new(),
                Some(Err(err)) => {
                    return End::Lost(trf!(
                        "The connection to the Eufy helper failed: {err}",
                        err = err
                    ))
                }
            },
            command = inbox.next() => match command {
                Command::Shutdown => return End::Stop,
                Command::Start(serial) => session.livestream_command(START_LIVESTREAM, &serial),
                Command::Stop(serial) => session.livestream_command(STOP_LIVESTREAM, &serial),
            },
            _ = &mut deadline, if !session.listening => {
                return End::Lost(tr("The Eufy helper did not answer in time.").to_string())
            }
            _ = events.closed() => return End::Stop,
        };
        for output in outputs {
            match output {
                Output::Send(text) => {
                    if let Err(err) = sink.send(Message::Text(text)).await {
                        return End::Lost(trf!(
                            "The connection to the Eufy helper failed: {err}",
                            err = err
                        ));
                    }
                }
                Output::Event(event) => {
                    if events.send(event).is_err() {
                        return End::Stop;
                    }
                }
                Output::Fatal(reason) => return End::Lost(reason),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(outputs: Vec<Output>) -> Vec<EufyEvent> {
        outputs
            .into_iter()
            .filter_map(|output| match output {
                Output::Event(event) => Some(event),
                _ => None,
            })
            .collect()
    }

    fn sent(outputs: &[Output]) -> Vec<Value> {
        outputs
            .iter()
            .filter_map(|output| match output {
                Output::Send(text) => serde_json::from_str(text).ok(),
                _ => None,
            })
            .collect()
    }

    /// Runs the handshake and returns a session that has announced `devices`.
    fn listening_session(devices: &[(&str, Value)]) -> Session {
        let mut session = Session::default();
        let out = session.handle_text(
            r#"{"type":"version","driverVersion":"3.1.0","serverVersion":"1.9.3","minSchemaVersion":0,"maxSchemaVersion":21}"#,
        );
        let schema = sent(&out).remove(0);
        assert_eq!(schema["command"], "set_api_schema");
        let out = session.handle_text(
            &json!({"type":"result","success":true,"messageId":schema["messageId"],"result":{}})
                .to_string(),
        );
        let listen = sent(&out).remove(0);
        assert_eq!(listen["command"], "start_listening");
        let serials: Vec<&str> = devices.iter().map(|(serial, _)| *serial).collect();
        let out = session.handle_text(
            &json!({"type":"result","success":true,"messageId":listen["messageId"],"result":{"state":{
                "driver":{"version":"3.1.0","connected":true,"pushConnected":true,"mqttConnected":false},
                "stations":[],"devices":serials}}})
            .to_string(),
        );
        for request in sent(&out) {
            assert_eq!(request["command"], "device.get_properties");
            let serial = request["serialNumber"].as_str().unwrap().to_string();
            let properties = &devices.iter().find(|(s, _)| *s == serial).unwrap().1;
            session.handle_text(
                &json!({"type":"result","success":true,"messageId":request["messageId"],
                    "result":{"serialNumber":serial,"properties":properties}})
                .to_string(),
            );
        }
        assert!(session.announced);
        session
    }

    #[test]
    fn detects_eufy_doorbell_ring_events() {
        let mut session = Session::default();
        let ring = r#"{
            "type": "event",
            "event": {
                "source": "device",
                "event": "rings",
                "serialNumber": "T8210N0023",
                "state": true
            }
        }"#;
        let rung = events(session.handle_text(ring));
        assert!(matches!(&rung[..], [EufyEvent::Ring { serial }] if serial == "T8210N0023"));

        let ring_ended = ring.replace("true", "false");
        assert!(events(session.handle_text(&ring_ended)).is_empty());

        let motion_only = ring.replace("rings", "motion detected");
        let moved = events(session.handle_text(&motion_only));
        assert!(matches!(
            &moved[..],
            [EufyEvent::Motion { serial, active: true }] if serial == "T8210N0023"
        ));
    }

    #[test]
    fn node_buffer_decodes_into_bytes() {
        let buffer: NodeBuffer =
            serde_json::from_str(r#"{"type":"Buffer","data":[0,0,0,1,103,255]}"#).unwrap();
        assert_eq!(buffer.data.0, vec![0, 0, 0, 1, 103, 255]);

        let empty: NodeBuffer = serde_json::from_str(r#"{"type":"Buffer","data":[]}"#).unwrap();
        assert!(empty.data.0.is_empty());

        assert!(serde_json::from_str::<NodeBuffer>(r#"{"type":"Buffer","data":[256]}"#).is_err());
        assert!(serde_json::from_str::<NodeBuffer>(r#"{"type":"Buffer","data":"AAE="}"#).is_err());
    }

    #[test]
    fn large_video_chunk_survives_the_round_trip() {
        let bytes: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let text =
            json!({"type":"event","event":{"source":"device","event":"livestream video data",
            "serialNumber":"T8210N0023","buffer":{"type":"Buffer","data":bytes},
            "metadata":{"videoCodec":"H264","videoFPS":15,"videoHeight":1080,"videoWidth":1920}}})
            .to_string();
        let mut session = Session::default();
        match &events(session.handle_text(&text))[..] {
            [EufyEvent::Video {
                serial,
                codec,
                data,
            }] => {
                assert_eq!(serial, "T8210N0023");
                assert_eq!(*codec, VideoCodec::H264);
                assert_eq!(data, &bytes);
            }
            other => panic!("unexpected events: {other:?}"),
        }
    }

    #[test]
    fn video_codec_follows_the_client_library_names() {
        let codec = |value: Value| video_codec(Some(&json!({ "videoCodec": value })));
        assert_eq!(codec(json!("H264")), Some(VideoCodec::H264));
        assert_eq!(codec(json!("H265")), Some(VideoCodec::H265));
        assert_eq!(codec(json!(0)), Some(VideoCodec::H264));
        assert_eq!(codec(json!(1)), Some(VideoCodec::H265));
        assert_eq!(codec(json!("UNKNOWN")), None);
        assert_eq!(codec(json!(-1)), None);
        assert_eq!(video_codec(None), None);
    }

    #[test]
    fn doorbells_are_recognised_by_device_type() {
        for doorbell in [5, 7, 16, 91, 93, 94, 95, 96, 203] {
            assert!(is_doorbell_type(doorbell), "type {doorbell}");
        }
        // Station, eufyCam, eufyCam 2C, indoor camera, wifi lock.
        for other in [0, 1, 8, 30, 51] {
            assert!(!is_doorbell_type(other), "type {other}");
        }

        let wired = device_from_properties("A", &json!({"name":"Front","model":"T8200","type":5}));
        assert!(wired.is_doorbell);
        // The type wins over a misleading name.
        let camera = device_from_properties("B", &json!({"name":"Doorbell view","type":8}));
        assert!(!camera.is_doorbell);
        // Without a type, the model or the name decides.
        let by_model = device_from_properties("C", &json!({"model":"Video Doorbell 2K"}));
        assert!(by_model.is_doorbell);
        let by_name = device_from_properties("D", &json!({"name":"Front DOORBELL"}));
        assert!(by_name.is_doorbell);
        let plain = device_from_properties("E", &json!({"name":"Garden"}));
        assert!(!plain.is_doorbell);
    }

    #[test]
    fn device_properties_are_read() {
        let device = device_from_properties(
            "T8210N0023",
            &json!({"name":"Front door","model":"T8210","type":7,"battery":83,"motionDetected":true}),
        );
        assert_eq!(
            device,
            EufyDevice {
                serial: "T8210N0023".to_string(),
                name: "Front door".to_string(),
                model: "T8210".to_string(),
                is_doorbell: true,
                battery_percent: Some(83),
                motion_detected: true,
            }
        );
        let bare = device_from_properties("X1", &json!({}));
        assert_eq!(bare.name, "X1");
        assert_eq!(bare.battery_percent, None);
        assert_eq!(percent(&json!(140)), Some(100));
        assert_eq!(percent(&json!(-3)), Some(0));
    }

    #[test]
    fn driver_not_connected_asks_for_attention() {
        assert!(!driver_connected(
            &json!({"state":{"driver":{"connected":false}}})
        ));
        assert!(driver_connected(
            &json!({"state":{"driver":{"connected":true}}})
        ));

        let mut session = Session::default();
        let out = session.handle_text(r#"{"type":"version","maxSchemaVersion":21}"#);
        let schema = sent(&out).remove(0);
        let out = session.handle_text(
            &json!({"type":"result","success":true,"messageId":schema["messageId"],"result":{}})
                .to_string(),
        );
        let listen = sent(&out).remove(0);
        let out = session.handle_text(
            &json!({"type":"result","success":true,"messageId":listen["messageId"],"result":{"state":{
                "driver":{"version":"3.1.0","connected":false,"pushConnected":false,"mqttConnected":false},
                "stations":[],"devices":[]}}})
            .to_string(),
        );
        assert!(sent(&out).is_empty());
        assert!(matches!(
            &events(out)[..],
            [EufyEvent::HelperNeedsAttention { .. }]
        ));

        for event in [
            "captcha request",
            "verify code",
            "connection error",
            "disconnected",
        ] {
            let text = json!({"type":"event","event":{"source":"driver","event":event,"error":{}}});
            let out = events(session.handle_text(&text.to_string()));
            assert!(
                matches!(&out[..], [EufyEvent::HelperNeedsAttention { .. }]),
                "{event}"
            );
        }

        // Once the helper logs in, the device list is requested again.
        let out = session
            .handle_text(r#"{"type":"event","event":{"source":"driver","event":"connected"}}"#);
        assert_eq!(sent(&out)[0]["command"], "start_listening");
    }

    #[test]
    fn station_events_are_not_mistaken_for_driver_or_device_events() {
        let mut session = listening_session(&[("CAM1", json!({"name":"Garden","type":8}))]);
        for text in [
            r#"{"type":"event","event":{"source":"station","event":"disconnected","serialNumber":"HB1"}}"#,
            r#"{"type":"event","event":{"source":"station","event":"connected","serialNumber":"HB1"}}"#,
            r#"{"type":"event","event":{"source":"station","event":"property changed","serialNumber":"CAM1","name":"name","value":"x"}}"#,
        ] {
            assert!(session.handle_text(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn schema_version_is_capped_and_follows_older_servers() {
        let schema_for = |max: u32| {
            let mut session = Session::default();
            let out = session.handle_text(
                &json!({"type":"version","minSchemaVersion":0,"maxSchemaVersion":max}).to_string(),
            );
            sent(&out)[0]["schemaVersion"].as_u64()
        };
        assert_eq!(schema_for(21), Some(21));
        assert_eq!(schema_for(34), Some(21));
        assert_eq!(schema_for(12), Some(12));
    }

    #[test]
    fn older_servers_list_whole_devices() {
        let result = json!({"state":{"driver":{"connected":true},"devices":[
            {"serialNumber":"T8210N0023","name":"Front door","model":"T8210","type":7,"battery":64},
            {"name":"no serial"}
        ]}});
        let mut session = Session::default();
        let mut out = Vec::new();
        session.on_state(&result, &mut out);
        match &events(out)[..] {
            [EufyEvent::Connected { devices }] => {
                assert_eq!(devices.len(), 1);
                assert!(devices[0].is_doorbell);
                assert_eq!(devices[0].battery_percent, Some(64));
            }
            other => panic!("unexpected events: {other:?}"),
        }
    }

    #[test]
    fn property_changes_update_the_cached_device() {
        let mut session = listening_session(&[(
            "CAM1",
            json!({"name":"Garden","model":"T8113","type":8,"battery":90}),
        )]);
        let change = |name: &str, value: Value| {
            json!({"type":"event","event":{"source":"device","event":"property changed",
                "serialNumber":"CAM1","name":name,"value":value}})
            .to_string()
        };

        let out = events(session.handle_text(&change("battery", json!(55))));
        assert!(matches!(&out[..], [EufyEvent::DeviceUpdated(d)] if d.battery_percent == Some(55)));
        // The same value again is not news.
        assert!(session
            .handle_text(&change("battery", json!(55)))
            .is_empty());
        let out = events(session.handle_text(&change("name", json!("Back garden"))));
        assert!(matches!(&out[..], [EufyEvent::DeviceUpdated(d)] if d.name == "Back garden"));
        let out = events(session.handle_text(&change("motionDetected", json!(true))));
        assert!(matches!(&out[..], [EufyEvent::DeviceUpdated(d)] if d.motion_detected));
        // Properties this client does not track.
        assert!(session
            .handle_text(&change("wifiRSSI", json!(-60)))
            .is_empty());
    }

    #[test]
    fn devices_added_and_removed_later_are_reported() {
        let mut session = listening_session(&[("CAM1", json!({"name":"Garden","type":8}))]);

        let out = session.handle_text(
            r#"{"type":"event","event":{"source":"device","event":"device added","device":"BELL1"}}"#,
        );
        let request = sent(&out).remove(0);
        assert_eq!(request["command"], "device.get_properties");
        assert_eq!(request["serialNumber"], "BELL1");
        let out = events(
            session.handle_text(
                &json!({"type":"result","success":true,"messageId":request["messageId"],
                "result":{"serialNumber":"BELL1","properties":{"name":"Front door","type":7}}})
                .to_string(),
            ),
        );
        assert!(matches!(&out[..], [EufyEvent::DeviceUpdated(d)] if d.serial == "BELL1"));

        let out = events(session.handle_text(
            r#"{"type":"event","event":{"source":"device","event":"device removed","device":"CAM1"}}"#,
        ));
        match &out[..] {
            [EufyEvent::Connected { devices }] => {
                assert_eq!(devices.len(), 1);
                assert_eq!(devices[0].serial, "BELL1");
            }
            other => panic!("unexpected events: {other:?}"),
        }
    }

    #[test]
    fn command_results_are_matched_by_message_id() {
        let mut session = listening_session(&[("CAM1", json!({"name":"Garden","type":8}))]);
        let start = sent(&session.livestream_command(START_LIVESTREAM, "CAM1")).remove(0);
        let stop = sent(&session.livestream_command(STOP_LIVESTREAM, "CAM1")).remove(0);
        assert_eq!(start["command"], "device.start_livestream");
        assert_eq!(start["serialNumber"], "CAM1");
        assert_ne!(start["messageId"], stop["messageId"]);

        let failure = |id: &Value, code: &str| {
            json!({"type":"result","success":false,"messageId":id,"errorCode":code}).to_string()
        };
        // Stopping a stream that is not running is not worth reporting.
        assert!(session
            .handle_text(&failure(
                &stop["messageId"],
                "device_livestream_not_running"
            ))
            .is_empty());
        let out = events(session.handle_text(&failure(&start["messageId"], "device_not_found")));
        match &out[..] {
            [EufyEvent::CommandFailed {
                command,
                serial,
                message,
            }] => {
                assert_eq!(command, "device.start_livestream");
                assert_eq!(serial, "CAM1");
                assert_eq!(message, "The Eufy helper does not know this camera.");
            }
            other => panic!("unexpected events: {other:?}"),
        }
        // A reply to an unknown id, or a second reply to the same id, is ignored.
        assert!(session
            .handle_text(&failure(&start["messageId"], "device_not_found"))
            .is_empty());
        // Success produces no event; the helper sends `livestream started` itself.
        let again = sent(&session.livestream_command(START_LIVESTREAM, "CAM1")).remove(0);
        let ok = json!({"type":"result","success":true,"messageId":again["messageId"],"result":{"async":true}});
        assert!(session.handle_text(&ok.to_string()).is_empty());
    }

    #[test]
    fn commands_before_the_handshake_are_refused() {
        let mut session = Session::default();
        let out = session.livestream_command(START_LIVESTREAM, "CAM1");
        assert!(sent(&out).is_empty());
        assert!(matches!(
            &events(out)[..],
            [EufyEvent::CommandFailed { serial, .. }] if serial == "CAM1"
        ));
        assert!(session
            .livestream_command(STOP_LIVESTREAM, "CAM1")
            .is_empty());
    }

    #[test]
    fn refused_handshake_drops_the_connection() {
        let mut session = Session::default();
        let out = session.handle_text(r#"{"type":"version","maxSchemaVersion":21}"#);
        let schema = sent(&out).remove(0);
        let out = session.handle_text(
            &json!({"type":"result","success":false,"messageId":schema["messageId"],
                "errorCode":"schema_incompatible"})
            .to_string(),
        );
        assert!(matches!(&out[..], [Output::Fatal(_)]));
    }

    #[test]
    fn malformed_messages_are_ignored() {
        let mut session = Session::default();
        for text in [
            "",
            "not json",
            "[]",
            "{}",
            r#"{"type":"event"}"#,
            r#"{"type":"result"}"#,
        ] {
            assert!(session.handle_text(text).is_empty(), "{text:?}");
        }
    }
}
