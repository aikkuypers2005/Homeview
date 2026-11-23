//! Hue driver tests against a stand-in bridge on localhost. Nothing here touches the real network.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use homeview_core::models::{ColorMode, LightBackend, LightChange};
use homeview_lighting::hue::{
    bridge_name_at, discover_bridges_at, request_app_key_at, rgb_to_cie_xy, HueBridgeClient,
    HueLinkError,
};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const APP_KEY: &str = "test-app-key";

const COLOR_LIGHT: &str = "11111111-aaaa-4aaa-8aaa-000000000001";
const WHITE_LIGHT: &str = "11111111-aaaa-4aaa-8aaa-000000000002";
const LOOSE_LIGHT: &str = "11111111-aaaa-4aaa-8aaa-000000000003";
const COLOR_DEVICE: &str = "22222222-bbbb-4bbb-8bbb-000000000001";
const WHITE_DEVICE: &str = "22222222-bbbb-4bbb-8bbb-000000000002";
const LOOSE_DEVICE: &str = "22222222-bbbb-4bbb-8bbb-000000000003";
const BRIDGE_DEVICE: &str = "22222222-bbbb-4bbb-8bbb-0000000000ff";

#[derive(Debug, Clone)]
struct Recorded {
    method: String,
    path: String,
    app_key: Option<String>,
    body: String,
}

/// A tiny HTTP server answering every request through `respond(method, path) -> (status, body)`.
struct MockServer {
    base_url: String,
    requests: Arc<Mutex<Vec<Recorded>>>,
}

impl MockServer {
    async fn start(respond: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let respond = Arc::new(respond);

        let log = requests.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let log = log.clone();
                let respond = respond.clone();
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let (head_end, content_length) = loop {
                        let n = stream.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        raw.extend_from_slice(&chunk[..n]);
                        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&raw[..pos]).to_string();
                            let length = header(&head, "content-length")
                                .and_then(|v| v.parse::<usize>().ok())
                                .unwrap_or(0);
                            break (pos + 4, length);
                        }
                    };
                    while raw.len() < head_end + content_length {
                        let n = stream.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        raw.extend_from_slice(&chunk[..n]);
                    }

                    let head = String::from_utf8_lossy(&raw[..head_end]).to_string();
                    let mut request_line = head.lines().next().unwrap_or("").split(' ');
                    let method = request_line.next().unwrap_or("").to_string();
                    let path = request_line.next().unwrap_or("").to_string();
                    log.lock().unwrap().push(Recorded {
                        method: method.clone(),
                        path: path.clone(),
                        app_key: header(&head, "hue-application-key"),
                        body: String::from_utf8_lossy(&raw[head_end..]).to_string(),
                    });

                    let (status, body) = respond(&method, &path);
                    let reply = format!(
                        "HTTP/1.1 {status} Mock\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(reply.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });

        Self { base_url, requests }
    }

    fn recorded(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }

    fn put_bodies(&self) -> Vec<(String, Value)> {
        self.recorded()
            .into_iter()
            .filter(|r| r.method == "PUT")
            .map(|r| (r.path, serde_json::from_str(&r.body).unwrap()))
            .collect()
    }
}

fn header(head: &str, name: &str) -> Option<String> {
    head.lines().skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.trim().to_string())
    })
}

fn clip(data: Value) -> (u16, String) {
    (200, json!({ "errors": [], "data": data }).to_string())
}

