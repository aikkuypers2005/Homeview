//! WiZ driver: talks to bulbs directly over UDP JSON on the local network, without the cloud.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use anyhow::{anyhow, bail, Context};
use homeview_core::models::{ColorMode, LightBackend, LightChange, LightDevice};
use homeview_i18n::{tr, trf};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::net::UdpSocket;
use tokio::time::Instant;

/// WiZ local UDP control port (all WiZ bulbs listen on 38899 without cloud auth).
pub const WIZ_UDP_PORT: u16 = 38899;

/// How many times a request is sent before giving up on a reply.
const ATTEMPTS: u32 = 3;
/// Longest wait for a bulb's `getSystemConfig` answer during discovery.
const CONFIG_TIMEOUT: Duration = Duration::from_secs(1);
const DEFAULT_KELVIN: u16 = 2700;
const MAX_DATAGRAM: usize = 2048;

/// A bulb found on the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WizBulb {
    /// Lowercase hex, no separators.
    pub mac: String,
    pub ip: IpAddr,
    pub pilot: WizPilot,
    /// From `getSystemConfig`, e.g. "ESP01_SHRGB1C_31"; `None` when the bulb did not answer.
    pub module_name: Option<String>,
}

/// What a bulb is showing right now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WizPilot {
    pub on: bool,
    pub dimming: Option<u8>,
    pub temp: Option<u16>,
    pub rgb: Option<[u8; 3]>,
}

/// The `params` of a `setPilot` request; unset fields are left out of the JSON.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct WizSetPilotParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimming: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temp: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub b: Option<u8>,
}

/// Serializes a `setPilot` request.
pub fn encode_set_pilot(params: WizSetPilotParams) -> anyhow::Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Request {
        method: &'static str,
        params: WizSetPilotParams,
    }
    serde_json::to_vec(&Request {
        method: "setPilot",
        params,
    })
    .context(tr("failed to serialize WiZ setPilot payload"))
}

/// Maps a change to `setPilot` params, within the ranges WiZ bulbs accept.
///
/// Like `LightChange::apply_to`, setting brightness or colour switches the bulb on, and RGB
/// wins when both a colour temperature and RGB are given (a bulb takes only one of them).
pub fn set_pilot_params(change: LightChange) -> WizSetPilotParams {
    let sets_look = change.brightness.is_some() || change.kelvin.is_some() || change.rgb.is_some();
    let mut params = WizSetPilotParams {
        state: if sets_look { Some(true) } else { change.on },
        dimming: change.brightness.map(|b| b.clamp(10, 100)),
        ..Default::default()
    };
    if let Some([r, g, b]) = change.rgb {
        params.r = Some(r);
        params.g = Some(g);
        params.b = Some(b);
    } else if let Some(kelvin) = change.kelvin {
        params.temp = Some(kelvin.clamp(2200, 6500));
    }
    params
}

/// Broadcasts a probe and collects every bulb that answers within `timeout`.
///
/// `broadcast_addr` is "ip:port", normally "255.255.255.255:38899". Reading each bulb's module
/// name afterwards can take up to one more second.
pub async fn discover_bulbs(
    broadcast_addr: &str,
    timeout: Duration,
) -> anyhow::Result<Vec<WizBulb>> {
    let target: SocketAddr = broadcast_addr.parse().with_context(|| {
        trf!(
            "invalid WiZ broadcast address {addr}",
            addr = format!("{broadcast_addr:?}")
        )
    })?;
    let socket = bind_for(target).await?;
    socket
        .set_broadcast(true)
        .context(tr("failed enabling broadcast on the WiZ socket"))?;

    let probe = serde_json::to_vec(&json!({ "method": "getPilot", "params": {} }))
        .context(tr("failed to serialize WiZ probe"))?;
    socket
        .send_to(&probe, target)
        .await
        .context(tr("failed sending WiZ discovery probe"))?;

    let mut found: Vec<(SocketAddr, WizBulb)> = Vec::new();
    let mut buf = [0u8; MAX_DATAGRAM];
    let deadline = Instant::now() + timeout;
    // One repeat of the probe part-way through, for bulbs that missed the first.
    let mut resend_at = Some(Instant::now() + timeout / 3);

    loop {
        let wake = resend_at.map_or(deadline, |at| at.min(deadline));
        match tokio::time::timeout_at(wake, socket.recv_from(&mut buf)).await {
            Ok(Ok((len, peer))) => {
                let Ok(reply) = serde_json::from_slice::<Value>(&buf[..len]) else {
                    continue;
                };
                let result = &reply["result"];
                let (Some(mac), Some(pilot)) = (
                    result["mac"].as_str().map(normalize_mac),
                    parse_pilot(result),
                ) else {
                    continue;
                };
                if mac.is_empty() || found.iter().any(|(_, bulb)| bulb.mac == mac) {
                    continue;
                }
                found.push((
                    peer,
                    WizBulb {
                        mac,
                        ip: peer.ip(),
                        pilot,
                        module_name: None,
                    },
                ));
            }
            // Windows reports an earlier send to a closed port as a receive error; keep listening.
            Ok(Err(_)) => tokio::time::sleep(Duration::from_millis(10)).await,
            Err(_) => {
                if resend_at.take().is_some() && Instant::now() < deadline {
                    // Best effort: the first probe already went out.
                    let _ = socket.send_to(&probe, target).await;
                } else {
                    break;
                }
            }
        }
    }
    drop(socket);

    let config_timeout = timeout.min(CONFIG_TIMEOUT);
    let lookups = found
        .iter()
        .map(|(addr, _)| module_name(*addr, config_timeout));
    let names = futures::future::join_all(lookups).await;
    Ok(found
        .into_iter()
        .zip(names)
        .map(|((_, mut bulb), name)| {
            bulb.module_name = name;
            bulb
        })
        .collect())
}

