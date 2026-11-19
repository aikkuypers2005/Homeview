//! Local pairing portal.
//!
//! While a setup screen is open on the display, this serves a small phone-friendly page on the
//! LAN so setup details can be typed on a phone instead of the wall panel. It records which
//! account or device each integration should use. It does **not** sign in to any third-party
//! service and never asks for or stores a password.
//!
//! Every request must carry the short-lived code shown in the QR on the display.

use std::collections::HashMap;
use std::net::UdpSocket;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::Local;
use qrcode::{Color as QrColor, QrCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use crate::accounts::{AccountStore, ConnectedAccount, IntegrationApp, PairingSession};
use crate::events::{EventBus, HomeEvent};
use crate::models::RgbaFrame;

pub const DEFAULT_PORTAL_PORT: u16 = 8900;
/// A pairing code stops working this long after it was shown.
pub const CODE_LIFETIME: Duration = Duration::from_secs(600);
/// After this many wrong guesses a code is thrown away and a new QR must be generated.
pub const MAX_FAILED_ATTEMPTS: u8 = 5;
const MAX_FIELD_CHARS: usize = 80;

/// What a pairing code grants access to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PairingTarget {
    /// The index page listing every integration.
    Hub,
    App(IntegrationApp),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeCheck {
    Valid,
    Expired,
    Wrong,
}

struct IssuedCode {
    code: String,
    issued_at: Instant,
    failed_attempts: u8,
}

/// The codes currently shown on the display. Shared between the UI side and the portal.
#[derive(Default)]
pub struct PairingRegistry {
    codes: HashMap<PairingTarget, IssuedCode>,
}

pub type SharedPairing = Arc<Mutex<PairingRegistry>>;

impl PairingRegistry {
    /// Issues a fresh code for `target`, replacing any earlier one.
    pub fn issue(&mut self, target: PairingTarget) -> String {
        self.issue_at(target, Instant::now())
    }

    pub fn issue_at(&mut self, target: PairingTarget, now: Instant) -> String {
        let code = random_six_digits();
        self.codes.insert(
            target,
            IssuedCode {
                code: code.clone(),
                issued_at: now,
                failed_attempts: 0,
            },
        );
        code
    }

    /// The live code for `target`, if one has been issued and has not expired.
    pub fn current(&self, target: PairingTarget) -> Option<String> {
        self.codes
            .get(&target)
            .filter(|c| c.issued_at.elapsed() < CODE_LIFETIME)
            .map(|c| c.code.clone())
    }

    pub fn check(&mut self, target: PairingTarget, presented: &str) -> CodeCheck {
        self.check_at(target, presented, Instant::now())
    }

    /// Validates a presented code. Wrong guesses are counted; too many discard the code.
    pub fn check_at(&mut self, target: PairingTarget, presented: &str, now: Instant) -> CodeCheck {
        let Some(issued) = self.codes.get_mut(&target) else {
            return CodeCheck::Wrong;
        };
        if now.saturating_duration_since(issued.issued_at) >= CODE_LIFETIME {
            self.codes.remove(&target);
            return CodeCheck::Expired;
        }
        if constant_time_eq(issued.code.as_bytes(), presented.trim().as_bytes()) {
            return CodeCheck::Valid;
        }
        issued.failed_attempts += 1;
        if issued.failed_attempts >= MAX_FAILED_ATTEMPTS {
            self.codes.remove(&target);
        }
        CodeCheck::Wrong
    }

    /// Codes are single-use: call this once a submission has been accepted.
    pub fn consume(&mut self, target: PairingTarget) {
        self.codes.remove(&target);
    }

    pub fn clear(&mut self) {
        self.codes.clear();
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Six random digits from the OS-seeded hasher state.
///
/// This guards a short-lived, attempt-limited LAN pairing step; it is not a cryptographic secret.
fn random_six_digits() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    hasher.write_u128(nanos);
    format!("{:06}", hasher.finish() % 1_000_000)
}

/// Finds the primary LAN IPv4 address. Connecting a UDP socket sends no packets.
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

/// Renders `payload` as a dark-on-white QR code with a quiet zone, `target_px` square.
pub fn render_qr_rgba(payload: &str, target_px: u32) -> RgbaFrame {
    let size = target_px.max(120);
    let Ok(code) = QrCode::new(payload.as_bytes()) else {
        return RgbaFrame::new(size, size, vec![255u8; (size * size * 4) as usize]);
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
            let inside = mx >= quiet_modules
                && my >= quiet_modules
                && mx < quiet_modules + modules_w
                && my < quiet_modules + modules_w;
            let is_dark = inside && {
                let qx = (mx - quiet_modules) as usize;
                let qy = (my - quiet_modules) as usize;
                colors[qy * (modules_w as usize) + qx] == QrColor::Dark
            };
            if is_dark {
                let idx = ((py * size + px) * 4) as usize;
                buf[idx..idx + 3].copy_from_slice(&[14, 15, 20]);
            }
        }
    }

    RgbaFrame::new(size, size, buf)
}

pub fn pairing_url(app: IntegrationApp, lan_ip: &str, port: u16, code: &str) -> String {
    format!("http://{lan_ip}:{port}/pair/{}?code={code}", app.slug())
}

pub fn hub_url(lan_ip: &str, port: u16, code: &str) -> String {
    format!("http://{lan_ip}:{port}/?code={code}")
}

pub fn build_pairing_session(
    app: IntegrationApp,
    lan_ip: &str,
    port: u16,
    code: &str,
) -> PairingSession {
    let pair_url = pairing_url(app, lan_ip, port, code);
    let qr_frame = render_qr_rgba(&pair_url, 240);
    PairingSession {
        app,
        code: code.to_string(),
        pair_url,
        qr_frame,
    }
}

/// Runs the pairing portal on `0.0.0.0:{port}` only while `active` is `true`.
///
/// The listener is dropped as soon as `active` goes back to `false`, so the port is closed
/// whenever no setup screen is showing.
pub fn spawn_qr_portal_server(
    port: u16,
    store: Arc<Mutex<AccountStore>>,
    store_path: Option<PathBuf>,
    pairing: SharedPairing,
    mut active: watch::Receiver<bool>,
    bus: EventBus,
) {
    tokio::spawn(async move {
        let bind_addr = format!("0.0.0.0:{port}");
        loop {
            while !*active.borrow() {
                if active.changed().await.is_err() {
                    return;
                }
            }

            let listener = match TcpListener::bind(&bind_addr).await {
                Ok(l) => {
                    tracing::info!("Pairing portal open on http://{bind_addr}");
                    l
                }
                Err(err) => {
                    tracing::warn!("Could not open pairing portal on {bind_addr}: {err}");
                    if active.changed().await.is_err() {
                        return;
                    }
                    continue;
                }
            };

            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let Ok((stream, _peer)) = accepted else { continue };
                        let store = Arc::clone(&store);
                        let store_path = store_path.clone();
                        let pairing = Arc::clone(&pairing);
                        let bus = bus.clone();
                        tokio::spawn(async move {
                            let served = tokio::time::timeout(
                                Duration::from_secs(10),
                                handle_http_connection(stream, store, store_path, pairing, bus),
                            )
                            .await;
                            if let Ok(Err(err)) = served {
                                tracing::debug!("Pairing portal request failed: {err:#}");
                            }
                        });
                    }
                    changed = active.changed() => {
                        if changed.is_err() {
                            return;
                        }
                        if !*active.borrow() {
                            break;
                        }
                    }
                }
            }
            tracing::info!("Pairing portal closed");
        }
    });
}

