use std::collections::HashMap;
use std::net::UdpSocket;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use chrono::Local;
use qrcode::{Color as QrColor, QrCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::accounts::{AccountStore, ConnectedAccount, IntegrationApp, PairingSession};
use crate::events::{EventBus, HomeEvent};
use crate::models::RgbaFrame;

pub const DEFAULT_PORTAL_PORT: u16 = 8900;

/// Detects the primary outbound LAN IPv4 address without sending any network packets.
pub fn detect_lan_ipv4() -> String {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip().to_string();
                if !ip.starts_with("127.") && ip != "0.0.0.0" {
                    return ip;
                }
            }
        }
    }
    "127.0.0.1".to_string()
}

/// Renders a high-contrast QR code (`#111114` modules on `#FFFFFF` quiet zone) into an `RgbaFrame`.
pub fn render_qr_rgba(payload: &str, target_px: u32) -> RgbaFrame {
    let size = target_px.max(120);
    let Ok(code) = QrCode::new(payload.as_bytes()) else {
        let fallback = vec![255u8; (size * size * 4) as usize];
        return RgbaFrame::new(size, size, fallback);
    };

    let modules_w = code.width() as u32;
    let quiet_modules = 3_u32;
    let total_modules = modules_w + quiet_modules * 2;
    let colors = code.to_colors();

    let mut buf = vec![255u8; (size * size * 4) as usize];
    for py in 0..size {
        let my = (py * total_modules) / size;
        for px in 0..size {
            let mx = (px * total_modules) / size;
            let is_dark = if mx >= quiet_modules
                && my >= quiet_modules
                && mx < quiet_modules + modules_w
                && my < quiet_modules + modules_w
            {
                let qx = (mx - quiet_modules) as usize;
                let qy = (my - quiet_modules) as usize;
                colors[qy * (modules_w as usize) + qx] == QrColor::Dark
            } else {
                false
            };

            let idx = ((py * size + px) * 4) as usize;
            if is_dark {
                buf[idx] = 14;
                buf[idx + 1] = 15;
                buf[idx + 2] = 20;
                buf[idx + 3] = 255;
            } else {
                buf[idx] = 255;
                buf[idx + 1] = 255;
                buf[idx + 2] = 255;
                buf[idx + 3] = 255;
            }
        }
    }

    RgbaFrame::new(size, size, buf)
}

pub fn build_pairing_session(
    app: IntegrationApp,
    lan_ip: &str,
    port: u16,
    nonce: u64,
) -> PairingSession {
    let hash_seed = (nonce.wrapping_mul(6364136223846793005))
        .wrapping_add((app as u64 + 1) * 1442695040888963407);
    let six_digit = 100_000 + (hash_seed % 900_000);
    let code = format!("{six_digit:06}");
    let pair_url = format!("http://{lan_ip}:{port}/pair/{}?code={code}", app.slug());
    let qr_frame = render_qr_rgba(&pair_url, 240);

    PairingSession {
        app,
        code,
        pair_url,
        qr_frame,
    }
}

pub fn build_all_pairing_sessions(
    lan_ip: &str,
    port: u16,
    nonce: u64,
) -> HashMap<IntegrationApp, PairingSession> {
    IntegrationApp::ALL
        .into_iter()
        .map(|app| (app, build_pairing_session(app, lan_ip, port, nonce)))
        .collect()
}

/// Spawns the lightweight local Wi-Fi QR pairing HTTP server on `0.0.0.0:{port}`.
/// Scanning a QR code on iPhone/Android opens an Apple-styled mobile login/setup sheet
/// that saves credentials directly to `AccountStore` and updates the touchscreen live.
pub fn spawn_qr_portal_server(
    port: u16,
    store: Arc<Mutex<AccountStore>>,
    store_path: PathBuf,
    bus: EventBus,
) {
    tokio::spawn(async move {
        let bind_addr = format!("0.0.0.0:{port}");
        let listener = match TcpListener::bind(&bind_addr).await {
            Ok(l) => {
                tracing::info!("Local QR Pairing Portal listening on http://{bind_addr}");
                l
            }
            Err(err) => {
                tracing::warn!("Could not bind QR Pairing Portal on {bind_addr}: {err}");
                return;
            }
        };

        loop {
            let Ok((stream, _peer)) = listener.accept().await else {
                continue;
            };
            let store = Arc::clone(&store);
            let store_path = store_path.clone();
            let bus = bus.clone();
            tokio::spawn(async move {
                let _ = handle_http_connection(stream, store, store_path, bus).await;
            });
        }
    });
}

