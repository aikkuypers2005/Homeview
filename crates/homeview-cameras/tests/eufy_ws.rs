//! Runs the Eufy client against an in-test WebSocket server that plays `eufy-security-ws`.

use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use homeview_cameras::eufy_ws::{
    spawn_eufy_client, spawn_eufy_client_with, ClientOptions, EufyDevice, EufyEvent, VideoCodec,
};
use serde_json::{json, Value};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

type Socket = WebSocketStream<TcpStream>;

const WAIT: Duration = Duration::from_secs(5);

fn fast_retry() -> ClientOptions {
    ClientOptions {
        retry_initial: Duration::from_millis(50),
        retry_max: Duration::from_millis(200),
    }
}

async fn listen() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    (listener, url)
}

async fn accept(listener: &TcpListener) -> Socket {
    let (stream, _) = tokio::time::timeout(WAIT, listener.accept())
        .await
        .expect("the client did not connect")
        .unwrap();
    tokio_tungstenite::accept_async(stream).await.unwrap()
}

async fn send(socket: &mut Socket, message: Value) {
    socket
        .send(Message::Text(message.to_string()))
        .await
        .unwrap();
}

/// The next command from the client.
async fn command(socket: &mut Socket) -> Value {
    loop {
        let message = tokio::time::timeout(WAIT, socket.next())
            .await
            .expect("the client sent nothing")
            .expect("the client closed the connection")
            .unwrap();
        if let Message::Text(text) = message {
            return serde_json::from_str(&text).unwrap();
        }
    }
}

async fn reply(socket: &mut Socket, to: &Value, result: Value) {
    let message =
        json!({"type":"result","success":true,"messageId":to["messageId"],"result":result});
    send(socket, message).await;
}

async fn event(socket: &mut Socket, body: Value) {
    send(socket, json!({"type":"event","event":body})).await;
}

/// Plays the helper's side of the handshake and returns the commands it received.
async fn handshake(socket: &mut Socket, devices: &[(&str, Value)]) -> Vec<Value> {
    let mut seen = Vec::new();
    send(
        socket,
        json!({"type":"version","driverVersion":"3.1.0","serverVersion":"1.9.3",
            "minSchemaVersion":0,"maxSchemaVersion":21}),
    )
    .await;

    let schema = command(socket).await;
    reply(socket, &schema, json!({})).await;
    seen.push(schema);

    let start = command(socket).await;
    let serials: Vec<&str> = devices.iter().map(|(serial, _)| *serial).collect();
    let state = json!({"state":{
        "driver":{"version":"3.1.0","connected":true,"pushConnected":true,"mqttConnected":true},
        "stations":["T8010HOMEBASE"],"devices":serials}});
    reply(socket, &start, state).await;
    seen.push(start);

    for _ in devices {
        let request = command(socket).await;
        let serial = request["serialNumber"].as_str().unwrap().to_string();
        let properties = &devices.iter().find(|(s, _)| *s == serial).unwrap().1;
        reply(
            socket,
            &request,
            json!({"serialNumber":serial,"properties":properties}),
        )
        .await;
        seen.push(request);
    }
    seen
}

async fn next_event(events: &mut UnboundedReceiver<EufyEvent>) -> EufyEvent {
    tokio::time::timeout(WAIT, events.recv())
        .await
        .expect("no event arrived")
        .expect("the client stopped")
}

fn video_chunk(serial: &str, data: &[u8]) -> Value {
    json!({"source":"device","event":"livestream video data","serialNumber":serial,
        "buffer":{"type":"Buffer","data":data},
        "metadata":{"videoCodec":"H265","videoFPS":15,"videoHeight":1080,"videoWidth":1920}})
}

