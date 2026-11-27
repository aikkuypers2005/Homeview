//! The page a phone opens to give the display its Wi-Fi network.
//!
//! It is served only while the "Set Up from Your Phone" card is on the display, and every
//! request must carry the six-digit code that is in the QR code on that card. Five wrong
//! codes and the page closes until the card is opened again.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use homeview_i18n::{tr, tr_as};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::wifi::{Network, Secret};

/// The port the page is served on.
pub const PORT: u16 = 8901;
/// Wrong codes allowed before the page closes.
const WRONG_CODES_ALLOWED: u32 = 5;
/// The most a request may send; a form is far smaller.
const LARGEST_REQUEST: usize = 16 * 1024;

/// What the page knows.
#[derive(Debug, Clone, Default)]
pub struct Page {
    pub code: String,
    pub networks: Vec<Network>,
    /// Why the last attempt failed, to show above the form.
    pub problem: Option<String>,
    wrong_codes: u32,
}

impl Page {
    pub fn new(code: String, networks: Vec<Network>) -> Self {
        Self {
            code,
            networks,
            problem: None,
            wrong_codes: 0,
        }
    }

    /// Too many wrong codes have been tried.
    pub fn locked(&self) -> bool {
        self.wrong_codes >= WRONG_CODES_ALLOWED
    }
}

/// A network to join, as asked for from the phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRequest {
    pub name: String,
    pub password: Option<Secret>,
    /// The name was typed rather than picked, so the network may be hidden.
    pub hidden: bool,
}

/// A request, reduced to what the page looks at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub path: String,
    /// What came after the question mark, and what a form sent, together.
    pub fields: HashMap<String, String>,
}

/// Turns `%20`-style text from an address or a form back into what was typed.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |index: usize| {
            bytes
                .get(index)
                .and_then(|byte| (*byte as char).to_digit(16))
        };
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                decoded.push((high * 16 + low) as u8);
                at += 2;
            }
            (b'+', _, _) => decoded.push(b' '),
            (byte, _, _) => decoded.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&decoded).to_string()
}

fn fields_of(text: &str) -> impl Iterator<Item = (String, String)> + '_ {
    text.split('&').filter_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        Some((decode(name), decode(value)))
    })
}

/// Reads a whole HTTP request as received.
pub fn parse_request(raw: &str) -> Request {
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw, ""));
    let mut first_line = head.lines().next().unwrap_or_default().split_whitespace();
    let method = first_line.next().unwrap_or_default().to_string();
    let target = first_line.next().unwrap_or("/");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    Request {
        method,
        path: path.to_string(),
        fields: fields_of(query).chain(fields_of(body.trim())).collect(),
    }
}

/// Makes text safe to put inside the page.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

const STYLE: &str = "body{margin:0;font:17px -apple-system,system-ui,sans-serif;background:#000;color:#fff}\
.wrap{max-width:460px;margin:0 auto;padding:28px 20px 48px}h1{font-size:28px;margin:8px 0 6px}\
p{color:#98989f;margin:0 0 22px;line-height:1.4}.group{background:#1c1c1e;border-radius:14px;margin:0 0 22px;overflow:hidden}\
label.net{display:flex;align-items:center;gap:12px;padding:14px 16px;border-bottom:1px solid #2c2c2e}\
label.net:last-child{border-bottom:0}label.net span{flex:1}small{color:#98989f}\
input[type=text],input[type=password]{width:100%;box-sizing:border-box;padding:14px 16px;font-size:17px;border:0;background:#1c1c1e;color:#fff;border-radius:14px;margin:0 0 14px}\
button{width:100%;padding:15px;font-size:17px;font-weight:600;border:0;border-radius:14px;background:#0a84ff;color:#fff}\
.problem{background:#3a1512;color:#ff9f95;padding:14px 16px;border-radius:14px;margin:0 0 22px}";

fn page(title: &str, body: &str) -> String {
    let lang = escape(homeview_i18n::current().code);
    let title = escape(title);
    format!(
        "<!doctype html><html lang=\"{lang}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{title}</title>{icon}<style>{STYLE}</style></head>\
         <body><div class=\"wrap\">{header}{body}</div></body></html>",
        icon = crate::brand::icon_link(),
        header = crate::brand::page_header(),
    )
}

