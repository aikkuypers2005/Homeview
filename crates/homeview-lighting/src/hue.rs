//! Philips Hue driver: talks to a Hue Bridge on the local network through the CLIP v2 API.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{anyhow, bail, Context};
use homeview_core::models::{ColorMode, LightBackend, LightChange, LightDevice};
use homeview_i18n::{tr, tr_as, trf};
use serde_json::{json, Map, Value};

/// Philips' cloud endpoint that lists the bridges seen from this internet connection.
pub const HUE_DISCOVERY_URL: &str = "https://discovery.meethue.com/";

/// Room name given to lights that are not assigned to any room on the bridge.
pub const UNASSIGNED_ROOM: &str = "Other";

/// Translated heading for lights that are not assigned to any room on the bridge.
pub fn unassigned_room() -> &'static str {
    tr("Other")
}

const REQUEST_TIMEOUT: Duration = Duration::from_secs(4);
const DEFAULT_KELVIN: u16 = 2700;
const APP_KEY_HEADER: &str = "hue-application-key";

/// Wide RGB D65 matrix (linear RGB to CIE XYZ) from the Hue colour conversion notes.
const RGB_TO_XYZ: [[f32; 3]; 3] = [
    [0.664_511, 0.154_324, 0.162_028],
    [0.283_881, 0.668_433, 0.047_685],
    [0.000_088, 0.072_310, 0.986_039],
];

/// Converts a colour temperature in kelvin (2000..=6500) to Hue mirek (153..=500).
pub fn kelvin_to_mirek(kelvin: u16) -> u16 {
    let clamped = kelvin.clamp(2000, 6500) as u32;
    (1_000_000 / clamped).clamp(153, 500) as u16
}

/// Converts Hue mirek to a colour temperature in kelvin, clamped to 2000..=6500.
pub fn mirek_to_kelvin(mirek: u16) -> u16 {
    (1_000_000 / u32::from(mirek.max(1))).clamp(2000, 6500) as u16
}

/// Converts sRGB to the CIE 1931 `(x, y)` chromaticity the Hue API uses; brightness is dropped.
pub fn rgb_to_cie_xy(rgb: [u8; 3]) -> (f32, f32) {
    let linearize = |c: u8| -> f32 {
        let v = c as f32 / 255.0;
        if v > 0.04045 {
            ((v + 0.055) / 1.055).powf(2.4)
        } else {
            v / 12.92
        }
    };
    let lin = [linearize(rgb[0]), linearize(rgb[1]), linearize(rgb[2])];
    let row = |m: [f32; 3]| m[0] * lin[0] + m[1] * lin[1] + m[2] * lin[2];

    let x = row(RGB_TO_XYZ[0]);
    let y = row(RGB_TO_XYZ[1]);
    let z = row(RGB_TO_XYZ[2]);

    let sum = x + y + z;
    if sum <= f32::EPSILON {
        (0.3127, 0.3290) // D65 white: black has no chromaticity
    } else {
        ((x / sum).clamp(0.0, 1.0), (y / sum).clamp(0.0, 1.0))
    }
}

/// Converts a CIE 1931 `(x, y)` chromaticity to sRGB at full brightness (largest channel is 255).
pub fn cie_xy_to_rgb(x: f32, y: f32) -> [u8; 3] {
    const WHITE: [u8; 3] = [255, 255, 255];
    let (x, y) = (f64::from(x), f64::from(y));
    if !x.is_finite() || !y.is_finite() || y <= 1e-6 {
        return WHITE;
    }
    let Some(inverse) = invert3(RGB_TO_XYZ) else {
        return WHITE;
    };
    let xyz = [x / y, 1.0, (1.0 - x - y) / y];
    // Chromaticities outside the matrix's gamut give negative channels; clip them to the edge.
    let lin: Vec<f64> = inverse
        .iter()
        .map(|row| (row[0] * xyz[0] + row[1] * xyz[1] + row[2] * xyz[2]).max(0.0))
        .collect();
    let max = lin.iter().copied().fold(0.0_f64, f64::max);
    if max <= 1e-9 {
        return WHITE;
    }
    let encode = |c: f64| -> u8 {
        let v = c / max;
        let srgb = if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (srgb * 255.0).round().clamp(0.0, 255.0) as u8
    };
    [encode(lin[0]), encode(lin[1]), encode(lin[2])]
}

