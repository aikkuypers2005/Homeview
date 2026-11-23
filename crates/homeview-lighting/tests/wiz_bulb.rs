//! WiZ driver tests against a stand-in bulb on localhost. Nothing here touches the real network.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use homeview_core::models::{ColorMode, LightBackend, LightChange};
use homeview_lighting::wiz::{
    default_bulb_name, discover_bulbs, get_pilot, light_from_wiz, set_pilot, WizBulb, WizPilot,
};
use serde_json::{json, Value};
use tokio::net::UdpSocket;

const MAC: &str = "a8bb50a1b2c3";

/// How the stand-in bulb behaves.
#[derive(Clone)]
struct Behaviour {
    /// `result` of the getPilot reply.
    pilot: Value,
    /// `None` leaves getSystemConfig unanswered.
    module_name: Option<&'static str>,
    /// How many setPilot packets to ignore before answering.
    drop_set_pilots: usize,
    /// Answer setPilot with an error instead of success.
    reject_set_pilot: bool,
}

impl Default for Behaviour {
    fn default() -> Self {
        Self {
            pilot: json!({
                "mac": MAC, "rssi": -58, "src": "", "state": true, "sceneId": 0,
                "temp": 3000, "dimming": 72
            }),
            module_name: Some("ESP01_SHRGB1C_31"),
            drop_set_pilots: 0,
            reject_set_pilot: false,
        }
    }
}

struct FakeBulb {
    addr: SocketAddr,
    received: Arc<Mutex<Vec<Value>>>,
}

impl FakeBulb {
    async fn start(behaviour: Behaviour) -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = socket.local_addr().unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));

        let log = received.clone();
        tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            let mut to_drop = behaviour.drop_set_pilots;
            loop {
                let Ok((len, peer)) = socket.recv_from(&mut buf).await else {
                    continue;
                };
                let Ok(request) = serde_json::from_slice::<Value>(&buf[..len]) else {
                    continue;
                };
                log.lock().unwrap().push(request.clone());

                let reply = match request["method"].as_str() {
                    Some("getPilot") => {
                        json!({ "method": "getPilot", "env": "pro", "result": behaviour.pilot })
                    }
                    Some("getSystemConfig") => match behaviour.module_name {
                        Some(name) => json!({
                            "method": "getSystemConfig", "env": "pro",
                            "result": {
                                "mac": MAC, "homeId": 1234, "roomId": 5678,
                                "moduleName": name, "fwVersion": "1.31.0", "drvConf": [20, 2]
                            }
                        }),
                        None => continue,
                    },
                    Some("setPilot") if to_drop > 0 => {
                        to_drop -= 1;
                        continue;
                    }
                    Some("setPilot") if behaviour.reject_set_pilot => json!({
                        "method": "setPilot", "env": "pro",
                        "error": { "code": -32602, "message": "Invalid params" }
                    }),
                    Some("setPilot") => {
                        json!({ "method": "setPilot", "env": "pro", "result": { "success": true } })
                    }
                    _ => continue,
                };
                let _ = socket.send_to(reply.to_string().as_bytes(), peer).await;
            }
        });

        Self { addr, received }
    }

    fn received(&self, method: &str) -> Vec<Value> {
        self.received
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r["method"] == method)
            .cloned()
            .collect()
    }
}

fn bulb(module_name: Option<&str>, pilot: WizPilot) -> WizBulb {
    WizBulb {
        mac: MAC.to_string(),
        ip: "192.168.1.50".parse().unwrap(),
        pilot,
        module_name: module_name.map(str::to_string),
    }
}

#[tokio::test]
async fn get_pilot_reads_a_white_state() {
    let fake = FakeBulb::start(Behaviour::default()).await;

    let pilot = get_pilot(fake.addr, Duration::from_secs(2)).await.unwrap();
    assert_eq!(
        pilot,
        WizPilot {
            on: true,
            dimming: Some(72),
            temp: Some(3000),
            rgb: None
        }
    );
    assert_eq!(
        fake.received("getPilot"),
        [json!({ "method": "getPilot", "params": {} })]
    );
}