fn lights_json() -> Value {
    json!([
        {
            "id": COLOR_LIGHT,
            "id_v1": "/lights/1",
            "owner": { "rid": COLOR_DEVICE, "rtype": "device" },
            "metadata": { "name": "Sofa lamp", "archetype": "sultan_bulb" },
            "on": { "on": true },
            "dimming": { "brightness": 58.89, "min_dim_level": 0.2 },
            "color_temperature": {
                "mirek": null,
                "mirek_valid": false,
                "mirek_schema": { "mirek_minimum": 153, "mirek_maximum": 454 }
            },
            "color": {
                "xy": { "x": 0.6915, "y": 0.3083 },
                "gamut": {
                    "red": { "x": 0.6915, "y": 0.3083 },
                    "green": { "x": 0.17, "y": 0.7 },
                    "blue": { "x": 0.1532, "y": 0.0475 }
                },
                "gamut_type": "C"
            },
            "dynamics": { "status": "none", "speed": 0.0 },
            "mode": "normal",
            "type": "light"
        },
        {
            "id": WHITE_LIGHT,
            "owner": { "rid": WHITE_DEVICE, "rtype": "device" },
            "metadata": { "name": "Hallway spot", "archetype": "spot_bulb" },
            "on": { "on": false },
            "dimming": { "brightness": 0.39 },
            "mode": "normal",
            "type": "light"
        },
        {
            "id": LOOSE_LIGHT,
            "owner": { "rid": LOOSE_DEVICE, "rtype": "device" },
            "metadata": { "archetype": "table_shade" },
            "on": { "on": true },
            "dimming": { "brightness": 100.0 },
            "color_temperature": {
                "mirek": 366,
                "mirek_valid": true,
                "mirek_schema": { "mirek_minimum": 153, "mirek_maximum": 454 }
            },
            "type": "light",
            "a_field_from_the_future": { "anything": [1, 2, 3] }
        },
        { "id": 5, "metadata": "oops", "on": "yes" },
        { "id": "11111111-aaaa-4aaa-8aaa-000000000004", "metadata": { "name": "No state" } },
        "garbage"
    ])
}

fn rooms_json() -> Value {
    json!([
        {
            "id": "33333333-cccc-4ccc-8ccc-000000000001",
            "children": [{ "rid": COLOR_DEVICE, "rtype": "device" }],
            "services": [],
            "metadata": { "name": "Living room", "archetype": "living_room" },
            "type": "room"
        },
        {
            "id": "33333333-cccc-4ccc-8ccc-000000000002",
            "children": [{ "rid": WHITE_DEVICE, "rtype": "device" }],
            "metadata": { "name": "Hallway", "archetype": "hallway" },
            "type": "room"
        },
        { "id": "33333333-cccc-4ccc-8ccc-000000000003", "children": "broken" }
    ])
}

fn devices_json() -> Value {
    json!([
        { "id": COLOR_DEVICE, "metadata": { "name": "Sofa lamp device" }, "services": [{ "rid": COLOR_LIGHT, "rtype": "light" }] },
        { "id": WHITE_DEVICE, "metadata": { "name": "Hallway spot device" }, "services": [{ "rid": WHITE_LIGHT, "rtype": "light" }] },
        { "id": LOOSE_DEVICE, "metadata": { "name": "Reading lamp" }, "services": [{ "rid": LOOSE_LIGHT, "rtype": "light" }] },
        { "id": BRIDGE_DEVICE, "metadata": { "name": "Home Bridge" }, "services": [{ "rid": "44444444-dddd-4ddd-8ddd-000000000001", "rtype": "bridge" }] }
    ])
}

fn connectivity_json() -> Value {
    json!([
        { "id": "55555555-eeee-4eee-8eee-000000000001", "owner": { "rid": COLOR_DEVICE, "rtype": "device" }, "status": "connected" },
        { "id": "55555555-eeee-4eee-8eee-000000000002", "owner": { "rid": WHITE_DEVICE, "rtype": "device" }, "status": "connectivity_issue" },
        { "id": "55555555-eeee-4eee-8eee-000000000003", "owner": { "rid": LOOSE_DEVICE, "rtype": "device" }, "status": "connected" }
    ])
}

fn bridge_respond(method: &str, path: &str) -> (u16, String) {
    match (method, path) {
        ("GET", "/clip/v2/resource/light") => clip(lights_json()),
        ("GET", "/clip/v2/resource/room") => clip(rooms_json()),
        ("GET", "/clip/v2/resource/device") => clip(devices_json()),
        ("GET", "/clip/v2/resource/zigbee_connectivity") => clip(connectivity_json()),
        ("PUT", p) if p.starts_with("/clip/v2/resource/light/") => {
            let rid = p.trim_start_matches("/clip/v2/resource/light/");
            clip(json!([{ "rid": rid, "rtype": "light" }]))
        }
        _ => (
            404,
            json!({ "errors": [{ "description": "Not Found" }] }).to_string(),
        ),
    }
}

fn change() -> LightChange {
    LightChange::default()
}