fn invert3(m: [[f32; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let m = m.map(|row| row.map(f64::from));
    let cofactor = |r: usize, c: usize| -> f64 {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let det = m[0][0] * cofactor(0, 0) + m[0][1] * cofactor(0, 1) + m[0][2] * cofactor(0, 2);
    if det.abs() < 1e-12 {
        return None;
    }
    let mut inverse = [[0.0; 3]; 3];
    for (r, row) in inverse.iter_mut().enumerate() {
        for (c, cell) in row.iter_mut().enumerate() {
            *cell = cofactor(c, r) / det;
        }
    }
    Some(inverse)
}

/// A Hue Bridge found on the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HueBridgeInfo {
    pub id: String,
    pub ip: String,
    pub name: Option<String>,
}

/// Finds bridges on the network using Philips' discovery endpoint (https://discovery.meethue.com/).
pub async fn discover_bridges(timeout: Duration) -> anyhow::Result<Vec<HueBridgeInfo>> {
    let deadline = tokio::time::Instant::now() + timeout;
    let mut bridges = discover_bridges_at(HUE_DISCOVERY_URL, timeout).await?;

    // The discovery endpoint knows no names, so ask each bridge with whatever time is left.
    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    if remaining >= Duration::from_millis(200) {
        let lookups = bridges
            .iter()
            .map(|bridge| bridge_name_at(format!("https://{}", bridge.ip), remaining));
        let names = futures::future::join_all(lookups).await;
        for (bridge, name) in bridges.iter_mut().zip(names) {
            bridge.name = name.ok();
        }
    }
    Ok(bridges)
}

/// Same as [`discover_bridges`] against a given URL, without looking up names (`name` is `None`).
pub async fn discover_bridges_at(
    url: &str,
    timeout: Duration,
) -> anyhow::Result<Vec<HueBridgeInfo>> {
    let http = reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .context(tr("failed building Hue discovery client"))?;
    let response = http
        .get(url)
        .send()
        .await
        .context(tr("Hue bridge discovery request failed"))?;
    let status = response.status();
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        bail!(
            "{}",
            tr("Hue bridge discovery is rate limited (HTTP 429); try again in a few minutes")
        );
    }
    if !status.is_success() {
        bail!(
            "{}",
            trf!(
                "Hue bridge discovery returned HTTP {status}",
                status = status
            )
        );
    }
    let body: Value = response
        .json()
        .await
        .context(tr("Hue bridge discovery reply was not JSON"))?;
    let entries = body
        .as_array()
        .ok_or_else(|| anyhow!("{}", tr("Hue bridge discovery reply was not a list")))?;

    let mut bridges: Vec<HueBridgeInfo> = Vec::new();
    for entry in entries {
        let (Some(id), Some(ip)) = (
            entry["id"].as_str(),
            entry["internalipaddress"].as_str().map(str::trim),
        ) else {
            continue;
        };
        if ip.is_empty() || bridges.iter().any(|known| known.id == id) {
            continue;
        }
        bridges.push(HueBridgeInfo {
            id: id.to_string(),
            ip: ip.to_string(),
            name: None,
        });
    }
    Ok(bridges)
}

/// Reads a bridge's name without an application key, from its public `/api/config`.
pub async fn bridge_name_at(
    base_url: impl Into<String>,
    timeout: Duration,
) -> anyhow::Result<String> {
    let base_url = normalize_base_url(base_url.into());
    let http = bridge_http_client(timeout)?;
    let config: Value = http
        .get(format!("{base_url}/api/config"))
        .send()
        .await
        .context(tr("Hue bridge config request failed"))?
        .error_for_status()
        .context(tr("Hue bridge config request was refused"))?
        .json()
        .await
        .context(tr("Hue bridge config reply was not JSON"))?;
    non_empty(config["name"].as_str())
        .ok_or_else(|| anyhow!("{}", tr("Hue bridge config reply has no name")))
}

/// Why asking the bridge for an application key failed.
#[derive(Debug)]
pub enum HueLinkError {
    /// The link button on the bridge was not pressed in the last ~30 s.
    LinkButtonNotPressed,
    Other(anyhow::Error),
}

impl fmt::Display for HueLinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LinkButtonNotPressed => {
                write!(
                    f,
                    "{}",
                    tr("the link button on the Hue Bridge has not been pressed")
                )
            }
            Self::Other(err) => write!(
                f,
                "{}",
                trf!(
                    "could not link with the Hue Bridge: {reason}",
                    reason = format!("{err:#}")
                )
            ),
        }
    }
}