#[tokio::test]
async fn get_pilot_reads_a_colour_state() {
    let fake = FakeBulb::start(Behaviour {
        pilot: json!({
            "mac": MAC, "rssi": -70, "state": false, "sceneId": 0,
            "r": 255, "g": 64, "b": 0, "c": 0, "w": 0, "dimming": 35
        }),
        ..Default::default()
    })
    .await;

    let pilot = get_pilot(fake.addr, Duration::from_secs(2)).await.unwrap();
    assert_eq!(
        pilot,
        WizPilot {
            on: false,
            dimming: Some(35),
            temp: None,
            rgb: Some([255, 64, 0])
        }
    );
}

#[tokio::test]
async fn get_pilot_times_out_when_nobody_answers() {
    // A bound socket that never replies.
    let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = silent.local_addr().unwrap();

    let started = std::time::Instant::now();
    let err = get_pilot(addr, Duration::from_millis(300))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("did not answer"), "{err}");
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn set_pilot_sends_the_mapped_params_and_waits_for_the_ack() {
    let fake = FakeBulb::start(Behaviour::default()).await;
    let timeout = Duration::from_secs(2);

    set_pilot(fake.addr, LightChange::default(), timeout)
        .await
        .unwrap();
    set_pilot(
        fake.addr,
        LightChange {
            on: Some(false),
            ..Default::default()
        },
        timeout,
    )
    .await
    .unwrap();
    set_pilot(
        fake.addr,
        LightChange {
            brightness: Some(4),
            ..Default::default()
        },
        timeout,
    )
    .await
    .unwrap();
    set_pilot(
        fake.addr,
        LightChange {
            kelvin: Some(2000),
            ..Default::default()
        },
        timeout,
    )
    .await
    .unwrap();
    set_pilot(
        fake.addr,
        LightChange {
            on: None,
            brightness: Some(80),
            kelvin: Some(4000),
            rgb: Some([10, 20, 30]),
        },
        timeout,
    )
    .await
    .unwrap();

    assert_eq!(
        fake.received("setPilot"),
        [
            json!({ "method": "setPilot", "params": { "state": false } }),
            json!({ "method": "setPilot", "params": { "state": true, "dimming": 10 } }),
            json!({ "method": "setPilot", "params": { "state": true, "temp": 2200 } }),
            json!({
                "method": "setPilot",
                "params": { "state": true, "dimming": 80, "r": 10, "g": 20, "b": 30 }
            }),
        ],
        "an empty change sends nothing; the others send exactly their fields"
    );
}

#[tokio::test]
async fn set_pilot_retries_when_the_first_packet_is_lost() {
    let fake = FakeBulb::start(Behaviour {
        drop_set_pilots: 1,
        ..Default::default()
    })
    .await;

    set_pilot(
        fake.addr,
        LightChange {
            on: Some(true),
            ..Default::default()
        },
        Duration::from_millis(900),
    )
    .await
    .unwrap();

    let sent = fake.received("setPilot");
    assert_eq!(sent.len(), 2, "one lost packet, one retry");
    assert_eq!(sent[0], sent[1]);
}

#[tokio::test]
async fn set_pilot_fails_when_every_packet_is_lost() {
    let fake = FakeBulb::start(Behaviour {
        drop_set_pilots: usize::MAX,
        ..Default::default()
    })
    .await;

    let err = set_pilot(
        fake.addr,
        LightChange {
            on: Some(true),
            ..Default::default()
        },
        Duration::from_millis(300),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("did not answer"), "{err}");
    assert_eq!(fake.received("setPilot").len(), 3);
}

#[tokio::test]
async fn set_pilot_fails_on_an_error_reply_without_retrying() {
    let fake = FakeBulb::start(Behaviour {
        reject_set_pilot: true,
        ..Default::default()
    })
    .await;

    let err = set_pilot(
        fake.addr,
        LightChange {
            rgb: Some([0, 0, 0]),
            ..Default::default()
        },
        Duration::from_secs(2),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("Invalid params"), "{err}");
    assert_eq!(fake.received("setPilot").len(), 1);
}

#[tokio::test]
async fn discover_bulbs_finds_the_bulb_once_with_its_module_name() {
    let fake = FakeBulb::start(Behaviour::default()).await;

    let bulbs = discover_bulbs(&fake.addr.to_string(), Duration::from_millis(600))
        .await
        .unwrap();

    assert_eq!(
        bulbs,
        [WizBulb {
            mac: MAC.to_string(),
            ip: fake.addr.ip(),
            pilot: WizPilot {
                on: true,
                dimming: Some(72),
                temp: Some(3000),
                rgb: None
            },
            module_name: Some("ESP01_SHRGB1C_31".to_string()),
        }]
    );
    assert_eq!(
        fake.received("getPilot").len(),
        2,
        "the probe is repeated once, and the two answers count as one bulb"
    );
}