#[tokio::test]
async fn full_session_delivers_events_in_order() {
    const BELL: &str = "T8210N0023";
    const CAM: &str = "T8113N0044";
    let chunk_one: Vec<u8> = vec![0, 0, 0, 1, 64, 1, 12, 255];
    let chunk_two: Vec<u8> = (0..=255).collect();

    let (listener, url) = listen().await;
    let (first, second) = (chunk_one.clone(), chunk_two.clone());
    let server = tokio::spawn(async move {
        let mut socket = accept(&listener).await;
        let devices = [
            (
                BELL,
                json!({"name":"Front door","model":"T8210","type":7,"battery":80,"motionDetected":false}),
            ),
            (CAM, json!({"name":"Garden","model":"T8113","type":8})),
        ];
        let mut seen = handshake(&mut socket, &devices).await;

        event(
            &mut socket,
            json!({"source":"device","event":"rings","serialNumber":BELL,"state":true}),
        )
        .await;
        event(
            &mut socket,
            json!({"source":"device","event":"property changed","serialNumber":BELL,
                "name":"battery","value":71}),
        )
        .await;

        let start = command(&mut socket).await;
        reply(&mut socket, &start, json!({"async":true})).await;
        seen.push(start);
        event(
            &mut socket,
            json!({"source":"device","event":"livestream started","serialNumber":BELL}),
        )
        .await;
        event(&mut socket, video_chunk(BELL, &first)).await;
        event(&mut socket, video_chunk(BELL, &second)).await;

        // Stay connected until the client shuts down.
        while let Some(Ok(message)) = socket.next().await {
            if message.is_close() {
                break;
            }
        }
        seen
    });

    let (handle, mut events) = spawn_eufy_client_with(url, fast_retry());

    let bell = EufyDevice {
        serial: BELL.to_string(),
        name: "Front door".to_string(),
        model: "T8210".to_string(),
        is_doorbell: true,
        battery_percent: Some(80),
        motion_detected: false,
    };
    let camera = EufyDevice {
        serial: CAM.to_string(),
        name: "Garden".to_string(),
        model: "T8113".to_string(),
        is_doorbell: false,
        battery_percent: None,
        motion_detected: false,
    };
    match next_event(&mut events).await {
        EufyEvent::Connected { devices } => assert_eq!(devices, vec![bell.clone(), camera]),
        other => panic!("expected Connected, got {other:?}"),
    }
    match next_event(&mut events).await {
        EufyEvent::Ring { serial } => assert_eq!(serial, BELL),
        other => panic!("expected Ring, got {other:?}"),
    }
    match next_event(&mut events).await {
        EufyEvent::DeviceUpdated(device) => assert_eq!(
            device,
            EufyDevice {
                battery_percent: Some(71),
                ..bell
            }
        ),
        other => panic!("expected DeviceUpdated, got {other:?}"),
    }

    handle.start_livestream(BELL);
    match next_event(&mut events).await {
        EufyEvent::LivestreamStarted { serial } => assert_eq!(serial, BELL),
        other => panic!("expected LivestreamStarted, got {other:?}"),
    }
    for expected in [chunk_one, chunk_two] {
        match next_event(&mut events).await {
            EufyEvent::Video {
                serial,
                codec,
                data,
            } => {
                assert_eq!(serial, BELL);
                assert_eq!(codec, VideoCodec::H265);
                assert_eq!(data, expected);
            }
            other => panic!("expected Video, got {other:?}"),
        }
    }

    handle.shutdown();
    let closed = tokio::time::timeout(WAIT, events.recv()).await;
    assert!(
        matches!(closed, Ok(None)),
        "shutdown must end the event stream without further events, got {closed:?}"
    );

    let seen = tokio::time::timeout(WAIT, server).await.unwrap().unwrap();
    let summary: Vec<(String, Option<String>)> = seen
        .iter()
        .map(|c| {
            (
                c["command"].as_str().unwrap().to_string(),
                c["serialNumber"].as_str().map(str::to_string),
            )
        })
        .collect();
    let with =
        |command: &str, serial: Option<&str>| (command.to_string(), serial.map(str::to_string));
    assert_eq!(
        summary,
        vec![
            with("set_api_schema", None),
            with("start_listening", None),
            with("device.get_properties", Some(BELL)),
            with("device.get_properties", Some(CAM)),
            with("device.start_livestream", Some(BELL)),
        ]
    );
    assert_eq!(seen[0]["schemaVersion"], 21);
    let mut ids: Vec<&str> = seen
        .iter()
        .map(|c| c["messageId"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(
        ids.len(),
        seen.len(),
        "every command needs its own messageId"
    );
}

#[tokio::test]
async fn reconnects_after_the_helper_closes_the_connection() {
    let started = Instant::now();
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let mut socket = accept(&listener).await;
        handshake(&mut socket, &[]).await;
        event(
            &mut socket,
            json!({"source":"device","event":"livestream started","serialNumber":"CAM1"}),
        )
        .await;
        socket.close(None).await.unwrap();
        drop(socket);

        let mut socket = accept(&listener).await;
        handshake(&mut socket, &[("CAM1", json!({"name":"Garden","type":8}))]).await;
        while let Some(Ok(message)) = socket.next().await {
            if message.is_close() {
                break;
            }
        }
    });

    let (handle, mut events) = spawn_eufy_client_with(url, fast_retry());
    assert!(
        matches!(next_event(&mut events).await, EufyEvent::Connected { devices } if devices.is_empty())
    );
    assert!(matches!(
        next_event(&mut events).await,
        EufyEvent::LivestreamStarted { .. }
    ));
    // A stream cannot outlive the connection it ran on.
    assert!(
        matches!(next_event(&mut events).await, EufyEvent::LivestreamStopped { serial } if serial == "CAM1")
    );
    match next_event(&mut events).await {
        EufyEvent::Disconnected { reason } => assert!(!reason.is_empty()),
        other => panic!("expected Disconnected, got {other:?}"),
    }
    match next_event(&mut events).await {
        EufyEvent::Connected { devices } => {
            assert_eq!(devices.len(), 1);
            assert_eq!(devices[0].serial, "CAM1");
        }
        other => panic!("expected Connected, got {other:?}"),
    }
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "reconnecting took {:?}",
        started.elapsed()
    );

    handle.shutdown();
    tokio::time::timeout(WAIT, server).await.unwrap().unwrap();
}

