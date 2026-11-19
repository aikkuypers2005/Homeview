use std::net::SocketAddr;
use std::time::Duration;

use anyhow::Context;
use serde::{Deserialize, Serialize};
use tokio::net::UdpSocket;

/// WiZ local UDP control port (all WiZ bulbs listen on 38899 without cloud auth).
pub const WIZ_UDP_PORT: u16 = 38899;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WizRequest<T> {
    pub method: String,
    pub params: T,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct WizEmptyParams {}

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

#[derive(Debug, Clone, Deserialize)]
pub struct WizPilotEnvelope {
    pub method: Option<String>,
    pub result: Option<WizPilotResult>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WizPilotResult {
    pub mac: Option<String>,
    pub state: Option<bool>,
    pub dimming: Option<u8>,
    pub temp: Option<u16>,
    pub r: Option<u8>,
    pub g: Option<u8>,
    pub b: Option<u8>,
}

pub fn encode_set_pilot(params: WizSetPilotParams) -> anyhow::Result<Vec<u8>> {
    let req = WizRequest {
        method: "setPilot".to_string(),
        params,
    };
    serde_json::to_vec(&req).context("failed to serialize WiZ setPilot payload")
}

pub async fn send_wiz_pilot(bulb_ip: &str, params: WizSetPilotParams) -> anyhow::Result<()> {
    let socket = UdpSocket::bind("0.0.0.0:0").await?;
    let target: SocketAddr = format!("{bulb_ip}:{WIZ_UDP_PORT}").parse()?;
    let payload = encode_set_pilot(params)?;
    socket.send_to(&payload, target).await?;
    Ok(())
}

pub async fn discover_wiz_bulbs(
    broadcast_addr: &str,
    timeout: Duration,
) -> anyhow::Result<Vec<(SocketAddr, WizPilotResult)>> {
    let socket = UdpSocket::bind("0.0.0.0:0").await?;
    socket.set_broadcast(true)?;

    let probe = serde_json::to_vec(&WizRequest {
        method: "getPilot".to_string(),
        params: WizEmptyParams {},
    })?;
    socket.send_to(&probe, broadcast_addr).await?;

    let mut discovered = Vec::new();
    let mut buf = [0u8; 1024];
    let deadline = tokio::time::Instant::now() + timeout;

    while let Ok(Ok((len, peer))) =
        tokio::time::timeout_at(deadline, socket.recv_from(&mut buf)).await
    {
        if let Ok(env) = serde_json::from_slice::<WizPilotEnvelope>(&buf[..len]) {
            if let Some(result) = env.result {
                discovered.push((peer, result));
            }
        }
    }
    Ok(discovered)
}
