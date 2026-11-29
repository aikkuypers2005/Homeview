//! Phone setup page.
//!
//! While a setup screen is open on the display, this serves a small phone-friendly page on the
//! LAN so that addresses, names and the Spotify sign-in can be done on a phone instead of the
//! wall panel. Submitted forms are handed to the device hub, which does the connecting.
//!
//! It never asks for or stores a password. Every request must carry the short-lived code shown
//! in the QR on the display.

use std::collections::HashMap;
use std::net::UdpSocket;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use homeview_i18n::{tr, trf};
use qrcode::{Color as QrColor, QrCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, watch};

use crate::accounts::{AccountStore, IntegrationApp, PairingSession, SavedWizBulb};
use crate::models::RgbaFrame;
use crate::setup::{PortalReply, PortalRequest};

pub const DEFAULT_PORTAL_PORT: u16 = 8900;
/// Where Spotify sends the phone after sign-in. Nothing listens there on the phone; the owner
/// copies the address back into the setup page. Spotify only allows plain http for loopback.
pub const SPOTIFY_REDIRECT_URI: &str = "http://127.0.0.1:8900/callback";
/// A pairing code stops working this long after it was shown.
pub const CODE_LIFETIME: Duration = Duration::from_secs(600);
/// After this many wrong guesses a code is thrown away and a new QR must be generated.
pub const MAX_FAILED_ATTEMPTS: u8 = 5;
/// Longest value accepted for an ordinary form field.
pub const MAX_FIELD_CHARS: usize = 80;
/// The pasted Spotify address carries a long code, so it gets more room.
const MAX_LONG_FIELD_CHARS: usize = 2000;
/// How long the page waits for the hub to act on a form before giving up.
const HUB_REPLY_TIMEOUT: Duration = Duration::from_secs(40);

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
    codes: HashMap<IntegrationApp, IssuedCode>,
}

pub type SharedPairing = Arc<Mutex<PairingRegistry>>;

impl PairingRegistry {
    /// Issues a fresh code for `app`, replacing any earlier one.
    pub fn issue(&mut self, app: IntegrationApp) -> String {
        self.issue_at(app, Instant::now())
    }

    pub fn issue_at(&mut self, app: IntegrationApp, now: Instant) -> String {
        self.issue_code(app, random_six_digits(), now)
    }

    /// Issues the fixed code of picture runs (see [`crate::pictures`]), so the QR and the code
    /// on screen are the same in every run. Never used outside them.
    pub fn issue_for_pictures(&mut self, app: IntegrationApp) -> String {
        self.issue_code(
            app,
            crate::pictures::PAIRING_CODE.to_string(),
            Instant::now(),
        )
    }

    fn issue_code(&mut self, app: IntegrationApp, code: String, now: Instant) -> String {
        self.codes.insert(
            app,
            IssuedCode {
                code: code.clone(),
                issued_at: now,
                failed_attempts: 0,
            },
        );
        code
    }

    pub fn check(&mut self, app: IntegrationApp, presented: &str) -> CodeCheck {
        self.check_at(app, presented, Instant::now())
    }

    /// Validates a presented code. Wrong guesses are counted; too many discard the code.
    pub fn check_at(&mut self, app: IntegrationApp, presented: &str, now: Instant) -> CodeCheck {
        let Some(issued) = self.codes.get_mut(&app) else {
            return CodeCheck::Wrong;
        };
        if now.saturating_duration_since(issued.issued_at) >= CODE_LIFETIME {
            self.codes.remove(&app);
            return CodeCheck::Expired;
        }
        if constant_time_eq(issued.code.as_bytes(), presented.trim().as_bytes()) {
            return CodeCheck::Valid;
        }
        issued.failed_attempts += 1;
        if issued.failed_attempts >= MAX_FAILED_ATTEMPTS {
            self.codes.remove(&app);
        }
        CodeCheck::Wrong
    }