async fn handle_http_connection(
    mut stream: TcpStream,
    store: Arc<Mutex<AccountStore>>,
    store_path: PathBuf,
    bus: EventBus,
) -> anyhow::Result<()> {
    let mut buf = Vec::with_capacity(4096);
    let mut temp = [0u8; 2048];
    let header_end;

    loop {
        let n = stream.read(&mut temp).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&temp[..n]);
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > 16_384 {
            return Ok(());
        }
    }

    let header_str = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = header_str.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let raw_target = parts.next().unwrap_or("/");

    let mut content_length = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<usize>().unwrap_or(0).min(32_768);
            }
        }
    }

    while buf.len() < header_end + content_length {
        let n = stream.read(&mut temp).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&temp[..n]);
    }

    let body_str = if buf.len() > header_end {
        String::from_utf8_lossy(&buf[header_end..(header_end + content_length).min(buf.len())])
            .to_string()
    } else {
        String::new()
    };

    let (path, query) = raw_target.split_once('?').unwrap_or((raw_target, ""));
    let query_map = parse_form_urlencoded(query);
    let trimmed = path.trim_matches('/');
    let segs: Vec<&str> = if trimmed.is_empty() {
        Vec::new()
    } else {
        trimmed.split('/').collect()
    };

    match (method, segs.as_slice()) {
        ("GET", []) => {
            let html = render_portal_index_html();
            write_html_response(&mut stream, "200 OK", &html).await?;
        }
        ("GET", ["pair", slug]) => {
            if let Some(app) = IntegrationApp::from_slug(slug) {
                let code = query_map
                    .get("code")
                    .cloned()
                    .unwrap_or_else(|| "------".to_string());
                let html = render_pair_form_html(app, &code);
                write_html_response(&mut stream, "200 OK", &html).await?;
            } else {
                write_html_response(&mut stream, "404 Not Found", "<h1>Unknown App</h1>").await?;
            }
        }
        ("POST", ["pair", slug, "submit"]) => {
            if let Some(app) = IntegrationApp::from_slug(slug) {
                let form = parse_form_urlencoded(&body_str);
                let account = account_from_portal_form(app, &form);
                let snapshot = {
                    let mut guard = store.lock().expect("account store poisoned");
                    guard.set_account(account.clone());
                    if let Err(err) = guard.save_to_path(&store_path) {
                        tracing::warn!("Failed saving {}: {:#}", store_path.display(), err);
                    }
                    guard.clone()
                };
                bus.publish_event(HomeEvent::AccountsUpdated(snapshot));
                let html = render_success_html(&account);
                write_html_response(&mut stream, "200 OK", &html).await?;
            } else {
                write_html_response(&mut stream, "404 Not Found", "<h1>Unknown App</h1>").await?;
            }
        }
        _ => {
            write_html_response(
                &mut stream,
                "404 Not Found",
                "<h1>Homeview Local Pairing Portal</h1><p>Scan a QR code from Settings on your Homeview display.</p>",
            )
            .await?;
        }
    }

    Ok(())
}

