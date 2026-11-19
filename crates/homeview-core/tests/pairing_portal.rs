//! End-to-end checks of the pairing portal over real HTTP on localhost.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use homeview_core::accounts::{AccountStore, IntegrationApp};
use homeview_core::events::{EventBus, HomeEvent};
use homeview_core::qr_portal::{
    spawn_qr_portal_server, PairingRegistry, PairingTarget, SharedPairing,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::watch;

/// Sends one raw HTTP request and returns the full response text.
async fn http(port: u16, request: String) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
    stream.write_all(request.as_bytes()).await?;
    let mut response = String::new();
    stream.read_to_string(&mut response).await?;
    Ok(response)
}

async fn get(port: u16, path: &str) -> std::io::Result<String> {
    http(
        port,
        format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n"),
    )
    .await
}

async fn post(port: u16, path: &str, body: &str) -> std::io::Result<String> {
    http(
        port,
        format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    )
    .await
}

/// Retries until the portal has bound its port.
async fn wait_until_open(port: u16) {
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("portal never opened on port {port}");
}

#[tokio::test]
async fn portal_requires_the_displayed_code_and_closes_when_inactive() {
    let port = 20_000 + (std::process::id() % 20_000) as u16;
    let store = Arc::new(Mutex::new(AccountStore::default()));
    let pairing: SharedPairing = Arc::new(Mutex::new(PairingRegistry::default()));
    let (active_tx, active_rx) = watch::channel(false);
    let (bus, _commands) = EventBus::new();
    let mut events = bus.subscribe();

    spawn_qr_portal_server(
        port,
        Arc::clone(&store),
        None,
        Arc::clone(&pairing),
        active_rx,
        bus.clone(),
    );

    // Closed until a setup screen opens it.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        TcpStream::connect(("127.0.0.1", port)).await.is_err(),
        "the portal must not listen while inactive"
    );

    active_tx.send(true).expect("portal task alive");
    wait_until_open(port).await;

    let target = PairingTarget::App(IntegrationApp::Eufy);
    let code = pairing.lock().unwrap().issue(target);
    let wrong = if code == "000000" { "111111" } else { "000000" };

    // The form is only served with the right code.
    let denied = get(port, &format!("/pair/eufy?code={wrong}"))
        .await
        .unwrap();
    assert!(denied.starts_with("HTTP/1.1 403"), "{denied}");
    let missing = get(port, "/pair/eufy").await.unwrap();
    assert!(missing.starts_with("HTTP/1.1 403"), "{missing}");
    let form = get(port, &format!("/pair/eufy?code={code}")).await.unwrap();
    assert!(form.starts_with("HTTP/1.1 200"), "{form}");
    assert!(
        !form.to_lowercase().contains("type=\"password\""),
        "the setup form must not ask for a password"
    );

    // A submission without the right code changes nothing.
    let rejected = post(
        port,
        "/pair/eufy/submit",
        &format!("code={wrong}&display_name=Intruder&account_id=x"),
    )
    .await
    .unwrap();
    assert!(rejected.starts_with("HTTP/1.1 403"), "{rejected}");
    assert!(!store.lock().unwrap().is_connected(IntegrationApp::Eufy));

    // With the right code the details are saved and the display is notified.
    let accepted = post(
        port,
        "/pair/eufy/submit",
        &format!("code={code}&display_name=Home&account_id=me%40example.com&password=hunter2"),
    )
    .await
    .unwrap();
    assert!(accepted.starts_with("HTTP/1.1 200"), "{accepted}");
    let saved = store
        .lock()
        .unwrap()
        .get(IntegrationApp::Eufy)
        .cloned()
        .expect("details saved");
    assert_eq!(saved.display_name, "Home");
    assert_eq!(saved.account_id, "me@example.com");
    assert!(!serde_json::to_string(&saved).unwrap().contains("hunter2"));
    assert!(matches!(
        events.try_recv(),
        Ok(HomeEvent::AccountsUpdated(_))
    ));

    // The code is single-use.
    let replay = post(
        port,
        "/pair/eufy/submit",
        &format!("code={code}&display_name=Again&account_id=y"),
    )
    .await
    .unwrap();
    assert!(replay.starts_with("HTTP/1.1 403"), "{replay}");
    assert_eq!(
        store
            .lock()
            .unwrap()
            .get(IntegrationApp::Eufy)
            .unwrap()
            .display_name,
        "Home"
    );

    // Leaving the setup screen closes the port again.
    active_tx.send(false).expect("portal task alive");
    let mut closed = false;
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", port)).await.is_err() {
            closed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(closed, "the portal must stop listening once inactive");
}
