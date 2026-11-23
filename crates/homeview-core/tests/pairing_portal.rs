//! End-to-end checks of the phone setup page over real HTTP on localhost.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use homeview_core::accounts::{AccountStore, IntegrationApp, SavedWizBulb};
use homeview_core::qr_portal::{spawn_qr_portal_server, PairingRegistry, SharedPairing};
use homeview_core::setup::{PortalReply, PortalRequest};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};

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

/// Plays the device hub: answers each submitted form with the next prepared reply and records
/// what was submitted.
fn spawn_fake_hub(
    mut requests: mpsc::UnboundedReceiver<PortalRequest>,
    replies: Vec<PortalReply>,
) -> Arc<Mutex<Vec<(IntegrationApp, Vec<(String, String)>)>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        let mut replies = replies.into_iter();
        while let Some(request) = requests.recv().await {
            let mut fields: Vec<_> = request.fields.into_iter().collect();
            fields.sort();
            log.lock().unwrap().push((request.app, fields));
            let reply = replies.next().expect("an unexpected form reached the hub");
            let _ = request.reply.send(reply);
        }
    });
    seen
}

#[tokio::test]
async fn portal_requires_the_displayed_code_and_closes_when_inactive() {
    let port = 20_000 + (std::process::id() % 20_000) as u16;
    let store = Arc::new(Mutex::new(AccountStore::default()));
    let pairing: SharedPairing = Arc::new(Mutex::new(PairingRegistry::default()));
    let (active_tx, active_rx) = watch::channel(false);
    let (requests_tx, requests_rx) = mpsc::unbounded_channel();
    let seen = spawn_fake_hub(
        requests_rx,
        vec![
            PortalReply::Failed {
                message: "No speaker answered at <that> address.".into(),
            },
            PortalReply::Done {
                heading: "Connected".into(),
                detail: "Living Room is ready.".into(),
            },
        ],
    );

    spawn_qr_portal_server(
        port,
        Arc::clone(&store),
        Arc::clone(&pairing),
        active_rx,
        requests_tx,
    );

    // Closed until a setup screen opens it.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        TcpStream::connect(("127.0.0.1", port)).await.is_err(),
        "the portal must not listen while inactive"
    );

    active_tx.send(true).expect("portal task alive");
    wait_until_open(port).await;

    let app = IntegrationApp::Sonos;
    let code = pairing.lock().unwrap().issue(app);
    let wrong = if code == "000000" { "111111" } else { "000000" };

    // The form is only served with the right code.
    let denied = get(port, &format!("/pair/sonos?code={wrong}"))
        .await
        .unwrap();
    assert!(denied.starts_with("HTTP/1.1 403"), "{denied}");
    let missing = get(port, "/pair/sonos").await.unwrap();
    assert!(missing.starts_with("HTTP/1.1 403"), "{missing}");
    let form = get(port, &format!("/pair/sonos?code={code}"))
        .await
        .unwrap();
    assert!(form.starts_with("HTTP/1.1 200"), "{form}");
    assert!(
        !form.to_lowercase().contains("type=\"password\""),
        "the setup form must not ask for a password"
    );

    // A submission without the right code never reaches the hub.
    let rejected = post(
        port,
        "/pair/sonos/submit",
        &format!("code={wrong}&address=10.0.0.9"),
    )
    .await
    .unwrap();
    assert!(rejected.starts_with("HTTP/1.1 403"), "{rejected}");
    assert!(seen.lock().unwrap().is_empty());

    // When the hub cannot connect, its message is shown (escaped) and the code still works.
    let failed = post(
        port,
        "/pair/sonos/submit",
        &format!("code={code}&address=10.0.0.9"),
    )
    .await
    .unwrap();
    assert!(failed.starts_with("HTTP/1.1 200"), "{failed}");
    assert!(
        failed.contains("No speaker answered at &lt;that&gt; address."),
        "{failed}"
    );

    let accepted = post(
        port,
        "/pair/sonos/submit",
        &format!("code={code}&address=192.168.1.60"),
    )
    .await
    .unwrap();
    assert!(accepted.starts_with("HTTP/1.1 200"), "{accepted}");
    assert!(accepted.contains("Living Room is ready."), "{accepted}");
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[1].0, IntegrationApp::Sonos);
        assert!(seen[1]
            .1
            .contains(&("address".to_string(), "192.168.1.60".to_string())));
    }

    // Once setup has finished the code is used up.
    let replay = post(
        port,
        "/pair/sonos/submit",
        &format!("code={code}&address=192.168.1.61"),
    )
    .await
    .unwrap();
    assert!(replay.starts_with("HTTP/1.1 403"), "{replay}");
    assert_eq!(seen.lock().unwrap().len(), 2);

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