fn form(page_state: &Page) -> String {
    let mut networks = String::new();
    for (index, network) in page_state.networks.iter().enumerate() {
        let name = escape(&network.name);
        let checked = if index == 0 { " checked" } else { "" };
        let lock = escape(if network.secured {
            tr("Password needed")
        } else {
            tr_as("wifi", "Open")
        });
        networks.push_str(&format!(
            "<label class=\"net\"><input type=\"radio\" name=\"network\" value=\"{name}\"{checked}>\
             <span>{name}</span><small>{lock}</small></label>"
        ));
    }
    let problem = page_state
        .problem
        .as_ref()
        .map(|problem| format!("<div class=\"problem\">{}</div>", escape(problem)))
        .unwrap_or_default();
    let title = tr("Wi-Fi for Homeview");
    let heading = escape(title);
    let intro = escape(tr(
        "Choose the network the display should use and type its password.",
    ));
    let other_placeholder = escape(tr("Or type a network name"));
    let password_placeholder = escape(tr("Password"));
    let join_label = escape(tr("Join"));
    page(
        title,
        &format!(
            "<h1>{heading}</h1><p>{intro}</p>\
             {problem}<form method=\"post\" action=\"/join\"><input type=\"hidden\" name=\"code\" value=\"{code}\">\
             <div class=\"group\">{networks}</div>\
             <input type=\"text\" name=\"other\" placeholder=\"{other_placeholder}\" autocapitalize=\"off\" autocorrect=\"off\">\
             <input type=\"password\" name=\"password\" placeholder=\"{password_placeholder}\" autocapitalize=\"off\" autocorrect=\"off\">\
             <button type=\"submit\">{join_label}</button></form>",
            code = escape(&page_state.code),
        ),
    )
}

fn message(title: &str, text: &str) -> String {
    page(
        title,
        &format!("<h1>{}</h1><p>{}</p>", escape(title), escape(text)),
    )
}

/// Answers one request: the status code, the page, and the network to join if the request
/// asked for one.
pub fn respond(page_state: &mut Page, request: &Request) -> (u16, String, Option<JoinRequest>) {
    if page_state.locked() {
        return (
            403,
            message(
                tr("Page Closed"),
                tr("Too many wrong codes. Open the card on the display again for a new code."),
            ),
            None,
        );
    }
    if request.fields.get("code").map(String::as_str) != Some(page_state.code.as_str()) {
        page_state.wrong_codes += 1;
        return (
            403,
            message(
                tr("Scan the Code Again"),
                tr("This page needs the code from the display. Scan the QR code on the display."),
            ),
            None,
        );
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/") => (200, form(page_state), None),
        ("POST", "/join") => {
            let field = |name: &str| {
                request
                    .fields
                    .get(name)
                    .map(|value| value.trim())
                    .unwrap_or_default()
            };
            let typed = field("other");
            let name = if typed.is_empty() {
                field("network")
            } else {
                typed
            };
            if name.is_empty() {
                page_state.problem = Some(tr("Choose a network or type its name.").to_string());
                return (200, form(page_state), None);
            }
            // A password is sent exactly as typed, spaces included.
            let password = request
                .fields
                .get("password")
                .filter(|password| !password.is_empty())
                .map(|password| Secret::new(password.clone()));
            page_state.problem = None;
            (
                200,
                message(
                    tr("Joining…"),
                    tr("Look at the display. If it could not join, the display says why and you can scan again."),
                ),
                Some(JoinRequest {
                    name: name.to_string(),
                    password,
                    hidden: !typed.is_empty(),
                }),
            )
        }
        _ => (
            404,
            message(tr("Not Found"), tr("There is nothing at this address.")),
            None,
        ),
    }
}