/// Current state of one bulb. `addr` is "ip:port"; `timeout` covers all attempts together.
pub async fn get_pilot(addr: SocketAddr, timeout: Duration) -> anyhow::Result<WizPilot> {
    let result = exchange(addr, "getPilot", json!({}), timeout).await?;
    parse_pilot(&result).ok_or_else(|| {
        anyhow!(
            "{}",
            trf!("WiZ bulb {addr} sent a state without on/off", addr = addr)
        )
    })
}

/// Applies a change and waits for the bulb's acknowledgement, retrying a couple of times
/// (UDP loses packets). `timeout` covers all attempts together.
pub async fn set_pilot(
    addr: SocketAddr,
    change: LightChange,
    timeout: Duration,
) -> anyhow::Result<()> {
    let params = set_pilot_params(change);
    if params == WizSetPilotParams::default() {
        return Ok(());
    }
    let params =
        serde_json::to_value(params).context(tr("failed to serialize WiZ setPilot params"))?;
    let result = exchange(addr, "setPilot", params, timeout).await?;
    if result["success"].as_bool() != Some(true) {
        bail!(
            "{}",
            trf!("WiZ bulb {addr} did not accept the change", addr = addr)
        );
    }
    Ok(())
}

/// Builds the UI's view of a bulb. `name` and `room` come from the owner (bulbs do not know
/// their names).
pub fn light_from_wiz(bulb: &WizBulb, name: &str, room: &str) -> LightDevice {
    let module = bulb.module_name.as_deref().map(str::to_ascii_uppercase);
    let (supports_color, supports_temperature) = match &module {
        Some(module) => {
            let rgb = module.contains("RGB");
            (rgb, rgb || module.contains("TW"))
        }
        None => (bulb.pilot.rgb.is_some(), true),
    };
    let color_mode = if bulb.pilot.temp.is_none() && bulb.pilot.rgb.is_some() {
        ColorMode::Rgb
    } else {
        ColorMode::Temperature
    };
    LightDevice {
        id: format!("wiz:{}", bulb.mac),
        name: name.to_string(),
        room: room.to_string(),
        backend: LightBackend::Wiz,
        on: bulb.pilot.on,
        brightness: bulb.pilot.dimming.unwrap_or(100).clamp(1, 100),
        color_temp_kelvin: bulb.pilot.temp.unwrap_or(DEFAULT_KELVIN).clamp(2000, 6500),
        rgb: bulb.pilot.rgb.unwrap_or([255, 255, 255]),
        color_mode,
        reachable: true,
        supports_color,
        supports_temperature,
    }
}

/// A readable default name, e.g. "WiZ Light A1B2" from the last four hex digits of the MAC.
pub fn default_bulb_name(mac: &str) -> String {
    let hex: Vec<char> = mac.chars().filter(char::is_ascii_hexdigit).collect();
    let tail: String = hex[hex.len().saturating_sub(4)..]
        .iter()
        .map(char::to_ascii_uppercase)
        .collect();
    if tail.is_empty() {
        tr("WiZ Light").to_string()
    } else {
        trf!("WiZ Light {tail}", tail = tail)
    }
}