#[tokio::test]
async fn spotify_sign_in_takes_two_steps_and_wiz_page_lists_saved_lights() {
    let port = 41_000 + (std::process::id() % 20_000) as u16;
    let mut initial = AccountStore::default();
    initial.wiz_bulbs.push(SavedWizBulb {
        mac: "a8bb50d4a1b2".into(),
        ip: "192.168.1.77".into(),
        name: "WiZ Light A1B2".into(),
        room: "Other".into(),
        module_name: None,
    });
    let store = Arc::new(Mutex::new(initial));
    let pairing: SharedPairing = Arc::new(Mutex::new(PairingRegistry::default()));
    let (_active_tx, active_rx) = watch::channel(true);
    let (requests_tx, requests_rx) = mpsc::unbounded_channel();
    let authorize_url = "https://accounts.spotify.com/authorize?client_id=abc&state=xyz";
    let seen = spawn_fake_hub(
        requests_rx,
        vec![
            PortalReply::SpotifyLogin {
                authorize_url: authorize_url.into(),
                error: None,
            },
            PortalReply::SpotifyLogin {
                authorize_url: authorize_url.into(),
                error: Some("That address has no code in it.".into()),
            },
            PortalReply::Done {
                heading: "Signed In".into(),
                detail: "Signed in as Aik.".into(),
            },
        ],
    );
    spawn_qr_portal_server(
        port,
        Arc::clone(&store),
        Arc::clone(&pairing),
        active_rx,
        requests_tx,
    );
    wait_until_open(port).await;

    let code = pairing.lock().unwrap().issue(IntegrationApp::Spotify);
    let step_one = post(
        port,
        "/pair/spotify/submit",
        &format!("code={code}&client_id=abc"),
    )
    .await
    .unwrap();
    assert!(
        step_one.contains("https://accounts.spotify.com/authorize?client_id=abc&amp;state=xyz"),
        "{step_one}"
    );
    assert!(step_one.contains("name=\"redirect\""), "{step_one}");

    // A bad paste shows the reason and keeps the sign-in page.
    let bad_paste = post(
        port,
        "/pair/spotify/submit",
        &format!("code={code}&redirect=hello"),
    )
    .await
    .unwrap();
    assert!(bad_paste.contains("That address has no code in it."));
    assert!(bad_paste.contains("name=\"redirect\""));

    let pasted = "http%3A%2F%2F127.0.0.1%3A8900%2Fcallback%3Fcode%3DAQB123%26state%3Dxyz";
    let finished = post(
        port,
        "/pair/spotify/submit",
        &format!("code={code}&redirect={pasted}"),
    )
    .await
    .unwrap();
    assert!(finished.contains("Signed in as Aik."), "{finished}");
    assert!(seen.lock().unwrap()[2].1.contains(&(
        "redirect".to_string(),
        "http://127.0.0.1:8900/callback?code=AQB123&state=xyz".to_string()
    )));

    // The WiZ page offers a name and a room for each saved light.
    let wiz_code = pairing.lock().unwrap().issue(IntegrationApp::Wiz);
    let wiz = get(port, &format!("/pair/wiz?code={wiz_code}"))
        .await
        .unwrap();
    assert!(wiz.contains("name=\"name_a8bb50d4a1b2\""), "{wiz}");
    assert!(wiz.contains("name=\"room_a8bb50d4a1b2\""), "{wiz}");
    assert!(wiz.contains("value=\"WiZ Light A1B2\""), "{wiz}");
}
