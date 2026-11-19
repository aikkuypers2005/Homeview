use chrono::Local;
use futures::{SinkExt, StreamExt};
use homeview_core::events::{EventBus, HomeEvent};
use homeview_core::models::DoorbellAlert;
use serde::Deserialize;
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone, Deserialize)]
pub struct EufyWsIncoming {
    #[serde(rename = "type")]
    pub msg_type: String,
    pub event: Option<EufyDeviceEvent>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EufyDeviceEvent {
    pub source: Option<String>,
    pub event: String,
    #[serde(rename = "serialNumber")]
    pub serial_number: Option<String>,
    pub state: Option<bool>,
}

pub fn is_doorbell_ring_payload(json_text: &str) -> Option<String> {
    let parsed: EufyWsIncoming = serde_json::from_str(json_text).ok()?;
    if parsed.msg_type != "event" {
        return None;
    }
    let ev = parsed.event?;
    if ev.event == "rings" && ev.state.unwrap_or(true) {
        Some(ev.serial_number.unwrap_or_else(|| "front_door".to_string()))
    } else {
        None
    }
}

pub fn spawn_eufy_ws_listener(ws_url: String, auto_dismiss_secs: u32, bus: EventBus) {
    tokio::spawn(async move {
        loop {
            match tokio_tungstenite::connect_async(&ws_url).await {
                Ok((mut ws, _)) => {
                    tracing::info!("Connected to eufy-security-ws at {ws_url}");
                    let start_cmd = r#"{"messageId":"homeview_init","command":"start_listening"}"#;
                    let _ = ws.send(Message::Text(start_cmd.into())).await;

                    while let Some(Ok(msg)) = ws.next().await {
                        if let Message::Text(txt) = msg {
                            if let Some(serial) = is_doorbell_ring_payload(&txt) {
                                let alert = DoorbellAlert {
                                    camera_id: serial,
                                    camera_name: "Eufy Doorbell".to_string(),
                                    triggered_at: Local::now().format("%H:%M:%S").to_string(),
                                    chime_muted: false,
                                    remaining_secs: auto_dismiss_secs.max(10),
                                };
                                bus.publish_event(HomeEvent::DoorbellRang(alert));
                                bus.publish_event(HomeEvent::PlayLocalChime);
                            }
                        }
                    }
                }
                Err(err) => {
                    tracing::debug!("eufy-security-ws ({ws_url}) unavailable: {err}");
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        }
    });
}