#[tokio::test]
async fn fetch_lights_maps_rooms_state_and_capabilities() {
    let server = MockServer::start(bridge_respond).await;
    let client = HueBridgeClient::with_base_url(&server.base_url, APP_KEY).unwrap();

    let lights = client.fetch_lights().await.unwrap();
    assert_eq!(lights.len(), 3, "malformed entries are skipped: {lights:?}");

    let sofa = &lights[0];
    assert_eq!(sofa.id, format!("hue:{COLOR_LIGHT}"));
    assert_eq!(sofa.name, "Sofa lamp");
    assert_eq!(sofa.room, "Living room");
    assert_eq!(sofa.backend, LightBackend::PhilipsHue);
    assert!(sofa.on);
    assert_eq!(sofa.brightness, 59);
    assert_eq!(sofa.color_mode, ColorMode::Rgb);
    assert_eq!(sofa.color_temp_kelvin, 2700, "null mirek keeps the default");
    assert!(sofa.supports_color && sofa.supports_temperature);
    assert!(sofa.reachable);
    // The xy point is the red corner of the lamp's gamut.
    assert_eq!(sofa.rgb[0], 255);
    assert!(
        sofa.rgb[1] < 60 && sofa.rgb[2] < 60,
        "expected red, got {:?}",
        sofa.rgb
    );

    let spot = &lights[1];
    assert_eq!(spot.id, format!("hue:{WHITE_LIGHT}"));
    assert_eq!(spot.name, "Hallway spot");
    assert_eq!(spot.room, "Hallway");
    assert!(!spot.on);
    assert_eq!(spot.brightness, 1, "brightness never drops below 1");
    assert_eq!(spot.color_mode, ColorMode::Temperature);
    assert!(!spot.supports_color && !spot.supports_temperature);
    assert!(!spot.reachable, "connectivity_issue means unreachable");

    let loose = &lights[2];
    assert_eq!(loose.id, format!("hue:{LOOSE_LIGHT}"));
    assert_eq!(loose.name, "Reading lamp", "falls back to the device name");
    assert_eq!(loose.room, "Other");
    assert_eq!(loose.brightness, 100);
    assert_eq!(loose.color_mode, ColorMode::Temperature);
    assert_eq!(loose.color_temp_kelvin, 2732);
    assert!(!loose.supports_color && loose.supports_temperature);
    assert!(loose.reachable);

    let requests = server.recorded();
    assert_eq!(requests.len(), 4);
    for request in &requests {
        assert_eq!(request.method, "GET");
        assert_eq!(
            request.app_key.as_deref(),
            Some(APP_KEY),
            "{}",
            request.path
        );
    }
}

#[tokio::test]
async fn fetch_lights_survives_missing_optional_resources() {
    let server = MockServer::start(|method, path| match path {
        "/clip/v2/resource/device" => (500, "boom".to_string()),
        "/clip/v2/resource/zigbee_connectivity" => (200, "not json".to_string()),
        _ => bridge_respond(method, path),
    })
    .await;
    let client = HueBridgeClient::with_base_url(&server.base_url, APP_KEY).unwrap();

    let lights = client.fetch_lights().await.unwrap();
    assert_eq!(lights.len(), 3);
    assert!(lights.iter().all(|l| l.reachable));
    assert_eq!(lights[0].room, "Living room");
    assert_eq!(lights[2].name, "Hue light");
}

#[tokio::test]
async fn fetch_lights_fails_when_the_bridge_refuses_the_key() {
    let server = MockServer::start(|_, _| {
        (
            403,
            json!({ "errors": [{ "description": "unauthorized user" }] }).to_string(),
        )
    })
    .await;
    let client = HueBridgeClient::with_base_url(&server.base_url, "wrong").unwrap();

    let err = client.fetch_lights().await.unwrap_err();
    assert!(format!("{err:#}").contains("unauthorized user"), "{err:#}");
}