impl std::error::Error for HueLinkError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::LinkButtonNotPressed => None,
            Self::Other(err) => err.source(),
        }
    }
}

impl From<anyhow::Error> for HueLinkError {
    fn from(err: anyhow::Error) -> Self {
        Self::Other(err)
    }
}

/// Asks the bridge for an application key; works only within ~30 s of its link button being pressed.
pub async fn request_app_key(bridge_ip: &str, device_name: &str) -> Result<String, HueLinkError> {
    request_app_key_at(&format!("https://{bridge_ip}"), device_name).await
}

/// Same as [`request_app_key`] against a base URL such as `"http://127.0.0.1:PORT"`.
pub async fn request_app_key_at(base_url: &str, device_name: &str) -> Result<String, HueLinkError> {
    let base_url = normalize_base_url(base_url.to_string());
    let http = bridge_http_client(REQUEST_TIMEOUT)?;
    let body = json!({
        "devicetype": device_type(device_name),
        "generateclientkey": true,
    });
    let reply: Value = http
        .post(format!("{base_url}/api"))
        .json(&body)
        .send()
        .await
        .context(tr("Hue link request failed"))?
        .json()
        .await
        .context(tr("Hue link reply was not JSON"))?;

    let entries = reply.as_array().map(Vec::as_slice).unwrap_or_default();
    if let Some(key) = entries
        .iter()
        .find_map(|entry| non_empty(entry["success"]["username"].as_str()))
    {
        return Ok(key);
    }
    if let Some(error) = entries
        .iter()
        .map(|entry| &entry["error"])
        .find(|e| e.is_object())
    {
        if error["type"].as_i64() == Some(101) {
            return Err(HueLinkError::LinkButtonNotPressed);
        }
        let description = error["description"].as_str().unwrap_or(tr("unknown error"));
        return Err(HueLinkError::Other(anyhow!(
            "{}",
            trf!(
                "bridge refused the link request: {description}",
                description = description
            )
        )));
    }
    Err(HueLinkError::Other(anyhow!(
        "{}",
        tr("unexpected reply to the link request")
    )))
}

/// Builds the `devicetype` value; the bridge limits it to "<app>#<device>" with a 19-character device part.
fn device_type(device_name: &str) -> String {
    let device: String = device_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' '))
        .take(19)
        .collect();
    let device = device.trim();
    if device.is_empty() {
        "homeview#panel".to_string()
    } else {
        format!("homeview#{device}")
    }
}

/// A linked Hue Bridge: reads its lights and changes them.
pub struct HueBridgeClient {
    base_url: String,
    app_key: String,
    http: reqwest::Client,
    /// Mirek range per light id, learned in `fetch_lights`, so `set_light` never asks for a
    /// colour temperature the lamp cannot show.
    mirek_ranges: Mutex<HashMap<String, (u16, u16)>>,
}

impl fmt::Debug for HueBridgeClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The application key is a credential; keep it out of logs.
        f.debug_struct("HueBridgeClient")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

impl HueBridgeClient {
    /// Creates a client for the bridge at `bridge_ip`, authenticated with `app_key`.
    pub fn new(bridge_ip: impl Into<String>, app_key: impl Into<String>) -> anyhow::Result<Self> {
        Self::with_base_url(format!("https://{}", bridge_ip.into().trim()), app_key)
    }