struct HttpRequest {
    method: String,
    path: String,
    query: HashMap<String, String>,
    body: String,
}

async fn read_http_request(stream: &mut TcpStream) -> anyhow::Result<Option<HttpRequest>> {
    let mut buf = Vec::with_capacity(4096);
    let mut temp = [0u8; 2048];
    let header_end = loop {
        let n = stream.read(&mut temp).await?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&temp[..n]);
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 16_384 {
            return Ok(None);
        }
    };

    let header_str = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = header_str.lines();
    let mut parts = lines.next().unwrap_or("").split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let raw_target = parts.next().unwrap_or("/").to_string();

    let mut content_length = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<usize>().unwrap_or(0).min(8_192);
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

    let body_end = (header_end + content_length).min(buf.len());
    let body = String::from_utf8_lossy(&buf[header_end..body_end]).to_string();
    let (path, query) = raw_target.split_once('?').unwrap_or((&raw_target, ""));

    Ok(Some(HttpRequest {
        method,
        path: path.to_string(),
        query: parse_form_urlencoded(query),
        body,
    }))
}

async fn handle_http_connection(
    mut stream: TcpStream,
    store: Arc<Mutex<AccountStore>>,
    store_path: Option<PathBuf>,
    pairing: SharedPairing,
    bus: EventBus,
) -> anyhow::Result<()> {
    let Some(req) = read_http_request(&mut stream).await? else {
        return Ok(());
    };

    let trimmed = req.path.trim_matches('/');
    let segs: Vec<&str> = if trimmed.is_empty() {
        Vec::new()
    } else {
        trimmed.split('/').collect()
    };
    let query_code = req.query.get("code").cloned().unwrap_or_default();

    let (status, html) = match (req.method.as_str(), segs.as_slice()) {
        ("GET", []) => {
            let mut reg = pairing.lock().expect("pairing registry poisoned");
            match reg.check(PairingTarget::Hub, &query_code) {
                CodeCheck::Valid => {
                    // Each link carries that integration's own code.
                    let links: Vec<(IntegrationApp, String)> = IntegrationApp::ALL
                        .into_iter()
                        .map(|app| {
                            let target = PairingTarget::App(app);
                            let code = reg.current(target).unwrap_or_else(|| reg.issue(target));
                            (app, code)
                        })
                        .collect();
                    ("200 OK", render_portal_index_html(&links))
                }
                other => ("403 Forbidden", render_code_problem_html(other)),
            }
        }
        ("GET", ["pair", slug]) => match IntegrationApp::from_slug(slug) {
            Some(app) => {
                let check = pairing
                    .lock()
                    .expect("pairing registry poisoned")
                    .check(PairingTarget::App(app), &query_code);
                match check {
                    CodeCheck::Valid => ("200 OK", render_pair_form_html(app, &query_code)),
                    other => ("403 Forbidden", render_code_problem_html(other)),
                }
            }
            None => (
                "404 Not Found",
                render_message_html("Unknown integration", ""),
            ),
        },
        ("POST", ["pair", slug, "submit"]) => match IntegrationApp::from_slug(slug) {
            Some(app) => {
                let form = parse_form_urlencoded(&req.body);
                let presented = form.get("code").cloned().unwrap_or_default();
                let target = PairingTarget::App(app);
                let check = {
                    let mut reg = pairing.lock().expect("pairing registry poisoned");
                    let check = reg.check(target, &presented);
                    if check == CodeCheck::Valid {
                        reg.consume(target);
                    }
                    check
                };
                match check {
                    CodeCheck::Valid => {
                        let account = account_from_portal_form(app, &form);
                        let snapshot = {
                            let mut guard = store.lock().expect("account store poisoned");
                            guard.set_account(account.clone());
                            if let Some(path) = &store_path {
                                if let Err(err) = guard.save_to_path(path) {
                                    tracing::warn!("Failed saving {}: {:#}", path.display(), err);
                                }
                            }
                            guard.clone()
                        };
                        bus.publish_event(HomeEvent::AccountsUpdated(snapshot));
                        ("200 OK", render_success_html(&account))
                    }
                    other => ("403 Forbidden", render_code_problem_html(other)),
                }
            }
            None => (
                "404 Not Found",
                render_message_html("Unknown integration", ""),
            ),
        },
        _ => (
            "404 Not Found",
            render_message_html(
                "Homeview setup",
                "Open Settings on your Homeview display and scan the code shown there.",
            ),
        ),
    };

    write_html_response(&mut stream, status, &html).await
}