#[tokio::test]
async fn set_light_puts_exactly_the_changed_fields() {
    let server = MockServer::start(bridge_respond).await;
    let client = HueBridgeClient::with_base_url(format!("{}/", server.base_url), APP_KEY).unwrap();
    let id = format!("hue:{COLOR_LIGHT}");

    client.set_light(&id, change()).await.unwrap();
    assert!(
        server.recorded().is_empty(),
        "an empty change sends nothing"
    );

    client
        .set_light(
            &id,
            LightChange {
                on: Some(false),
                ..change()
            },
        )
        .await
        .unwrap();
    client
        .set_light(
            &id,
            LightChange {
                brightness: Some(40),
                ..change()
            },
        )
        .await
        .unwrap();
    client
        .set_light(
            &id,
            LightChange {
                kelvin: Some(2700),
                ..change()
            },
        )
        .await
        .unwrap();
    client
        .set_light(
            &id,
            LightChange {
                rgb: Some([255, 120, 40]),
                ..change()
            },
        )
        .await
        .unwrap();
    client
        .set_light(
            &id,
            LightChange {
                on: Some(true),
                brightness: Some(100),
                kelvin: Some(6500),
                rgb: None,
            },
        )
        .await
        .unwrap();

    let (x, y) = rgb_to_cie_xy([255, 120, 40]);
    let round = |v: f32| (f64::from(v) * 10_000.0).round() / 10_000.0;
    let expected = [
        json!({ "on": { "on": false } }),
        json!({ "on": { "on": true }, "dimming": { "brightness": 40.0 } }),
        json!({ "on": { "on": true }, "color_temperature": { "mirek": 370 } }),
        json!({ "on": { "on": true }, "color": { "xy": { "x": round(x), "y": round(y) } } }),
        json!({
            "on": { "on": true },
            "dimming": { "brightness": 100.0 },
            "color_temperature": { "mirek": 153 }
        }),
    ];
    let puts = server.put_bodies();
    assert_eq!(puts.len(), expected.len());
    for ((path, body), expected) in puts.iter().zip(&expected) {
        assert_eq!(path, &format!("/clip/v2/resource/light/{COLOR_LIGHT}"));
        assert_eq!(body, expected);
    }
    for request in server.recorded() {
        assert_eq!(request.app_key.as_deref(), Some(APP_KEY));
    }
}

#[tokio::test]
async fn set_light_keeps_mirek_inside_the_range_the_lamp_reported() {
    let server = MockServer::start(bridge_respond).await;
    let client = HueBridgeClient::with_base_url(&server.base_url, APP_KEY).unwrap();
    let id = format!("hue:{LOOSE_LIGHT}");
    let warmest = LightChange {
        kelvin: Some(2000),
        ..change()
    };

    client.set_light(&id, warmest).await.unwrap();
    client.fetch_lights().await.unwrap();
    client.set_light(&id, warmest).await.unwrap();

    let mireks: Vec<Value> = server
        .put_bodies()
        .into_iter()
        .map(|(_, body)| body["color_temperature"]["mirek"].clone())
        .collect();
    assert_eq!(mireks, [json!(500), json!(454)]);
}

#[tokio::test]
async fn set_light_reports_bridge_errors_and_rejects_bad_ids() {
    let server = MockServer::start(|_, _| {
        let body = json!({
            "errors": [
                { "description": "device (light) has communication issues, command (on) may not have effect" },
                { "description": "second problem" }
            ],
            "data": []
        });
        (207, body.to_string())
    })
    .await;
    let client = HueBridgeClient::with_base_url(&server.base_url, APP_KEY).unwrap();
    let off = LightChange {
        on: Some(false),
        ..change()
    };

    let err = client
        .set_light(&format!("hue:{COLOR_LIGHT}"), off)
        .await
        .unwrap_err();
    let text = format!("{err:#}");
    assert!(
        text.contains("communication issues") && text.contains("second problem"),
        "{text}"
    );

    assert!(client.set_light("hue:../../api", off).await.is_err());
    assert!(client.set_light("hue:", off).await.is_err());
    assert_eq!(server.recorded().len(), 1, "bad ids never reach the bridge");
}

#[tokio::test]
async fn set_light_fails_on_http_error_without_json() {
    let server = MockServer::start(|_, _| (503, "busy".to_string())).await;
    let client = HueBridgeClient::with_base_url(&server.base_url, APP_KEY).unwrap();

    let err = client
        .set_light(
            COLOR_LIGHT,
            LightChange {
                on: Some(true),
                ..change()
            },
        )
        .await
        .unwrap_err();
    assert!(format!("{err:#}").contains("503"), "{err:#}");
}

#[tokio::test]
async fn requests_fail_when_nothing_listens() {
    // Bind and drop to get a port that refuses connections.
    let port = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let client =
        HueBridgeClient::with_base_url(format!("http://127.0.0.1:{port}"), APP_KEY).unwrap();
    assert!(client.fetch_lights().await.is_err());
}

#[tokio::test]
async fn bridge_name_comes_from_the_bridge_device() {
    let server = MockServer::start(bridge_respond).await;
    let client = HueBridgeClient::with_base_url(&server.base_url, APP_KEY).unwrap();
    assert_eq!(client.bridge_name().await.unwrap(), "Home Bridge");
}