    /// For tests: talk to e.g. "http://127.0.0.1:PORT" instead of "https://<ip>".
    pub fn with_base_url(
        base_url: impl Into<String>,
        app_key: impl Into<String>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            base_url: normalize_base_url(base_url.into()),
            app_key: app_key.into(),
            http: bridge_http_client(REQUEST_TIMEOUT)?,
            mirek_ranges: Mutex::new(HashMap::new()),
        })
    }

    /// The bridge's own name, for showing in Settings.
    pub async fn bridge_name(&self) -> anyhow::Result<String> {
        let from_devices = self.get_resource("device").await.map(|devices| {
            devices.iter().find_map(|device| {
                let is_bridge = device["services"]
                    .as_array()
                    .is_some_and(|s| s.iter().any(|svc| svc["rtype"].as_str() == Some("bridge")));
                is_bridge
                    .then(|| non_empty(device["metadata"]["name"].as_str()))
                    .flatten()
            })
        });
        match from_devices {
            Ok(Some(name)) => Ok(name),
            // Authenticated but the bridge device carries no name: fall back to the public config.
            Ok(None) => bridge_name_at(self.base_url.clone(), REQUEST_TIMEOUT).await,
            Err(err) => Err(err),
        }
    }

    /// Every light with its room name and current state.
    pub async fn fetch_lights(&self) -> anyhow::Result<Vec<LightDevice>> {
        let (lights, rooms, devices, connectivity) = tokio::join!(
            self.get_resource("light"),
            self.get_resource("room"),
            self.get_resource("device"),
            self.get_resource("zigbee_connectivity"),
        );
        let lights = lights?;
        let rooms = rooms?;
        // Device names and reachability only refine the result, so their failure is not fatal.
        let devices = devices.unwrap_or_else(|err| {
            tracing::warn!("Hue device list unavailable: {err:#}");
            Vec::new()
        });
        let connectivity = connectivity.unwrap_or_else(|err| {
            tracing::warn!("Hue connectivity list unavailable: {err:#}");
            Vec::new()
        });

        let mut room_of: HashMap<&str, &str> = HashMap::new();
        for room in &rooms {
            let Some(name) = room["metadata"]["name"].as_str() else {
                continue;
            };
            for child in room["children"].as_array().into_iter().flatten() {
                if let Some(rid) = child["rid"].as_str() {
                    room_of.insert(rid, name);
                }
            }
        }
        let device_names: HashMap<&str, &str> = devices
            .iter()
            .filter_map(|d| Some((d["id"].as_str()?, d["metadata"]["name"].as_str()?)))
            .collect();
        let unreachable: HashSet<&str> = connectivity
            .iter()
            .filter(|c| c["status"].as_str().is_some_and(|s| s != "connected"))
            .filter_map(|c| c["owner"]["rid"].as_str())
            .collect();

        let mut result = Vec::with_capacity(lights.len());
        let mut ranges = HashMap::new();
        for light in &lights {
            let Some(rid) = light["id"].as_str().filter(|rid| is_valid_rid(rid)) else {
                tracing::debug!("skipping Hue light without a usable id");
                continue;
            };
            let Some(on) = light["on"]["on"].as_bool() else {
                tracing::debug!("skipping Hue light {rid} without an on/off state");
                continue;
            };
            let owner = light["owner"]["rid"].as_str();
            let name = non_empty(light["metadata"]["name"].as_str())
                .or_else(|| non_empty(owner.and_then(|o| device_names.get(o).copied())))
                .unwrap_or_else(|| tr("Hue light").to_string());
            let room = owner
                .and_then(|o| room_of.get(o))
                .or_else(|| room_of.get(rid))
                .copied()
                .unwrap_or_else(|| unassigned_room());

            let brightness = light["dimming"]["brightness"]
                .as_f64()
                .map(|b| b.round().clamp(1.0, 100.0) as u8)
                .unwrap_or(100);

            let temperature = &light["color_temperature"];
            let color = &light["color"];
            let supports_temperature = temperature.is_object();
            let supports_color = color.is_object();
            let color_temp_kelvin = temperature["mirek"]
                .as_u64()
                .filter(|mirek| *mirek > 0)
                .map(|mirek| mirek_to_kelvin(mirek.min(u64::from(u16::MAX)) as u16))
                .unwrap_or(DEFAULT_KELVIN);
            let rgb = match (color["xy"]["x"].as_f64(), color["xy"]["y"].as_f64()) {
                (Some(x), Some(y)) => cie_xy_to_rgb(x as f32, y as f32),
                _ => [255, 255, 255],
            };
            let color_mode = if temperature["mirek_valid"].as_bool() == Some(true) {
                ColorMode::Temperature
            } else if supports_color {
                ColorMode::Rgb
            } else {
                ColorMode::Temperature
            };

            let schema = &temperature["mirek_schema"];
            if let (Some(min), Some(max)) = (
                schema["mirek_minimum"].as_u64(),
                schema["mirek_maximum"].as_u64(),
            ) {
                if min > 0 && min <= max && max <= u64::from(u16::MAX) {
                    ranges.insert(rid.to_string(), (min as u16, max as u16));
                }
            }

            result.push(LightDevice {
                id: format!("hue:{rid}"),
                name,
                room: room.to_string(),
                backend: LightBackend::PhilipsHue,
                on,
                brightness,
                color_temp_kelvin,
                rgb,
                color_mode,
                reachable: !owner.is_some_and(|o| unreachable.contains(o)),
                supports_color,
                supports_temperature,
            });
        }

        *self
            .mirek_ranges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = ranges;
        Ok(result)
    }

    /// Applies a change to one light. `id` is the `LightDevice::id` returned by `fetch_lights`.
    pub async fn set_light(&self, id: &str, change: LightChange) -> anyhow::Result<()> {
        let rid = id.strip_prefix("hue:").unwrap_or(id);
        if !is_valid_rid(rid) {
            bail!(
                "{}",
                trf!("not a Hue light id: {id}", id = format!("{id:?}"))
            );
        }
        let range = self
            .mirek_ranges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(rid)
            .copied();
        let Some(body) = light_put_body(change, range) else {
            return Ok(());
        };

        let response = self
            .http
            .put(format!("{}/clip/v2/resource/light/{rid}", self.base_url))
            .header(APP_KEY_HEADER, &self.app_key)
            .json(&body)
            .send()
            .await
            .context(tr("Hue light update request failed"))?;
        read_clip_reply(response, tr("light update")).await?;
        Ok(())
    }

    async fn get_resource(&self, kind: &str) -> anyhow::Result<Vec<Value>> {
        let label = resource_label(kind);
        let response = self
            .http
            .get(format!("{}/clip/v2/resource/{kind}", self.base_url))
            .header(APP_KEY_HEADER, &self.app_key)
            .send()
            .await
            .with_context(|| trf!("Hue {kind} request failed", kind = label))?;
        let mut reply = read_clip_reply(response, label).await?;
        match reply.get_mut("data").map(Value::take) {
            Some(Value::Array(items)) => Ok(items),
            _ => bail!(
                "{}",
                trf!("Hue {kind} reply has no data list", kind = label)
            ),
        }
    }
}