async fn write_html_response(
    stream: &mut TcpStream,
    status: &str,
    html: &str,
) -> anyhow::Result<()> {
    let bytes = html.as_bytes();
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Connection: close\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\r\n",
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

/// Builds the saved setup details from a submitted form. Blank fields fall back to placeholders
/// and every field is length-limited.
pub fn account_from_portal_form(
    app: IntegrationApp,
    form: &HashMap<String, String>,
) -> ConnectedAccount {
    let field = |key: &str, fallback: &str| -> String {
        let value = form
            .get(key)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback);
        value
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_FIELD_CHARS)
            .collect()
    };

    ConnectedAccount {
        app,
        display_name: field("display_name", app.title()),
        account_id: field("account_id", "Not provided"),
        plan_or_detail: field("plan_or_detail", "Not provided"),
        connected_at: Local::now().format("%b %-d, %Y · %H:%M").to_string(),
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

const PAGE_STYLE: &str = r#"
*{box-sizing:border-box;}
body{margin:0;padding:24px 16px 40px;background:#000;color:#f5f7fa;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif;}
.wrap{max-width:440px;margin:0 auto;}
h1{font-size:28px;margin:0 0 6px;letter-spacing:-0.4px;}
.sub{color:#98989f;font-size:15px;line-height:1.45;margin:0 0 22px;}
.group-label{color:#8e8e93;font-size:12px;font-weight:600;text-transform:uppercase;letter-spacing:0.6px;margin:18px 0 8px 14px;}
.card{background:#1c1c1e;border-radius:16px;padding:4px 16px;overflow:hidden;}
.field{padding:12px 0;border-bottom:1px solid rgba(255,255,255,0.08);}
.field:last-child{border-bottom:none;}
label{display:block;color:#98989f;font-size:12px;font-weight:600;margin-bottom:5px;}
input{width:100%;background:transparent;border:none;color:#fff;font-size:16px;outline:none;padding:2px 0;}
button{margin-top:24px;width:100%;padding:16px;border:none;border-radius:14px;font-size:17px;font-weight:700;cursor:pointer;}
.row{display:flex;justify-content:space-between;align-items:center;padding:16px 2px;color:#fff;text-decoration:none;border-bottom:1px solid rgba(255,255,255,0.08);font-weight:600;}
.row:last-child{border-bottom:none;}
.chev{color:#8e8e93;font-size:22px;}
.foot{margin-top:16px;color:#8e8e93;font-size:13px;text-align:center;line-height:1.45;}
.center{text-align:center;padding-top:32px;}
.ok{width:64px;height:64px;border-radius:999px;background:#30d158;color:#051409;font-size:34px;font-weight:800;line-height:64px;margin:0 auto 18px;}
.acct{margin-top:18px;padding:12px 16px;border-radius:12px;background:#2c2c2e;color:#fff;font-weight:600;font-size:15px;}
"#;

fn page(title: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{}</title><style>{PAGE_STYLE}</style></head><body><div class=\"wrap\">{body}</div></body></html>",
        html_escape(title)
    )
}

fn render_message_html(heading: &str, detail: &str) -> String {
    page(
        heading,
        &format!(
            "<div class=\"center\"><h1>{}</h1><p class=\"sub\">{}</p></div>",
            html_escape(heading),
            html_escape(detail)
        ),
    )
}

fn render_code_problem_html(check: CodeCheck) -> String {
    let (heading, detail) = match check {
        CodeCheck::Expired => (
            "This code has expired",
            "Tap New QR Code on your Homeview display, then scan again.",
        ),
        _ => (
            "This code isn't valid",
            "Scan the QR code currently shown on your Homeview display.",
        ),
    };
    render_message_html(heading, detail)
}

fn render_portal_index_html(links: &[(IntegrationApp, String)]) -> String {
    let items: String = links
        .iter()
        .map(|(app, code)| {
            format!(
                "<a class=\"row\" href=\"/pair/{}?code={}\"><span>{}</span><span class=\"chev\">›</span></a>",
                app.slug(),
                html_escape(code),
                html_escape(app.title())
            )
        })
        .collect();

    page(
        "Homeview Setup",
        &format!(
            "<h1>Homeview Setup</h1>\
             <p class=\"sub\">Choose what to set up on your Homeview display.</p>\
             <div class=\"card\">{items}</div>"
        ),
    )
}

fn render_pair_form_html(app: IntegrationApp, code: &str) -> String {
    let (accent, on_accent, f1_label, f1_ph, f2_label, f2_ph, f3_label, f3_ph) = match app {
        IntegrationApp::Spotify => (
            "#1ED760",
            "#08100A",
            "Your Name",
            "Name shown on the display",
            "Spotify Account Email",
            "you@example.com",
            "Plan",
            "Spotify Premium",
        ),
        IntegrationApp::Sonos => (
            "#0A84FF",
            "#FFFFFF",
            "Speaker Name",
            "Living Room Soundbar",
            "Speaker IP Address",
            "192.168.1.60",
            "Notes",
            "Optional",
        ),
        IntegrationApp::Eufy => (
            "#0A84FF",
            "#FFFFFF",
            "Home Name",
            "Home",
            "Eufy Account Email",
            "you@example.com",
            "Cameras",
            "Front Doorbell, Garden",
        ),
        IntegrationApp::PhilipsHue => (
            "#FF9F0A",
            "#1A1200",
            "Bridge Name",
            "Hue Bridge",
            "Bridge IP Address",
            "192.168.1.50",
            "Notes",
            "Optional",
        ),
        IntegrationApp::Wiz => (
            "#32ADE6",
            "#FFFFFF",
            "Home Name",
            "Home",
            "Broadcast Address",
            "192.168.1.255",
            "Notes",
            "Optional",
        ),
    };

    let field = |label: &str, name: &str, placeholder: &str, required: bool| {
        format!(
            "<div class=\"field\"><label>{}</label><input name=\"{name}\" placeholder=\"{}\" maxlength=\"{MAX_FIELD_CHARS}\" autocomplete=\"off\"{}></div>",
            html_escape(label),
            html_escape(placeholder),
            if required { " required" } else { "" }
        )
    };

    page(
        &format!("Set Up {}", app.title()),
        &format!(
            "<h1>{title}</h1>\
             <p class=\"sub\">Tell your Homeview display which {title} setup to use.</p>\
             <form method=\"POST\" action=\"/pair/{slug}/submit\">\
             <input type=\"hidden\" name=\"code\" value=\"{code}\">\
             <div class=\"group-label\">Details</div>\
             <div class=\"card\">{f1}{f2}{f3}</div>\
             <button type=\"submit\" style=\"background:{accent};color:{on_accent}\">Save</button>\
             </form>\
             <div class=\"foot\">These details are stored only on your Homeview display. \
             No password is needed, and none is stored.</div>",
            title = html_escape(app.title()),
            slug = app.slug(),
            code = html_escape(code),
            f1 = field(f1_label, "display_name", f1_ph, true),
            f2 = field(f2_label, "account_id", f2_ph, true),
            f3 = field(f3_label, "plan_or_detail", f3_ph, false),
        ),
    )
}

fn render_success_html(account: &ConnectedAccount) -> String {
    page(
        "Saved",
        &format!(
            "<div class=\"center\"><div class=\"ok\">✓</div><h1>Saved</h1>\
             <p class=\"sub\">Your Homeview display has been updated. You can close this page.</p>\
             <div class=\"acct\">{} · {}</div></div>",
            html_escape(&account.display_name),
            html_escape(&account.account_id)
        ),
    )
}