#[tokio::test]
async fn bridge_name_falls_back_to_the_public_config() {
    let server = MockServer::start(|method, path| {
        match (method, path) {
        ("GET", "/clip/v2/resource/device") => clip(json!([])),
        ("GET", "/api/config") => (
            200,
            json!({ "name": "Philips hue", "bridgeid": "001788FFFE123456", "apiversion": "1.60.0" })
                .to_string(),
        ),
        _ => (404, String::new()),
    }
    })
    .await;
    let client = HueBridgeClient::with_base_url(&server.base_url, APP_KEY).unwrap();
    assert_eq!(client.bridge_name().await.unwrap(), "Philips hue");
    assert_eq!(
        bridge_name_at(server.base_url.clone(), Duration::from_secs(2))
            .await
            .unwrap(),
        "Philips hue"
    );
}

#[tokio::test]
async fn request_app_key_reports_link_button_not_pressed() {
    let server = MockServer::start(|_, _| {
        let body = json!([{
            "error": { "type": 101, "address": "", "description": "link button not pressed" }
        }]);
        (200, body.to_string())
    })
    .await;

    let err = request_app_key_at(&server.base_url, "panel")
        .await
        .unwrap_err();
    assert!(matches!(err, HueLinkError::LinkButtonNotPressed), "{err}");
    assert!(err.to_string().contains("link button"));
}

#[tokio::test]
async fn request_app_key_returns_the_key_and_sends_the_documented_body() {
    let server = MockServer::start(|_, _| {
        let body = json!([{
            "success": { "username": "abcDEF123-key", "clientkey": "0123456789ABCDEF" }
        }]);
        (200, body.to_string())
    })
    .await;

    let key = request_app_key_at(&server.base_url, "panel").await.unwrap();
    assert_eq!(key, "abcDEF123-key");

    let requests = server.recorded();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/api");
    assert_eq!(
        serde_json::from_str::<Value>(&requests[0].body).unwrap(),
        json!({ "devicetype": "homeview#panel", "generateclientkey": true })
    );
}

#[tokio::test]
async fn request_app_key_passes_on_other_failures() {
    let server = MockServer::start(|_, _| {
        let body = json!([{
            "error": { "type": 7, "address": "/devicetype", "description": "invalid value for parameter, devicetype" }
        }]);
        (200, body.to_string())
    })
    .await;
    let err = request_app_key_at(&server.base_url, "panel")
        .await
        .unwrap_err();
    assert!(matches!(err, HueLinkError::Other(_)));
    assert!(err.to_string().contains("invalid value"), "{err}");

    let server = MockServer::start(|_, _| (200, "<html>hello</html>".to_string())).await;
    let err = request_app_key_at(&server.base_url, "panel")
        .await
        .unwrap_err();
    assert!(matches!(err, HueLinkError::Other(_)));
}

#[tokio::test]
async fn discover_bridges_at_lists_usable_bridges() {
    let server = MockServer::start(|_, _| {
        let body = json!([
            { "id": "001788fffe123456", "internalipaddress": "192.168.1.20", "port": 443 },
            { "id": "001788fffe123456", "internalipaddress": "192.168.1.20", "port": 443 },
            { "id": "ecb5fafffe654321", "internalipaddress": "192.168.1.21" },
            { "id": "no-address" },
            42
        ]);
        (200, body.to_string())
    })
    .await;

    let bridges = discover_bridges_at(&server.base_url, Duration::from_secs(2))
        .await
        .unwrap();
    let summary: Vec<(&str, &str, Option<&str>)> = bridges
        .iter()
        .map(|b| (b.id.as_str(), b.ip.as_str(), b.name.as_deref()))
        .collect();
    assert_eq!(
        summary,
        [
            ("001788fffe123456", "192.168.1.20", None),
            ("ecb5fafffe654321", "192.168.1.21", None)
        ]
    );
}

#[tokio::test]
async fn discover_bridges_at_reports_failures() {
    let limited = MockServer::start(|_, _| (429, String::new())).await;
    let err = discover_bridges_at(&limited.base_url, Duration::from_secs(2))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("rate limited"), "{err}");

    let empty = MockServer::start(|_, _| (200, "[]".to_string())).await;
    assert!(discover_bridges_at(&empty.base_url, Duration::from_secs(2))
        .await
        .unwrap()
        .is_empty());

    let wrong = MockServer::start(|_, _| (200, "{}".to_string())).await;
    assert!(discover_bridges_at(&wrong.base_url, Duration::from_secs(2))
        .await
        .is_err());
}