/// Serves the page until the returned handle is dropped. `join` is called with each network
/// a phone asks for.
pub async fn serve(
    page_state: Arc<Mutex<Page>>,
    port: u16,
    join: impl Fn(JoinRequest) + Send + Sync + 'static,
) -> std::io::Result<ServingPage> {
    let listener = TcpListener::bind(("0.0.0.0", port)).await?;
    let port = listener.local_addr()?.port();
    let join = Arc::new(join);
    let task = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let page_state = Arc::clone(&page_state);
            let join = Arc::clone(&join);
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut buffer = [0_u8; 2048];
                // Read the head, then as much body as it says there is.
                loop {
                    match socket.read(&mut buffer).await {
                        Ok(0) | Err(_) => break,
                        Ok(read) => raw.extend_from_slice(&buffer[..read]),
                    }
                    let text = String::from_utf8_lossy(&raw);
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let wanted = head
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())?
                            })
                            .unwrap_or(0);
                        if body.len() >= wanted {
                            break;
                        }
                    }
                    if raw.len() > LARGEST_REQUEST {
                        return;
                    }
                }
                let request = parse_request(&String::from_utf8_lossy(&raw));
                let (status, body, wanted) = match page_state.lock() {
                    Ok(mut page_state) => respond(&mut page_state, &request),
                    Err(_) => return,
                };
                let reason = match status {
                    200 => "OK",
                    403 => "Forbidden",
                    _ => "Not Found",
                };
                let head = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\n\
                     Content-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(body.as_bytes()).await;
                let _ = socket.shutdown().await;
                if let Some(wanted) = wanted {
                    join(wanted);
                }
            });
        }
    });
    Ok(ServingPage { port, task })
}