/// Reads a bulb's module name; `None` when it does not answer in time.
async fn module_name(addr: SocketAddr, timeout: Duration) -> Option<String> {
    let result = exchange(addr, "getSystemConfig", json!({}), timeout)
        .await
        .ok()?;
    result["moduleName"]
        .as_str()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

/// Sends one request and returns the `result` of the bulb's reply, resending when no reply
/// arrives. `timeout` is split evenly over the attempts.
async fn exchange(
    addr: SocketAddr,
    method: &str,
    params: Value,
    timeout: Duration,
) -> anyhow::Result<Value> {
    let socket = bind_for(addr).await?;
    let request = serde_json::to_vec(&json!({ "method": method, "params": params }))
        .with_context(|| trf!("failed to serialize WiZ {method} request", method = method))?;
    let per_attempt = timeout / ATTEMPTS;
    let mut buf = [0u8; MAX_DATAGRAM];

    for _ in 0..ATTEMPTS {
        socket.send_to(&request, addr).await.with_context(|| {
            trf!(
                "failed sending WiZ {method} to {addr}",
                method = method,
                addr = addr
            )
        })?;
        let deadline = Instant::now() + per_attempt;
        loop {
            match tokio::time::timeout_at(deadline, socket.recv_from(&mut buf)).await {
                Ok(Ok((len, peer))) => {
                    if peer != addr {
                        continue;
                    }
                    let Ok(mut reply) = serde_json::from_slice::<Value>(&buf[..len]) else {
                        continue;
                    };
                    // Bulbs also send unrelated messages; only the answer to this method counts.
                    if reply["method"].as_str().is_some_and(|m| m != method) {
                        continue;
                    }
                    if let Some(error) = reply.get("error") {
                        let message = error["message"].as_str().unwrap_or(tr("unknown error"));
                        match error["code"].as_i64() {
                            Some(code) => {
                                bail!(
                                    "{}",
                                    trf!(
                                        "WiZ bulb {addr} rejected {method}: {message} (code {code})",
                                        addr = addr,
                                        method = method,
                                        message = message,
                                        code = code
                                    )
                                )
                            }
                            None => bail!(
                                "{}",
                                trf!(
                                    "WiZ bulb {addr} rejected {method}: {message}",
                                    addr = addr,
                                    method = method,
                                    message = message
                                )
                            ),
                        }
                    }
                    if let Some(result) = reply.get_mut("result") {
                        return Ok(result.take());
                    }
                }
                // Windows reports an earlier send to a closed port as a receive error.
                Ok(Err(_)) => tokio::time::sleep(Duration::from_millis(10)).await,
                Err(_) => break,
            }
        }
    }
    bail!(
        "{}",
        trf!(
            "WiZ bulb {addr} did not answer {method} within {timeout}",
            addr = addr,
            method = method,
            timeout = format!("{timeout:?}")
        )
    )
}

async fn bind_for(target: SocketAddr) -> anyhow::Result<UdpSocket> {
    let local = if target.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    UdpSocket::bind(local)
        .await
        .context(tr("failed opening a UDP socket for WiZ"))
}

/// Reads a pilot from a `getPilot` result; `None` when it carries no on/off state.
fn parse_pilot(result: &Value) -> Option<WizPilot> {
    let on = result["state"].as_bool()?;
    let channel = |key: &str| result[key].as_u64().map(|v| v.min(255) as u8);
    let rgb = match (channel("r"), channel("g"), channel("b")) {
        (Some(r), Some(g), Some(b)) => Some([r, g, b]),
        _ => None,
    };
    Some(WizPilot {
        on,
        dimming: result["dimming"].as_u64().map(|v| v.min(100) as u8),
        temp: result["temp"]
            .as_u64()
            .filter(|v| *v > 0)
            .map(|v| v.min(u64::from(u16::MAX)) as u16),
        rgb,
    })
}

fn normalize_mac(mac: &str) -> String {
    mac.chars()
        .filter(char::is_ascii_hexdigit)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params_json(change: LightChange) -> Value {
        serde_json::to_value(set_pilot_params(change)).unwrap()
    }

    #[test]
    fn change_maps_to_set_pilot_params() {
        assert_eq!(
            params_json(LightChange {
                on: Some(false),
                ..Default::default()
            }),
            json!({ "state": false })
        );
        assert_eq!(
            params_json(LightChange {
                brightness: Some(3),
                ..Default::default()
            }),
            json!({ "state": true, "dimming": 10 })
        );
        assert_eq!(
            params_json(LightChange {
                kelvin: Some(2000),
                ..Default::default()
            }),
            json!({ "state": true, "temp": 2200 })
        );
        // Never temp together with r/g/b: RGB wins.
        assert_eq!(
            params_json(LightChange {
                on: Some(false),
                brightness: Some(60),
                kelvin: Some(4000),
                rgb: Some([1, 2, 3]),
            }),
            json!({ "state": true, "dimming": 60, "r": 1, "g": 2, "b": 3 })
        );
    }

    #[test]
    fn pilot_parsing_is_lenient() {
        let pilot = parse_pilot(&json!({
            "mac": "a8bb50a1b2c3", "rssi": -61, "state": true, "sceneId": 0,
            "r": 255, "g": 300, "b": 0, "c": 0, "w": 0, "dimming": 180
        }))
        .unwrap();
        assert_eq!(
            pilot,
            WizPilot {
                on: true,
                dimming: Some(100),
                temp: None,
                rgb: Some([255, 255, 0])
            }
        );
        assert_eq!(parse_pilot(&json!({ "mac": "a8bb50a1b2c3" })), None);
        assert_eq!(parse_pilot(&json!("nonsense")), None);
    }

    #[test]
    fn names_and_macs_are_normalized() {
        assert_eq!(normalize_mac("A8:BB:50:A1:B2:C3"), "a8bb50a1b2c3");
        assert_eq!(default_bulb_name("a8bb50a1b2c3"), "WiZ Light B2C3");
        assert_eq!(default_bulb_name("A8:BB:50:A1:B2:C3"), "WiZ Light B2C3");
        assert_eq!(default_bulb_name("c3"), "WiZ Light C3");
        assert_eq!(default_bulb_name(""), "WiZ Light");
    }
}