#[tokio::test]
async fn discover_bulbs_normalizes_the_mac_and_tolerates_a_silent_config() {
    let fake = FakeBulb::start(Behaviour {
        pilot: json!({ "mac": "A8:BB:50:A1:B2:C3", "state": false, "sceneId": 4, "dimming": 50 }),
        module_name: None,
        ..Default::default()
    })
    .await;

    let bulbs = discover_bulbs(&fake.addr.to_string(), Duration::from_millis(300))
        .await
        .unwrap();
    assert_eq!(bulbs.len(), 1);
    assert_eq!(bulbs[0].mac, MAC);
    assert_eq!(bulbs[0].module_name, None);
    assert_eq!(
        bulbs[0].pilot,
        WizPilot {
            on: false,
            dimming: Some(50),
            temp: None,
            rgb: None
        }
    );
}

#[tokio::test]
async fn discover_bulbs_returns_nothing_when_nobody_answers() {
    let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = silent.local_addr().unwrap();

    let bulbs = discover_bulbs(&addr.to_string(), Duration::from_millis(200))
        .await
        .unwrap();
    assert!(bulbs.is_empty());
    assert!(discover_bulbs("not an address", Duration::from_millis(200))
        .await
        .is_err());
}

#[test]
fn light_from_wiz_maps_a_colour_bulb() {
    let light = light_from_wiz(
        &bulb(
            Some("ESP01_SHRGB1C_31"),
            WizPilot {
                on: true,
                dimming: Some(40),
                temp: None,
                rgb: Some([255, 0, 128]),
            },
        ),
        "Desk",
        "Office",
    );
    assert_eq!(light.id, format!("wiz:{MAC}"));
    assert_eq!(light.name, "Desk");
    assert_eq!(light.room, "Office");
    assert_eq!(light.backend, LightBackend::Wiz);
    assert!(light.on && light.reachable);
    assert_eq!(light.brightness, 40);
    assert_eq!(light.rgb, [255, 0, 128]);
    assert_eq!(light.color_mode, ColorMode::Rgb);
    assert!(light.supports_color && light.supports_temperature);
}

#[test]
fn light_from_wiz_maps_white_bulbs_by_module_name() {
    let white = WizPilot {
        on: false,
        dimming: None,
        temp: Some(4200),
        rgb: None,
    };

    let tunable = light_from_wiz(&bulb(Some("ESP56_SHTW3_01"), white.clone()), "Spot", "Hall");
    assert!(!tunable.on);
    assert_eq!(tunable.brightness, 100, "no dimming reported means full");
    assert_eq!(tunable.color_temp_kelvin, 4200);
    assert_eq!(tunable.color_mode, ColorMode::Temperature);
    assert!(!tunable.supports_color && tunable.supports_temperature);

    let dimmable = light_from_wiz(
        &bulb(
            Some("ESP06_SHDW9_01"),
            WizPilot {
                on: true,
                dimming: Some(55),
                temp: None,
                rgb: None,
            },
        ),
        "Bulb",
        "Hall",
    );
    assert!(!dimmable.supports_color && !dimmable.supports_temperature);
    assert_eq!(dimmable.color_mode, ColorMode::Temperature);
    assert_eq!(dimmable.color_temp_kelvin, 2700);
}

#[test]
fn light_from_wiz_guesses_when_the_module_is_unknown() {
    let colour = light_from_wiz(
        &bulb(
            None,
            WizPilot {
                on: true,
                dimming: Some(90),
                temp: None,
                rgb: Some([0, 255, 0]),
            },
        ),
        "A",
        "B",
    );
    assert!(colour.supports_color && colour.supports_temperature);

    let white = light_from_wiz(
        &bulb(
            None,
            WizPilot {
                on: true,
                dimming: Some(90),
                temp: Some(2700),
                rgb: None,
            },
        ),
        "A",
        "B",
    );
    assert!(!white.supports_color && white.supports_temperature);
}

#[test]
fn default_bulb_name_uses_the_last_four_mac_digits() {
    assert_eq!(default_bulb_name("a8bb50a1b2c3"), "WiZ Light B2C3");
}