fn resource_label(kind: &str) -> &str {
    match kind {
        "light" => tr_as("hue_resource", "light"),
        "room" => tr_as("hue_resource", "room"),
        "device" => tr_as("hue_resource", "device"),
        "zigbee_connectivity" => tr_as("hue_resource", "zigbee_connectivity"),
        other => other,
    }
}

/// Builds the CLIP v2 body for a change, or `None` when the change is empty.
///
/// Like `LightChange::apply_to`, setting brightness or colour switches the light on, and RGB
/// wins when both a colour temperature and RGB are given.
fn light_put_body(change: LightChange, mirek_range: Option<(u16, u16)>) -> Option<Value> {
    let sets_look = change.brightness.is_some() || change.kelvin.is_some() || change.rgb.is_some();
    let on = if sets_look { Some(true) } else { change.on };

    let mut body = Map::new();
    if let Some(on) = on {
        body.insert("on".into(), json!({ "on": on }));
    }
    if let Some(brightness) = change.brightness {
        let brightness = f64::from(brightness.clamp(1, 100));
        body.insert("dimming".into(), json!({ "brightness": brightness }));
    }
    if let Some(rgb) = change.rgb {
        let (x, y) = rgb_to_cie_xy(rgb);
        let round = |v: f32| (f64::from(v) * 10_000.0).round() / 10_000.0;
        body.insert(
            "color".into(),
            json!({ "xy": { "x": round(x), "y": round(y) } }),
        );
    } else if let Some(kelvin) = change.kelvin {
        let mut mirek = kelvin_to_mirek(kelvin);
        if let Some((min, max)) = mirek_range {
            mirek = mirek.clamp(min, max);
        }
        body.insert("color_temperature".into(), json!({ "mirek": mirek }));
    }
    (!body.is_empty()).then_some(Value::Object(body))
}

/// Reads a CLIP v2 reply, turning its `errors` list or a failing HTTP status into an error.
async fn read_clip_reply(response: reqwest::Response, what: &str) -> anyhow::Result<Value> {
    let status = response.status();
    let text = response
        .text()
        .await
        .with_context(|| trf!("failed reading Hue {what} reply", what = what))?;
    let parsed: Option<Value> = serde_json::from_str(&text).ok();

    if let Some(errors) = parsed.as_ref().and_then(|v| v["errors"].as_array()) {
        if !errors.is_empty() {
            let descriptions: Vec<&str> = errors
                .iter()
                .map(|e| e["description"].as_str().unwrap_or(tr("unknown error")))
                .collect();
            bail!(
                "{}",
                trf!(
                    "Hue bridge rejected {what}: {details}",
                    what = what,
                    details = descriptions.join("; ")
                )
            );
        }
    }
    if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::UNAUTHORIZED {
        bail!(
            "{}",
            trf!(
                "Hue bridge refused the application key (HTTP {status}) for {what}",
                status = status,
                what = what
            )
        );
    }
    if !status.is_success() {
        bail!(
            "{}",
            trf!(
                "Hue bridge returned HTTP {status} for {what}",
                status = status,
                what = what
            )
        );
    }
    parsed.ok_or_else(|| anyhow!("{}", trf!("Hue {what} reply was not JSON", what = what)))
}