#[tokio::test]
async fn failed_start_livestream_becomes_command_failed() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let mut socket = accept(&listener).await;
        handshake(&mut socket, &[("CAM1", json!({"name":"Garden","type":8}))]).await;
        let start = command(&mut socket).await;
        assert_eq!(start["command"], "device.start_livestream");
        send(
            &mut socket,
            json!({"type":"result","success":false,"messageId":start["messageId"],
                "errorCode":"device_not_found"}),
        )
        .await;
        while let Some(Ok(message)) = socket.next().await {
            if message.is_close() {
                break;
            }
        }
    });

    let (handle, mut events) = spawn_eufy_client_with(url, fast_retry());
    assert!(matches!(
        next_event(&mut events).await,
        EufyEvent::Connected { .. }
    ));
    handle.start_livestream("CAM1");
    match next_event(&mut events).await {
        EufyEvent::CommandFailed {
            command,
            serial,
            message,
        } => {
            assert_eq!(command, "device.start_livestream");
            assert_eq!(serial, "CAM1");
            assert_eq!(message, "The Eufy helper does not know this camera.");
        }
        other => panic!("expected CommandFailed, got {other:?}"),
    }

    handle.shutdown();
    tokio::time::timeout(WAIT, server).await.unwrap().unwrap();
}

#[tokio::test]
async fn helper_that_is_not_logged_in_needs_attention() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let mut socket = accept(&listener).await;
        send(
            &mut socket,
            json!({"type":"version","driverVersion":"3.1.0","serverVersion":"1.9.3",
                "minSchemaVersion":0,"maxSchemaVersion":21}),
        )
        .await;
        let schema = command(&mut socket).await;
        reply(&mut socket, &schema, json!({})).await;
        let start = command(&mut socket).await;
        let state = json!({"state":{
            "driver":{"version":"3.1.0","connected":false,"pushConnected":false,"mqttConnected":false},
            "stations":[],"devices":[]}});
        reply(&mut socket, &start, state).await;
        event(
            &mut socket,
            json!({"source":"driver","event":"captcha request","captchaId":"abc","captcha":"data:image/png;base64,AAAA"}),
        )
        .await;

        // The owner solves the captcha in the helper; it logs in and reports its devices.
        event(&mut socket, json!({"source":"driver","event":"connected"})).await;
        let again = command(&mut socket).await;
        assert_eq!(again["command"], "start_listening");
        let state = json!({"state":{
            "driver":{"version":"3.1.0","connected":true,"pushConnected":true,"mqttConnected":true},
            "stations":[],"devices":["BELL1"]}});
        reply(&mut socket, &again, state).await;
        let request = command(&mut socket).await;
        reply(
            &mut socket,
            &request,
            json!({"serialNumber":"BELL1","properties":{"name":"Front door","type":5}}),
        )
        .await;
        while let Some(Ok(message)) = socket.next().await {
            if message.is_close() {
                break;
            }
        }
    });

    let (handle, mut events) = spawn_eufy_client_with(url, fast_retry());
    for _ in 0..2 {
        match next_event(&mut events).await {
            EufyEvent::HelperNeedsAttention { reason } => assert!(!reason.is_empty()),
            other => panic!("expected HelperNeedsAttention, got {other:?}"),
        }
    }
    match next_event(&mut events).await {
        EufyEvent::Connected { devices } => {
            assert_eq!(devices.len(), 1);
            assert!(devices[0].is_doorbell);
        }
        other => panic!("expected Connected, got {other:?}"),
    }

    handle.shutdown();
    tokio::time::timeout(WAIT, server).await.unwrap().unwrap();
}

#[tokio::test]
async fn unreachable_helper_is_reported_and_commands_are_refused() {
    // Bind and release a port so that nothing is listening on it.
    let (listener, url) = listen().await;
    drop(listener);

    let (handle, mut events) = spawn_eufy_client_with(url, fast_retry());
    handle.start_livestream("CAM1");

    let mut disconnected = false;
    let mut refused = false;
    while !(disconnected && refused) {
        match next_event(&mut events).await {
            EufyEvent::Disconnected { reason } => {
                assert!(reason.contains("ws://127.0.0.1"), "{reason}");
                disconnected = true;
            }
            EufyEvent::CommandFailed {
                command, serial, ..
            } => {
                assert_eq!(command, "device.start_livestream");
                assert_eq!(serial, "CAM1");
                refused = true;
            }
            other => panic!("unexpected event {other:?}"),
        }
    }

    handle.shutdown();
    let stopped =
        tokio::time::timeout(WAIT, async { while events.recv().await.is_some() {} }).await;
    assert!(stopped.is_ok(), "shutdown must stop the retry loop");
}

#[tokio::test]
async fn default_client_uses_the_same_entry_point() {
    let (listener, url) = listen().await;
    let server = tokio::spawn(async move {
        let mut socket = accept(&listener).await;
        handshake(&mut socket, &[]).await;
    });
    let (handle, mut events) = spawn_eufy_client(url);
    assert!(matches!(
        next_event(&mut events).await,
        EufyEvent::Connected { .. }
    ));
    handle.shutdown();
    tokio::time::timeout(WAIT, server).await.unwrap().unwrap();
}