/// The page while it is being served. Dropping this closes it.
#[derive(Debug)]
pub struct ServingPage {
    pub port: u16,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for ServingPage {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn networks() -> Vec<Network> {
        vec![
            Network {
                name: "Kuypers Home".into(),
                signal: 80,
                secured: true,
                in_use: false,
            },
            Network {
                name: "Cafe <Free> & \"Easy\"".into(),
                signal: 30,
                secured: false,
                in_use: false,
            },
        ]
    }

    fn request(method: &str, target: &str, body: &str) -> Request {
        parse_request(&format!(
            "{method} {target} HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
    }

    /// Writes the page as a phone gets it into `target/phone_pages`, for looking at in a
    /// browser: `cargo test -p homeview-system -- --ignored written_out`.
    #[test]
    #[ignore = "writes files for looking at"]
    fn the_page_written_out_for_looking_at() {
        struct ResetLang;
        impl Drop for ResetLang {
            fn drop(&mut self) {
                homeview_i18n::set_language("en");
            }
        }
        let _reset = ResetLang;

        let folder =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/phone_pages");
        std::fs::create_dir_all(&folder).unwrap();

        let write_pages = |suffix: &str| {
            let mut page_state = Page::new("123456".into(), networks());
            let (_, form, _) = respond(&mut page_state, &request("GET", "/?code=123456", ""));
            std::fs::write(folder.join(format!("wifi{suffix}.html")), form).unwrap();
            page_state.problem = Some(crate::wifi::WifiError::WrongPassword.to_string());
            let (_, again, _) = respond(&mut page_state, &request("GET", "/?code=123456", ""));
            std::fs::write(folder.join(format!("wifi_problem{suffix}.html")), again).unwrap();
            let (_, joining, _) = respond(
                &mut page_state,
                &request(
                    "POST",
                    "/join",
                    "code=123456&network=Kuypers+Home&other=&password=sample-password",
                ),
            );
            std::fs::write(folder.join(format!("wifi_joining{suffix}.html")), joining).unwrap();
        };

        homeview_i18n::set_language("en");
        write_pages("");
        assert!(homeview_i18n::set_language("nl"));
        write_pages("_nl");
    }

    #[test]
    fn requests_are_read_and_typed_text_is_decoded() {
        let request = request(
            "POST",
            "/join?code=123456",
            "network=Kuypers+Home&password=p%40ss+w%C3%B6rd%26more&other=",
        );
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/join");
        assert_eq!(request.fields["code"], "123456");
        assert_eq!(request.fields["network"], "Kuypers Home");
        assert_eq!(request.fields["password"], "p@ss w\u{f6}rd&more");
        assert_eq!(decode("100%"), "100%", "a stray percent sign is kept");
    }

    #[test]
    fn the_form_needs_the_code_and_lists_the_networks_safely() {
        let mut page_state = Page::new("123456".into(), networks());
        let (status, body, join) = respond(&mut page_state, &request("GET", "/?code=123456", ""));
        assert_eq!((status, join), (200, None));
        assert!(body.contains("Kuypers Home") && body.contains("Password needed"));
        // A network's name cannot break out of the page.
        assert!(body.contains("Cafe &lt;Free&gt; &amp; &quot;Easy&quot;"));
        assert!(!body.contains("<Free>"));

        let (status, body, _) = respond(&mut page_state, &request("GET", "/", ""));
        assert_eq!(status, 403);
        assert!(
            !body.contains("Kuypers Home"),
            "nothing is shown without the code"
        );
    }

    #[test]
    fn joining_passes_on_what_was_picked_or_typed() {
        let mut page_state = Page::new("123456".into(), networks());
        let (status, body, join) = respond(
            &mut page_state,
            &request(
                "POST",
                "/join",
                "code=123456&network=Kuypers+Home&other=&password=+spaces+kept+",
            ),
        );
        assert_eq!(status, 200);
        assert!(body.contains("Look at the display"));
        assert_eq!(
            join,
            Some(JoinRequest {
                name: "Kuypers Home".into(),
                password: Some(Secret::new(" spaces kept ")),
                hidden: false,
            })
        );
        assert!(
            !body.contains("spaces kept"),
            "the password is never sent back"
        );

        // A typed name wins over the picked one, and may be a hidden network. No password:
        // an open network.
        let (_, _, join) = respond(
            &mut page_state,
            &request(
                "POST",
                "/join",
                "code=123456&network=Kuypers+Home&other=Attic&password=",
            ),
        );
        assert_eq!(
            join,
            Some(JoinRequest {
                name: "Attic".into(),
                password: None,
                hidden: true,
            })
        );

        // Nothing picked and nothing typed: the form again, with the reason.
        let mut empty = Page::new("123456".into(), Vec::new());
        let (status, body, join) = respond(
            &mut empty,
            &request("POST", "/join", "code=123456&other=&password=x"),
        );
        assert_eq!((status, join), (200, None));
        assert!(body.contains("Choose a network"));
    }

    #[test]
    fn five_wrong_codes_close_the_page_even_for_the_right_one() {
        let mut page_state = Page::new("123456".into(), networks());
        for attempt in 0..5 {
            let (status, _, _) = respond(
                &mut page_state,
                &request("GET", &format!("/?code=00000{attempt}"), ""),
            );
            assert_eq!(status, 403);
        }
        assert!(page_state.locked());
        let (status, body, join) = respond(
            &mut page_state,
            &request(
                "POST",
                "/join",
                "code=123456&network=Kuypers+Home&password=whatever1",
            ),
        );
        assert_eq!((status, join), (403, None));
        assert!(body.contains("Too many wrong codes"));
    }

    #[tokio::test]
    async fn the_page_is_served_and_closes_when_let_go() {
        let page_state = Arc::new(Mutex::new(Page::new("654321".into(), networks())));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&asked);
        let serving = serve(Arc::clone(&page_state), 0, move |join| {
            sink.lock().unwrap().push(join)
        })
        .await
        .unwrap();
        let address = format!("http://127.0.0.1:{}", serving.port);
        let http = reqwest::Client::new();

        let form = http
            .get(format!("{address}/?code=654321"))
            .send()
            .await
            .unwrap();
        assert_eq!(form.status(), 200);
        assert!(form.text().await.unwrap().contains("Wi-Fi for Homeview"));

        let joined = http
            .post(format!("{address}/join"))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body("code=654321&network=Kuypers+Home&other=&password=sample-password")
            .send()
            .await
            .unwrap();
        assert_eq!(joined.status(), 200);
        assert_eq!(asked.lock().unwrap()[0].name, "Kuypers Home");

        assert_eq!(http.get(&address).send().await.unwrap().status(), 403);

        drop(serving);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(http
            .get(format!("{address}/?code=654321"))
            .send()
            .await
            .is_err());
    }
}