/// HTTP client for talking to a bridge, which presents a self-signed certificate.
fn bridge_http_client(timeout: Duration) -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .timeout(timeout)
        .build()
        .context(tr("failed building Hue HTTPS client"))
}

fn normalize_base_url(base_url: String) -> String {
    base_url.trim().trim_end_matches('/').to_string()
}

/// Resource ids are UUIDs; anything else must not end up in a request path.
fn is_valid_rid(rid: &str) -> bool {
    !rid.is_empty() && rid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn non_empty(text: Option<&str>) -> Option<String> {
    text.map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xy_round_trips_to_the_same_rgb() {
        let colours: [[u8; 3]; 9] = [
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [255, 255, 255],
            [255, 120, 40],
            [40, 255, 200],
            [255, 0, 255],
            [180, 90, 255],
            [255, 214, 170],
        ];
        for rgb in colours {
            let (x, y) = rgb_to_cie_xy(rgb);
            let back = cie_xy_to_rgb(x, y);
            for channel in 0..3 {
                let diff = (i16::from(rgb[channel]) - i16::from(back[channel])).abs();
                assert!(diff <= 2, "{rgb:?} came back as {back:?}");
            }
        }
    }

    #[test]
    fn xy_conversion_ignores_brightness_and_survives_bad_input() {
        let (x, y) = rgb_to_cie_xy([100, 0, 0]);
        assert_eq!(cie_xy_to_rgb(x, y), [255, 0, 0]);
        assert_eq!(cie_xy_to_rgb(0.3, 0.0), [255, 255, 255]);
        assert_eq!(cie_xy_to_rgb(f32::NAN, 0.3), [255, 255, 255]);
        // Far outside any gamut: must still give a colour, not panic.
        let _ = cie_xy_to_rgb(0.9, 0.9);
    }

    #[test]
    fn mirek_and_kelvin_convert_both_ways() {
        assert_eq!(kelvin_to_mirek(2700), 370);
        assert_eq!(mirek_to_kelvin(370), 2702);
        assert_eq!(mirek_to_kelvin(153), 6500);
        assert_eq!(mirek_to_kelvin(500), 2000);
        assert_eq!(mirek_to_kelvin(0), 6500);
    }

    #[test]
    fn put_body_holds_only_what_changed() {
        let body = |change| light_put_body(change, None);
        assert_eq!(body(LightChange::default()), None);
        assert_eq!(
            body(LightChange {
                on: Some(false),
                ..Default::default()
            }),
            Some(json!({ "on": { "on": false } }))
        );
        // Brightness switches the light on even when `on: false` came along.
        assert_eq!(
            body(LightChange {
                on: Some(false),
                brightness: Some(0),
                ..Default::default()
            }),
            Some(json!({ "on": { "on": true }, "dimming": { "brightness": 1.0 } }))
        );
        // RGB wins over a colour temperature in the same change.
        let both = body(LightChange {
            kelvin: Some(3000),
            rgb: Some([255, 0, 0]),
            ..Default::default()
        })
        .unwrap();
        assert!(both.get("color").is_some());
        assert!(both.get("color_temperature").is_none());
    }

    #[test]
    fn device_type_fits_the_bridge_limit() {
        assert_eq!(device_type("panel"), "homeview#panel");
        assert_eq!(device_type("  "), "homeview#panel");
        assert_eq!(
            device_type("Küchen/Wall Panel number twenty-two"),
            "homeview#KchenWall Panel num"
        );
    }

    #[test]
    fn unassigned_room_and_resource_labels_follow_the_active_language() {
        homeview_i18n::with_language("en", || {
            assert_eq!(unassigned_room(), "Other");
            assert_eq!(resource_label("zigbee_connectivity"), "zigbee_connectivity");
        });
        homeview_i18n::with_language("nl", || {
            assert_eq!(unassigned_room(), "Overige");
            assert_eq!(resource_label("zigbee_connectivity"), "Zigbee-verbinding");
            assert_eq!(resource_label("light"), "lamp");
        });
    }
}