async fn write_html_response(
    stream: &mut TcpStream,
    status: &str,
    html: &str,
) -> anyhow::Result<()> {
    let bytes = html.as_bytes();
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        bytes.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(bytes).await?;
    stream.flush().await?;
    Ok(())
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

pub fn parse_form_urlencoded(input: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in input.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).trim().to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn account_from_portal_form(
    app: IntegrationApp,
    form: &HashMap<String, String>,
) -> ConnectedAccount {
    let sample = app.sample_connected_account();
    let non_empty = |key: &str, fallback: &str| -> String {
        form.get(key)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback)
            .to_string()
    };

    ConnectedAccount {
        app,
        display_name: non_empty("display_name", &sample.display_name),
        account_id: non_empty("account_id", &sample.account_id),
        plan_or_detail: non_empty("plan_or_detail", &sample.plan_or_detail),
        connected_at: Local::now().format("%b %-d, %Y · %H:%M").to_string(),
        auth_secret: non_empty("auth_secret", "local_qr_paired_session"),
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn render_portal_index_html() -> String {
    let items: String = IntegrationApp::ALL
        .iter()
        .map(|app| {
            format!(
                r#"<a class="row" href="/pair/{slug}?code=LOCAL"><span>{title}</span><span class="chev">›</span></a>"#,
                slug = app.slug(),
                title = app.title()
            )
        })
        .collect();

    format!(
        r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Homeview Setup</title>
<style>
body{{margin:0;padding:24px 18px;background:#000;color:#f5f7fa;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif;}}
.wrap{{max-width:440px;margin:0 auto;}}
h1{{font-size:28px;margin:8px 0 6px;}}
p{{color:#98989f;font-size:15px;margin:0 0 22px;}}
.card{{background:#1c1c1e;border-radius:16px;overflow:hidden;}}
.row{{display:flex;justify-content:space-between;align-items:center;padding:16px 18px;color:#fff;text-decoration:none;border-bottom:1px solid rgba(255,255,255,0.08);font-weight:600;}}
.row:last-child{{border-bottom:none;}}
.chev{{color:#8e8e93;font-size:22px;}}
</style></head>
<body><div class="wrap">
<h1>Homeview Pairing</h1>
<p>Select an integration on your local Wi-Fi network to sign in or pair with your 10.1" Homeview display.</p>
<div class="card">{items}</div>
</div></body></html>"#
    )
}

fn render_pair_form_html(app: IntegrationApp, code: &str) -> String {
    let (accent, f1_label, f1_ph, f2_label, f2_ph, f3_label, f3_ph, secret_label, cta) = match app {
        IntegrationApp::Spotify => (
            "#1ED760",
            "Display Name",
            "Aik Kuypers",
            "Spotify Account Email",
            "you@example.com",
            "Subscription Tier",
            "Spotify Premium",
            "OAuth Refresh Token (Optional)",
            "Sign In to Spotify",
        ),
        IntegrationApp::Sonos => (
            "#0A84FF",
            "Soundbar / Room Name",
            "Living Room Sonos Arc",
            "Sonos Speaker IP",
            "192.168.1.60:1400",
            "Output Configuration",
            "Sonos S2 · HDMI eARC + Spotify",
            "Household ID (Optional)",
            "Link Sonos Soundbar",
        ),
        IntegrationApp::Eufy => (
            "#0A84FF",
            "HomeBase / Account Name",
            "HomeBase 3 Security",
            "Anker / Eufy Email",
            "you@example.com",
            "Cameras Summary",
            "Front Doorbell + Garden Cam",
            "Eufy Password or WebSocket Token",
            "Sign In to Eufy Security",
        ),
        IntegrationApp::PhilipsHue => (
            "#FF9F0A",
            "Hue Bridge Name",
            "Philips Hue Bridge",
            "Hue Bridge Local IP",
            "192.168.1.50",
            "Lighting Zone Summary",
            "Hue CLIP v2 Local HTTPS",
            "Hue Application Key (or press Bridge button)",
            "Pair Philips Hue Bridge",
        ),
        IntegrationApp::Wiz => (
            "#32ADE6",
            "WiZ Home / Mesh Name",
            "WiZ Home Mesh",
            "UDP Broadcast Address",
            "255.255.255.255:38899",
            "Bulb Group",
            "Local Wi-Fi UDP Smart Bulbs",
            "Optional Room Filter",
            "Connect WiZ Lights",
        ),
    };

    let text_on_accent = if app == IntegrationApp::Spotify || app == IntegrationApp::PhilipsHue {
        "#08100A"
    } else {
        "#FFFFFF"
    };

    format!(
        r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Sign In · {title}</title>
<style>
*{{box-sizing:border-box;}}
body{{margin:0;padding:24px 16px 40px;background:#000;color:#f5f7fa;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif;}}
.wrap{{max-width:440px;margin:0 auto;}}
.badge{{display:inline-block;padding:5px 12px;border-radius:999px;background:#1c1c1e;color:#98989f;font-size:13px;font-weight:600;margin-bottom:12px;}}
h1{{font-size:28px;margin:0 0 6px;letter-spacing:-0.4px;}}
.sub{{color:#98989f;font-size:15px;line-height:1.45;margin:0 0 22px;}}
.group-label{{color:#8e8e93;font-size:12px;font-weight:600;text-transform:uppercase;letter-spacing:0.6px;margin:18px 0 8px 14px;}}
.card{{background:#1c1c1e;border-radius:16px;padding:4px 16px;}}
.field{{padding:12px 0;border-bottom:1px solid rgba(255,255,255,0.08);}}
.field:last-child{{border-bottom:none;}}
label{{display:block;color:#98989f;font-size:12px;font-weight:600;margin-bottom:5px;}}
input{{width:100%;background:transparent;border:none;color:#fff;font-size:16px;outline:none;padding:2px 0;}}
button{{margin-top:24px;width:100%;padding:16px;border:none;border-radius:14px;background:{accent};color:{text_on_accent};font-size:17px;font-weight:700;cursor:pointer;}}
.foot{{margin-top:16px;color:#636366;font-size:12px;text-align:center;line-height:1.4;}}
</style></head>
<body><div class="wrap">
<div class="badge">Homeview Local Wi-Fi · Code {code}</div>
<h1>{title}</h1>
<p class="sub">{subtitle}</p>
<form method="POST" action="/pair/{slug}/submit">
  <div class="group-label">Account Details</div>
  <div class="card">
    <div class="field"><label>{f1_label}</label><input name="display_name" placeholder="{f1_ph}" required></div>
    <div class="field"><label>{f2_label}</label><input name="account_id" placeholder="{f2_ph}" required></div>
    <div class="field"><label>{f3_label}</label><input name="plan_or_detail" value="{f3_ph}"></div>
    <div class="field"><label>{secret_label}</label><input type="password" name="auth_secret" placeholder="Stored locally on Raspberry Pi"></div>
  </div>
  <button type="submit">{cta}</button>
</form>
<div class="foot">Direct LAN connection to your Homeview display. Credentials never leave your home network.</div>
</div></body></html>"#,
        title = html_escape(app.title()),
        subtitle = html_escape(app.subtitle()),
        slug = app.slug(),
        code = html_escape(code),
    )
}

fn render_success_html(account: &ConnectedAccount) -> String {
    format!(
        r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Connected · {app}</title>
<style>
body{{margin:0;padding:48px 20px;background:#000;color:#f5f7fa;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif;text-align:center;}}
.wrap{{max-width:400px;margin:0 auto;background:#1c1c1e;border-radius:22px;padding:32px 24px;}}
.ok{{width:64px;height:64px;border-radius:999px;background:#30d158;color:#051409;font-size:34px;font-weight:800;line-height:64px;margin:0 auto 18px;}}
h1{{font-size:24px;margin:0 0 8px;}}
p{{color:#98989f;font-size:15px;line-height:1.45;margin:0;}}
.acct{{margin-top:18px;padding:12px 16px;border-radius:12px;background:#2c2c2e;color:#fff;font-weight:600;font-size:15px;}}
</style></head>
<body><div class="wrap">
<div class="ok">✓</div>
<h1>{app} Connected</h1>
<p>Your Homeview 10.1" display has been updated automatically. You may close this tab on your phone.</p>
<div class="acct">{name} · {id}</div>
</div></body></html>"#,
        app = html_escape(account.app.title()),
        name = html_escape(&account.display_name),
        id = html_escape(&account.account_id),
    )
}