    /// Codes are single-use: call this once setup has finished.
    pub fn consume(&mut self, app: IntegrationApp) {
        self.codes.remove(&app);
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

/// Runs the setup page on `0.0.0.0:{port}` only while `active` is `true`.
///
/// The listener is dropped as soon as `active` goes back to `false`, so the port is closed
/// whenever no setup screen is showing. Accepted forms are sent to `requests`.
pub fn spawn_qr_portal_server(
    port: u16,
    store: Arc<Mutex<AccountStore>>,
    pairing: SharedPairing,
    mut active: watch::Receiver<bool>,
    requests: mpsc::UnboundedSender<PortalRequest>,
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
                    tracing::info!("Phone setup page open on http://{bind_addr}");
                    l
                }
                Err(err) => {
                    tracing::warn!("Could not open the phone setup page on {bind_addr}: {err}");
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
                        let pairing = Arc::clone(&pairing);
                        let requests = requests.clone();
                        tokio::spawn(async move {
                            let served = tokio::time::timeout(
                                HUB_REPLY_TIMEOUT + Duration::from_secs(15),
                                handle_http_connection(stream, store, pairing, requests),
                            )
                            .await;
                            if let Ok(Err(err)) = served {
                                tracing::debug!("Phone setup request failed: {err:#}");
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
            tracing::info!("Phone setup page closed");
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
    pairing: SharedPairing,
    requests: mpsc::UnboundedSender<PortalRequest>,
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
    let check_code = |app: IntegrationApp, presented: &str| {
        pairing
            .lock()
            .expect("pairing registry poisoned")
            .check(app, presented)
    };
    let bulbs = || {
        store
            .lock()
            .expect("account store poisoned")
            .wiz_bulbs
            .clone()
    };
    let unknown = || {
        (
            "404 Not Found",
            render_message_html(tr("Unknown integration"), ""),
        )
    };

    let (status, html) = match (req.method.as_str(), segs.as_slice()) {
        ("GET", ["pair", slug]) => match IntegrationApp::from_slug(slug) {
            Some(app) => {
                let code = req.query.get("code").cloned().unwrap_or_default();
                match check_code(app, &code) {
                    CodeCheck::Valid => ("200 OK", render_form_html(app, &code, &bulbs(), None)),
                    other => ("403 Forbidden", render_code_problem_html(other)),
                }
            }
            None => unknown(),
        },
        ("POST", ["pair", slug, "submit"]) => match IntegrationApp::from_slug(slug) {
            Some(app) => {
                let fields = clean_form(parse_form_urlencoded(&req.body));
                let code = fields.get("code").cloned().unwrap_or_default();
                match check_code(app, &code) {
                    CodeCheck::Valid => {
                        match ask_hub(&requests, app, fields).await {
                            PortalReply::Done { heading, detail } => {
                                pairing
                                    .lock()
                                    .expect("pairing registry poisoned")
                                    .consume(app);
                                ("200 OK", render_done_html(&heading, &detail))
                            }
                            PortalReply::SpotifyLogin {
                                authorize_url,
                                error,
                            } => (
                                "200 OK",
                                render_spotify_login_html(&code, &authorize_url, error.as_deref()),
                            ),
                            // The code stays valid so the form can be corrected and sent again.
                            PortalReply::Failed { message } => (
                                "200 OK",
                                render_form_html(app, &code, &bulbs(), Some(&message)),
                            ),
                        }
                    }
                    other => ("403 Forbidden", render_code_problem_html(other)),
                }
            }
            None => unknown(),
        },
        _ => (
            "404 Not Found",
            render_message_html(
                tr("Homeview setup"),
                tr("Open Settings on your Homeview display and scan the code shown there."),
            ),
        ),
    };

    write_html_response(&mut stream, status, &html).await
}

/// Hands a form to the device hub and waits for its verdict.
async fn ask_hub(
    requests: &mpsc::UnboundedSender<PortalRequest>,
    app: IntegrationApp,
    fields: HashMap<String, String>,
) -> PortalReply {
    let (reply, verdict) = oneshot::channel();
    let unavailable = || PortalReply::Failed {
        message: tr("The display did not answer. Try again.").into(),
    };
    if requests.send(PortalRequest { app, fields, reply }).is_err() {
        return unavailable();
    }
    match tokio::time::timeout(HUB_REPLY_TIMEOUT, verdict).await {
        Ok(Ok(reply)) => reply,
        _ => unavailable(),
    }
}

/// Drops control characters and over-long values before anything else sees the form.
pub fn clean_form(form: HashMap<String, String>) -> HashMap<String, String> {
    form.into_iter()
        .map(|(key, value)| {
            let limit = if key == "redirect" {
                MAX_LONG_FIELD_CHARS
            } else {
                MAX_FIELD_CHARS
            };
            let cleaned: String = value
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(limit)
                .collect();
            (key, cleaned)
        })
        .collect()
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
button,.btn{display:block;margin-top:24px;width:100%;padding:16px;border:none;border-radius:14px;font-size:17px;font-weight:700;cursor:pointer;text-align:center;text-decoration:none;}
ol{margin:0;padding:12px 0 12px 22px;color:#e5e5ea;font-size:15px;line-height:1.5;}
ol li{margin-bottom:8px;}
code{background:#2c2c2e;border-radius:6px;padding:2px 6px;font-size:13px;word-break:break-all;}
a{color:#0a84ff;}
.err{margin:0 0 16px;padding:12px 16px;border-radius:12px;background:#3a1512;color:#ff9b94;font-size:15px;line-height:1.4;}
.foot{margin-top:16px;color:#8e8e93;font-size:13px;text-align:center;line-height:1.45;}
.center{text-align:center;padding-top:32px;}
.ok{width:64px;height:64px;border-radius:999px;background:#30d158;color:#051409;font-size:34px;font-weight:800;line-height:64px;margin:0 auto 18px;}
"#;

fn page(title: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"{lang}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{}</title>{icon}<style>{PAGE_STYLE}</style></head>\
         <body><div class=\"wrap\">{header}{body}</div></body></html>",
        html_escape(title),
        lang = html_escape(homeview_i18n::current().code),
        icon = homeview_system::brand::icon_link(),
        header = homeview_system::brand::page_header(),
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
            tr("This code has expired"),
            tr("Tap New QR Code on your Homeview display, then scan again."),
        ),
        _ => (
            tr("This code isn't valid"),
            tr("Scan the QR code currently shown on your Homeview display."),
        ),
    };
    render_message_html(heading, detail)
}

fn render_done_html(heading: &str, detail: &str) -> String {
    page(
        heading,
        &format!(
            "<div class=\"center\"><div class=\"ok\">✓</div><h1>{}</h1><p class=\"sub\">{}</p></div>",
            html_escape(heading),
            html_escape(detail)
        ),
    )
}

fn error_banner(error: Option<&str>) -> String {
    match error.filter(|e| !e.is_empty()) {
        Some(message) => format!("<div class=\"err\">{}</div>", html_escape(message)),
        None => String::new(),
    }
}

fn text_field(label: &str, name: &str, placeholder: &str, value: &str, max: usize) -> String {
    format!(
        "<div class=\"field\"><label>{}</label><input name=\"{name}\" placeholder=\"{}\" value=\"{}\" \
         maxlength=\"{max}\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\"></div>",
        html_escape(label),
        html_escape(placeholder),
        html_escape(value),
    )
}

/// The first page for each integration.
fn render_form_html(
    app: IntegrationApp,
    code: &str,
    wiz_bulbs: &[SavedWizBulb],
    error: Option<&str>,
) -> String {
    let (accent, on_accent) = match app {
        IntegrationApp::Spotify => ("#1ED760", "#08100A"),
        IntegrationApp::PhilipsHue => ("#FF9F0A", "#1A1200"),
        IntegrationApp::Wiz => ("#32ADE6", "#FFFFFF"),
        IntegrationApp::Sonos | IntegrationApp::Eufy => ("#0A84FF", "#FFFFFF"),
    };
    let form = |intro: &str, inner: &str, button: &str, foot: &str| {
        let title_text = trf!("Set Up {app}", app = app.title());
        page(
            &title_text,
            &format!(
                "<h1>{title}</h1><p class=\"sub\">{intro}</p>{error}\
                 <form method=\"POST\" action=\"/pair/{slug}/submit\">\
                 <input type=\"hidden\" name=\"code\" value=\"{code}\">{inner}\
                 <button type=\"submit\" style=\"background:{accent};color:{on_accent}\">{button}</button>\
                 </form><div class=\"foot\">{foot}</div>",
                title = html_escape(app.title()),
                intro = html_escape(intro),
                slug = app.slug(),
                code = html_escape(code),
                error = error_banner(error),
                button = html_escape(button),
            ),
        )
    };
    let address_form = |intro: &str, label: &str, placeholder: &str, foot: &str| {
        form(
            intro,
            &format!(
                "<div class=\"card\">{}</div>",
                text_field(label, "address", placeholder, "", MAX_FIELD_CHARS)
            ),
            tr("Connect"),
            foot,
        )
    };

    match app {
        IntegrationApp::Spotify => form(
            tr("Homeview signs in with your own Spotify developer app, so only you have access."),
            &format!(
                "<div class=\"group-label\">{prep_label}</div><div class=\"card\"><ol>\
                 <li>{step1}</li>\
                 <li>{step2}</li>\
                 <li>{step3}</li></ol></div>\
                 <div class=\"group-label\">{client_id_label}</div><div class=\"card\">{field}</div>",
                prep_label = html_escape(tr("One-time preparation")),
                step1 = trf!(
                    "Open {link} and create an app. Choose {web_api}.",
                    link = "<a href=\"https://developer.spotify.com/dashboard\" target=\"_blank\" rel=\"noopener\">developer.spotify.com/dashboard</a>",
                    web_api = "<b>Web API</b>",
                ),
                step2 = trf!(
                    "Add this Redirect URI exactly: {uri}",
                    uri = format!("<code>{SPOTIFY_REDIRECT_URI}</code>"),
                ),
                step3 = trf!(
                    "Copy the app's {client_id} and paste it below.",
                    client_id = format!("<b>{}</b>", html_escape(tr("Client ID"))),
                ),
                client_id_label = html_escape(tr("Client ID")),
                field = text_field(
                    tr("Spotify Client ID"),
                    "client_id",
                    tr("32 letters and digits"),
                    "",
                    MAX_FIELD_CHARS
                )
            ),
            tr("Continue"),
            &html_escape(tr(
                "Leave the box empty to reuse a client ID you entered before. \
                 Your Spotify password is typed only on Spotify's own page.",
            )),
        ),
        IntegrationApp::Sonos => address_form(
            tr("Type the IP address of the speaker this display should control."),
            tr("Speaker IP Address"),
            "192.168.1.60",
            &html_escape(tr(
                "You can find the address in the Sonos app under Settings, System, About My System.",
            )),
        ),
        IntegrationApp::PhilipsHue => address_form(
            tr("Type the IP address of your Hue Bridge. You will then be asked to press the round button on the bridge."),
            tr("Bridge IP Address"),
            "192.168.1.50",
            &html_escape(tr(
                "You can find the address in the Hue app under Settings, My Hue System, your bridge.",
            )),
        ),
        IntegrationApp::Eufy => address_form(
            tr("Type the address of the eufy-security-ws helper. If it runs on the display itself, keep the suggested address."),
            tr("Helper Address"),
            "ws://127.0.0.1:3000",
            &html_escape(tr(
                "The helper holds your Eufy sign-in. Homeview never sees your Eufy password.",
            )),
        ),
        IntegrationApp::Wiz => {
            if wiz_bulbs.is_empty() {
                return render_message_html(
                    tr("No lights yet"),
                    tr("Tap Find Lights on your Homeview display first, then scan the code again."),
                );
            }
            let rows: String = wiz_bulbs
                .iter()
                .map(|bulb| {
                    format!(
                        "<div class=\"group-label\">{}</div><div class=\"card\">{}{}</div>",
                        html_escape(&trf!("Light {ip}", ip = bulb.ip)),
                        text_field(
                            tr("Name"),
                            &format!("name_{}", html_escape(&bulb.mac)),
                            tr("Kitchen Island"),
                            &bulb.name,
                            MAX_FIELD_CHARS
                        ),
                        text_field(
                            tr("Room"),
                            &format!("room_{}", html_escape(&bulb.mac)),
                            tr("Kitchen"),
                            &bulb.room,
                            MAX_FIELD_CHARS
                        ),
                    )
                })
                .collect();
            form(
                tr("Give each light a name and a room so you can tell them apart on the display."),
                &rows,
                tr("Save"),
                &html_escape(tr(
                    "Not sure which light is which? Switch one on at the display and see which one lights up.",
                )),
            )
        }
    }
}

/// Spotify's second page: the sign-in link and the box for the address Spotify redirects to.
fn render_spotify_login_html(code: &str, authorize_url: &str, error: Option<&str>) -> String {
    let heading = tr("Sign In to Spotify");
    page(
        heading,
        &format!(
            "<h1>{heading}</h1><p class=\"sub\">{sub}</p>{error}\
             <div class=\"card\"><ol>\
             <li>{step1}</li>\
             <li>{step2}</li>\
             <li>{step3}</li></ol></div>\
             <a class=\"btn\" style=\"background:#1ED760;color:#08100A\" href=\"{url}\" target=\"_blank\" rel=\"noopener\">{open_btn}</a>\
             <form method=\"POST\" action=\"/pair/spotify/submit\">\
             <input type=\"hidden\" name=\"code\" value=\"{code}\">\
             <div class=\"group-label\">{dest_label}</div>\
             <div class=\"card\">{field}</div>\
             <button type=\"submit\" style=\"background:#0A84FF;color:#fff\">{finish_btn}</button></form>\
             <div class=\"foot\">{foot}</div>",
            heading = html_escape(heading),
            sub = html_escape(tr("Three short steps. Keep this page open.")),
            error = error_banner(error),
            step1 = html_escape(tr("Tap the green button and agree on Spotify's page.")),
            step2 = html_escape(tr(
                "Your phone then shows a page that cannot be opened. That is expected. \
                 Copy the whole address of that page from the address bar.",
            )),
            step3 = html_escape(tr(
                "Come back to this page, paste the address below and tap Finish.",
            )),
            url = html_escape(authorize_url),
            open_btn = html_escape(tr("Open Spotify Sign-In")),
            code = html_escape(code),
            dest_label = html_escape(tr("Address you were sent to")),
            field = text_field(
                tr("Pasted address"),
                "redirect",
                "http://127.0.0.1:8900/callback?code=…",
                "",
                MAX_LONG_FIELD_CHARS
            ),
            finish_btn = html_escape(tr("Finish")),
            foot = trf!(
                "The address starts with {prefix}.",
                prefix = format!("<code>{SPOTIFY_REDIRECT_URI}</code>"),
            ),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_run_issues_the_same_working_code_every_time() {
        let mut registry = PairingRegistry::default();
        let first = registry.issue_for_pictures(IntegrationApp::PhilipsHue);
        let second = registry.issue_for_pictures(IntegrationApp::PhilipsHue);
        assert_eq!(first, crate::pictures::PAIRING_CODE);
        assert_eq!(first, second);
        assert_eq!(
            registry.check(IntegrationApp::PhilipsHue, &first),
            CodeCheck::Valid
        );
    }

    struct RestoreEnglish;

    impl Drop for RestoreEnglish {
        fn drop(&mut self) {
            homeview_i18n::set_language("en");
        }
    }

    /// Writes every phone setup page in English and Dutch into `target/phone_pages`, for looking
    /// at in a browser: `cargo test -p homeview-core -- --ignored phone_pages_written_out`.
    #[test]
    #[ignore = "writes files for looking at"]
    fn phone_pages_written_out_for_looking_at() {
        let _restore = RestoreEnglish;
        let folder =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/phone_pages");
        std::fs::create_dir_all(&folder).unwrap();

        let bulbs = vec![SavedWizBulb {
            mac: "a8bb50d4a1b2".into(),
            ip: "192.168.1.77".into(),
            name: "Kitchen Island".into(),
            room: "Kitchen".into(),
            module_name: None,
        }];
        let authorize_url = "https://accounts.spotify.com/authorize?client_id=abc&state=xyz";

        for lang in ["en", "nl"] {
            assert!(homeview_i18n::set_language(lang), "unknown language {lang}");
            let pages: [(&str, String); 13] = [
                (
                    "spotify",
                    render_form_html(IntegrationApp::Spotify, "123456", &[], None),
                ),
                (
                    "spotify_login",
                    render_spotify_login_html("123456", authorize_url, None),
                ),
                (
                    "spotify_login_error",
                    render_spotify_login_html(
                        "123456",
                        authorize_url,
                        Some("That address has no code in it."),
                    ),
                ),
                (
                    "sonos",
                    render_form_html(IntegrationApp::Sonos, "123456", &[], None),
                ),
                (
                    "sonos_error",
                    render_form_html(
                        IntegrationApp::Sonos,
                        "123456",
                        &[],
                        Some("No speaker answered at that address."),
                    ),
                ),
                (
                    "hue",
                    render_form_html(IntegrationApp::PhilipsHue, "123456", &[], None),
                ),
                (
                    "eufy",
                    render_form_html(IntegrationApp::Eufy, "123456", &[], None),
                ),
                (
                    "wiz",
                    render_form_html(IntegrationApp::Wiz, "123456", &bulbs, None),
                ),
                (
                    "wiz_empty",
                    render_form_html(IntegrationApp::Wiz, "123456", &[], None),
                ),
                ("expired", render_code_problem_html(CodeCheck::Expired)),
                ("invalid", render_code_problem_html(CodeCheck::Wrong)),
                (
                    "done",
                    render_done_html(
                        tr("Demo"),
                        &trf!(
                            "{app} is shown as connected with sample data.",
                            app = IntegrationApp::Sonos.title()
                        ),
                    ),
                ),
                (
                    "not_found",
                    render_message_html(
                        tr("Homeview setup"),
                        tr("Open Settings on your Homeview display and scan the code shown there."),
                    ),
                ),
            ];
            for (name, html) in pages {
                std::fs::write(folder.join(format!("{name}_{lang}.html")), html).unwrap();
            }
        }
    }
}
