//! Spotify Web API client using the Authorization Code flow with PKCE (no client secret).

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use homeview_core::models::{SpotifyPlaylist, SpotifyTrack};
use homeview_i18n::{tr, trf};
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE, RETRY_AFTER};
use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// The permissions the panel asks for when the owner logs in.
pub const SPOTIFY_SCOPES: &str = "user-read-playback-state user-modify-playback-state user-read-currently-playing playlist-read-private playlist-read-collaborative user-library-read user-read-recently-played user-read-private";

const HTTP_TIMEOUT: Duration = Duration::from_secs(6);
const REFRESH_MARGIN_SECS: u64 = 60;
const DEFAULT_TOKEN_LIFETIME_SECS: u64 = 3600;
const MAX_PAGE: u32 = 50;
/// Spotify's documentation gives 10 as the largest search page for apps in development mode.
const MAX_SEARCH_RESULTS: u32 = 10;
const PREFERRED_COVER_WIDTH: u64 = 300;

/// Everything except RFC 3986 unreserved characters gets percent-encoded.
const ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

fn encode(text: &str) -> String {
    utf8_percent_encode(text, ENCODE_SET).to_string()
}

fn form_body(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(name, value)| format!("{}={}", encode(name), encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

fn random_url_safe(byte_count: usize) -> String {
    let mut bytes = vec![0u8; byte_count];
    // Login secrets must never fall back to predictable values, so a broken system RNG stops here.
    getrandom::getrandom(&mut bytes).expect("the operating system's random generator failed");
    URL_SAFE_NO_PAD.encode(bytes)
}

fn challenge_for(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// The secret and its hash that tie a login request to the later code exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PkcePair {
    pub verifier: String,
    pub challenge: String,
}

/// A fresh PKCE pair: a 64-character random verifier and its S256 challenge.
pub fn new_pkce_pair() -> PkcePair {
    let verifier = random_url_safe(48);
    let challenge = challenge_for(&verifier);
    PkcePair {
        verifier,
        challenge,
    }
}

/// A random value (22 URL-safe characters) used to check that a redirect belongs to our login request.
pub fn random_state() -> String {
    random_url_safe(16)
}

/// The address the owner opens on a phone to log in and grant access.
pub fn authorize_url(client_id: &str, redirect_uri: &str, challenge: &str, state: &str) -> String {
    let query = form_body(&[
        ("response_type", "code"),
        ("client_id", client_id),
        ("redirect_uri", redirect_uri),
        ("code_challenge_method", "S256"),
        ("code_challenge", challenge),
        ("state", state),
        ("scope", SPOTIFY_SCOPES),
    ]);
    format!("{}/authorize?{query}", SpotifyEndpoints::default().accounts)
}

/// Pulls `code` out of the address the phone was redirected to. Errors if `state` does not match,
/// if Spotify returned `error=...`, or if there is no code. Accepts a full URL or just the query string.
pub fn code_from_redirect(pasted: &str, expected_state: &str) -> anyhow::Result<String> {
    let without_fragment = pasted.trim().split('#').next().unwrap_or_default();
    let query = match without_fragment.split_once('?') {
        Some((_, query)) => query,
        None => without_fragment,
    };

    let mut code = None;
    let mut state = None;
    let mut error = None;
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = percent_decode_str(&value.replace('+', " "))
            .decode_utf8_lossy()
            .to_string();
        match name {
            "code" => code = Some(value),
            "state" => state = Some(value),
            "error" => error = Some(value),
            _ => {}
        }
    }

    if let Some(error) = error {
        if error == "access_denied" {
            bail!(
                "{}",
                tr("Spotify login was cancelled or access was refused (access_denied)")
            );
        }
        bail!("{}", trf!("Spotify login failed: {error}", error = error));
    }
    if state.as_deref() != Some(expected_state) {
        bail!(
            "{}",
            tr("this address does not belong to the current login attempt (state mismatch); start the login again")
        );
    }
    match code {
        Some(code) if !code.is_empty() => Ok(code),
        _ => bail!(
            "{}",
            tr("the pasted address has no login code in it; paste the full address the phone was sent to")
        ),
    }
}

/// The login tokens. Save them whenever they change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpotifyTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at_unix: u64,
}

/// Base addresses of Spotify's login and API servers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotifyEndpoints {
    pub accounts: String,
    pub api: String,
}

impl Default for SpotifyEndpoints {
    fn default() -> Self {
        Self {
            accounts: "https://accounts.spotify.com".to_string(),
            api: "https://api.spotify.com".to_string(),
        }
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

impl TokenResponse {
    fn expires_at_unix(&self) -> u64 {
        now_unix().saturating_add(self.expires_in.unwrap_or(DEFAULT_TOKEN_LIFETIME_SECS))
    }
}

/// Turns an error reply into one readable sentence, e.g.
/// "Spotify: Player command failed: No active device found (404)".
fn error_message(status: u16, retry_after: Option<&str>, body: &str) -> String {
    let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let error = &parsed["error"];
    // The Web API nests details in an object; the login server uses flat OAuth fields.
    let (message, reason) = match error {
        Value::Object(_) => (
            error["message"].as_str().unwrap_or_default(),
            error["reason"].as_str().unwrap_or_default(),
        ),
        Value::String(code) => (
            parsed["error_description"].as_str().unwrap_or(code),
            code.as_str(),
        ),
        _ => ("", ""),
    };

    if status == 429 {
        return match retry_after.and_then(|value| value.trim().parse::<u64>().ok()) {
            Some(seconds) => trf!(
                "Spotify: too many requests, try again in {seconds} s (429)",
                seconds = seconds
            ),
            None => tr("Spotify: too many requests, try again later (429)").to_string(),
        };
    }
    if status == 403 && reason == "PREMIUM_REQUIRED" {
        return tr("Spotify: this needs a Spotify Premium account (403)").to_string();
    }
    if message.is_empty() {
        trf!("Spotify: the request failed ({status})", status = status)
    } else {
        trf!(
            "Spotify: {message} ({status})",
            message = message,
            status = status
        )
    }
}

async fn request_tokens(
    http: &reqwest::Client,
    endpoints: &SpotifyEndpoints,
    fields: &[(&str, &str)],
) -> anyhow::Result<TokenResponse> {
    let response = http
        .post(format!("{}/api/token", endpoints.accounts))
        .timeout(HTTP_TIMEOUT)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(form_body(fields))
        .send()
        .await
        .context(tr("could not reach Spotify's login server"))?;
    let status = response.status();
    let retry_after = header_text(&response, RETRY_AFTER);
    let body = response.text().await.context(tr(
        "the reply from Spotify's login server could not be read",
    ))?;
    if !status.is_success() {
        bail!(error_message(
            status.as_u16(),
            retry_after.as_deref(),
            &body
        ));
    }
    serde_json::from_str(&body).context(tr("Spotify's login server sent a reply without tokens"))
}

fn header_text(response: &reqwest::Response, name: reqwest::header::HeaderName) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

/// Trades the login code from the redirect for tokens.
pub async fn exchange_code(
    endpoints: &SpotifyEndpoints,
    client_id: &str,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
) -> anyhow::Result<SpotifyTokens> {
    let response = request_tokens(
        &reqwest::Client::new(),
        endpoints,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("client_id", client_id),
            ("code_verifier", verifier),
        ],
    )
    .await
    .context(tr("Spotify login could not be completed"))?;
    let expires_at_unix = response.expires_at_unix();
    let refresh_token = response
        .refresh_token
        .filter(|token| !token.is_empty())
        .context(tr(
            "Spotify did not return a refresh token, so the login cannot be kept",
        ))?;
    Ok(SpotifyTokens {
        access_token: response.access_token,
        refresh_token,
        expires_at_unix,
    })
}

/// The logged-in account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotifyProfile {
    pub id: String,
    pub display_name: String,
    /// The subscription level, e.g. "premium" or "free". Empty when Spotify does not say.
    pub product: String,
}

/// A device that Spotify can play on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotifyConnectDevice {
    /// Empty when Spotify gives no id, which it does for devices that cannot be controlled.
    pub id: String,
    pub name: String,
    /// Spotify's device type, e.g. "Speaker" or "Smartphone".
    pub kind: String,
    pub is_active: bool,
    pub volume_percent: Option<u8>,
}

/// What the account is playing right now.
#[derive(Debug, Clone)]
pub struct SpotifyPlayback {
    pub is_playing: bool,
    pub device: Option<SpotifyConnectDevice>,
    pub track: Option<SpotifyTrack>,
    pub progress_secs: u32,
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

/// A stable colour for an item, derived from its id (FNV-1a hash mapped to a hue).
fn accent_for(id: &str) -> [u8; 3] {
    let hash = id.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    let hue = (hash % 360) as f32;
    let (saturation, value) = (0.55_f32, 0.85_f32);
    let chroma = value * saturation;
    let x = chroma * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
    let (r, g, b) = match (hue / 60.0) as u32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let lift = value - chroma;
    [r, g, b].map(|channel| ((channel + lift) * 255.0).round() as u8)
}

/// The first image, or with a target width the one closest to it.
fn pick_image(images: &Value, target_width: Option<u64>) -> Option<String> {
    let mut candidates = images
        .as_array()?
        .iter()
        .filter_map(|image| Some((image["url"].as_str()?, image["width"].as_u64())));
    let chosen = match target_width {
        None => candidates.next(),
        Some(target) => candidates
            .min_by_key(|(_, width)| width.map_or(u64::MAX, |width| width.abs_diff(target))),
    };
    chosen.map(|(url, _)| url.to_string())
}

fn map_playlist(value: &Value) -> Option<SpotifyPlaylist> {
    let id = text(value, "id");
    if !value.is_object() || id.is_empty() {
        return None;
    }
    let owner = text(&value["owner"], "display_name");
    let subtitle = if owner.is_empty() {
        text(value, "description")
    } else {
        owner
    };
    // Older replies call the track summary "tracks"; newer ones call it "items".
    let track_count = value["tracks"]["total"]
        .as_u64()
        .or_else(|| value["items"]["total"].as_u64())
        .unwrap_or(0);
    Some(SpotifyPlaylist {
        accent_rgb: accent_for(&id),
        name: text(value, "name"),
        subtitle,
        track_count: u32::try_from(track_count).unwrap_or(u32::MAX),
        uri: text(value, "uri"),
        image_url: pick_image(&value["images"], None),
        art: None,
        id,
    })
}

fn map_track(value: &Value) -> Option<SpotifyTrack> {
    if !value.is_object() {
        return None;
    }
    let id = text(value, "id");
    let uri = text(value, "uri");
    // Local files have no id but can still be shown; an entry with neither is unusable.
    if id.is_empty() && uri.is_empty() {
        return None;
    }
    let artist = value["artists"]
        .as_array()
        .map(|artists| {
            artists
                .iter()
                .filter_map(|artist| artist["name"].as_str())
                .filter(|name| !name.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let duration_secs = value["duration_ms"].as_u64().unwrap_or(0) / 1000;
    Some(SpotifyTrack {
        accent_rgb: accent_for(if id.is_empty() { &uri } else { &id }),
        title: text(value, "name"),
        artist,
        album: text(&value["album"], "name"),
        duration_secs: u32::try_from(duration_secs).unwrap_or(u32::MAX),
        image_url: pick_image(&value["album"]["images"], Some(PREFERRED_COVER_WIDTH)),
        art: None,
        id,
        uri,
    })
}

fn map_device(value: &Value) -> Option<SpotifyConnectDevice> {
    if !value.is_object() {
        return None;
    }
    Some(SpotifyConnectDevice {
        id: text(value, "id"),
        name: text(value, "name"),
        kind: text(value, "type"),
        is_active: value["is_active"].as_bool().unwrap_or(false),
        volume_percent: value["volume_percent"]
            .as_u64()
            .map(|volume| volume.min(100) as u8),
    })
}

fn list<T>(items: &Value, map: impl Fn(&Value) -> Option<T>) -> Vec<T> {
    items
        .as_array()
        .map(|items| items.iter().filter_map(map).collect())
        .unwrap_or_default()
}

/// Calls the Spotify Web API for one account and keeps its access token fresh.
pub struct SpotifyClient {
    client_id: String,
    endpoints: SpotifyEndpoints,
    http: reqwest::Client,
    tokens: Mutex<SpotifyTokens>,
    /// Held while refreshing: refresh tokens can be single-use, so two refreshes must never race.
    refresh_lock: tokio::sync::Mutex<()>,
}

impl SpotifyClient {
    /// A client for the real Spotify servers.
    pub fn new(client_id: impl Into<String>, tokens: SpotifyTokens) -> Self {
        Self::with_endpoints(client_id, tokens, SpotifyEndpoints::default())
    }

    /// A client for other servers, used by tests.
    pub fn with_endpoints(
        client_id: impl Into<String>,
        tokens: SpotifyTokens,
        endpoints: SpotifyEndpoints,
    ) -> Self {
        Self {
            client_id: client_id.into(),
            endpoints,
            http: reqwest::Client::new(),
            tokens: Mutex::new(tokens),
            refresh_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// The tokens as they are now. They change when the access token is refreshed, so the caller saves them again.
    pub fn tokens(&self) -> SpotifyTokens {
        self.tokens
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Replaces `stale_access_token` with a new one, unless another call already did.
    async fn refresh(&self, stale_access_token: &str) -> anyhow::Result<String> {
        let _refreshing = self.refresh_lock.lock().await;
        let current = self.tokens();
        if current.access_token != stale_access_token {
            return Ok(current.access_token);
        }
        if current.refresh_token.is_empty() {
            bail!("{}", tr("Spotify: the login has expired; log in again"));
        }
        let response = request_tokens(
            &self.http,
            &self.endpoints,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &current.refresh_token),
                ("client_id", &self.client_id),
            ],
        )
        .await
        .context(tr(
            "Spotify: the login could not be renewed; you may need to log in again",
        ))?;
        let renewed = SpotifyTokens {
            expires_at_unix: response.expires_at_unix(),
            access_token: response.access_token,
            refresh_token: response
                .refresh_token
                .filter(|token| !token.is_empty())
                .unwrap_or(current.refresh_token),
        };
        let access_token = renewed.access_token.clone();
        *self
            .tokens
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = renewed;
        Ok(access_token)
    }

    async fn usable_access_token(&self) -> anyhow::Result<String> {
        let current = self.tokens();
        if now_unix().saturating_add(REFRESH_MARGIN_SECS) >= current.expires_at_unix {
            self.refresh(&current.access_token).await
        } else {
            Ok(current.access_token)
        }
    }

    async fn send_once(
        &self,
        method: &Method,
        path_and_query: &str,
        body: Option<&Value>,
        access_token: &str,
    ) -> anyhow::Result<reqwest::Response> {
        let request = self
            .http
            .request(
                method.clone(),
                format!("{}{path_and_query}", self.endpoints.api),
            )
            .timeout(HTTP_TIMEOUT)
            .bearer_auth(access_token);
        let request = match body {
            Some(body) => request.json(body),
            // Commands without a body still need a length, or the server may answer 411.
            None if *method != Method::GET => request.header(CONTENT_LENGTH, "0"),
            None => request,
        };
        request
            .send()
            .await
            .map_err(|error| anyhow!(error.without_url()).context(tr("could not reach Spotify")))
    }

    /// Sends a request, refreshing the token first when it is about to expire and once more on a 401.
    async fn call(
        &self,
        method: Method,
        path_and_query: &str,
        body: Option<&Value>,
    ) -> anyhow::Result<(StatusCode, String)> {
        let mut access_token = self.usable_access_token().await?;
        let mut response = self
            .send_once(&method, path_and_query, body, &access_token)
            .await?;
        if response.status() == StatusCode::UNAUTHORIZED {
            access_token = self.refresh(&access_token).await?;
            response = self
                .send_once(&method, path_and_query, body, &access_token)
                .await?;
        }
        let status = response.status();
        let retry_after = header_text(&response, RETRY_AFTER);
        let text = response
            .text()
            .await
            .context(tr("the reply from Spotify could not be read"))?;
        if !status.is_success() {
            bail!(error_message(
                status.as_u16(),
                retry_after.as_deref(),
                &text
            ));
        }
        Ok((status, text))
    }

    /// A GET that returns JSON. `None` when Spotify answers with no content.
    async fn get_json(&self, path_and_query: &str) -> anyhow::Result<Option<Value>> {
        let (status, text) = self.call(Method::GET, path_and_query, None).await?;
        if status == StatusCode::NO_CONTENT || text.trim().is_empty() {
            return Ok(None);
        }
        serde_json::from_str(&text)
            .map(Some)
            .context(tr("Spotify sent a reply that could not be understood"))
    }

    async fn command(
        &self,
        method: Method,
        path_and_query: &str,
        body: Option<&Value>,
    ) -> anyhow::Result<()> {
        self.call(method, path_and_query, body).await.map(|_| ())
    }

    /// The logged-in account and its subscription level.
    pub async fn profile(&self) -> anyhow::Result<SpotifyProfile> {
        let me = self.get_json("/v1/me").await?.unwrap_or(Value::Null);
        let id = text(&me, "id");
        let display_name = match text(&me, "display_name") {
            name if name.is_empty() => id.clone(),
            name => name,
        };
        Ok(SpotifyProfile {
            id,
            display_name,
            product: text(&me, "product"),
        })
    }

    /// The account's playlists (at most 50).
    pub async fn playlists(&self, limit: u32) -> anyhow::Result<Vec<SpotifyPlaylist>> {
        let limit = limit.clamp(1, MAX_PAGE);
        let page = self
            .get_json(&format!("/v1/me/playlists?limit={limit}"))
            .await?
            .unwrap_or(Value::Null);
        Ok(list(&page["items"], map_playlist))
    }

    /// Recently played tracks (at most 50 plays), newest first, each track once.
    pub async fn recent_tracks(&self, limit: u32) -> anyhow::Result<Vec<SpotifyTrack>> {
        let limit = limit.clamp(1, MAX_PAGE);
        let page = self
            .get_json(&format!("/v1/me/player/recently-played?limit={limit}"))
            .await?
            .unwrap_or(Value::Null);
        let mut seen = HashSet::new();
        let mut tracks = list(&page["items"], |play| map_track(&play["track"]));
        tracks.retain(|track| seen.insert(track.uri.clone()));
        Ok(tracks)
    }

    /// Searches the catalogue for tracks (at most 10 results).
    pub async fn search_tracks(
        &self,
        query: &str,
        limit: u32,
    ) -> anyhow::Result<Vec<SpotifyTrack>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let limit = limit.clamp(1, MAX_SEARCH_RESULTS);
        let found = self
            .get_json(&format!(
                "/v1/search?q={}&type=track&limit={limit}",
                encode(query)
            ))
            .await?
            .unwrap_or(Value::Null);
        Ok(list(&found["tracks"]["items"], map_track))
    }

    /// The devices Spotify can play on right now.
    pub async fn devices(&self) -> anyhow::Result<Vec<SpotifyConnectDevice>> {
        let reply = self
            .get_json("/v1/me/player/devices")
            .await?
            .unwrap_or(Value::Null);
        Ok(list(&reply["devices"], map_device))
    }

    /// What is playing and where. `None` when nothing is active.
    pub async fn playback(&self) -> anyhow::Result<Option<SpotifyPlayback>> {
        let Some(state) = self.get_json("/v1/me/player").await? else {
            return Ok(None);
        };
        let progress_secs = state["progress_ms"].as_u64().unwrap_or(0) / 1000;
        Ok(Some(SpotifyPlayback {
            is_playing: state["is_playing"].as_bool().unwrap_or(false),
            device: map_device(&state["device"]),
            track: map_track(&state["item"]),
            progress_secs: u32::try_from(progress_secs).unwrap_or(u32::MAX),
        }))
    }

    /// Starts a playlist/album (context URI) or a single track URI on a device.
    /// An empty `device_id` plays on the currently active device.
    pub async fn play_uri(&self, device_id: &str, uri: &str) -> anyhow::Result<()> {
        let single_item = uri.starts_with("spotify:track:") || uri.starts_with("spotify:episode:");
        let body = if single_item {
            json!({ "uris": [uri] })
        } else {
            json!({ "context_uri": uri })
        };
        self.command(Method::PUT, &play_path(Some(device_id)), Some(&body))
            .await
    }

    /// Continues whatever was playing, optionally on a specific device.
    pub async fn resume(&self, device_id: Option<&str>) -> anyhow::Result<()> {
        self.command(Method::PUT, &play_path(device_id), None).await
    }

    /// Pauses playback.
    pub async fn pause(&self) -> anyhow::Result<()> {
        self.command(Method::PUT, "/v1/me/player/pause", None).await
    }

    /// Skips to the next track.
    pub async fn next(&self) -> anyhow::Result<()> {
        self.command(Method::POST, "/v1/me/player/next", None).await
    }

    /// Goes back to the previous track.
    pub async fn previous(&self) -> anyhow::Result<()> {
        self.command(Method::POST, "/v1/me/player/previous", None)
            .await
    }

    /// Jumps to a position in the current track.
    pub async fn seek(&self, position_secs: u32) -> anyhow::Result<()> {
        let position_ms = u64::from(position_secs) * 1000;
        self.command(
            Method::PUT,
            &format!("/v1/me/player/seek?position_ms={position_ms}"),
            None,
        )
        .await
    }

    /// Sets the volume of the active device. Values above 100 are treated as 100.
    pub async fn set_volume(&self, percent: u8) -> anyhow::Result<()> {
        let percent = percent.min(100);
        self.command(
            Method::PUT,
            &format!("/v1/me/player/volume?volume_percent={percent}"),
            None,
        )
        .await
    }
}

fn play_path(device_id: Option<&str>) -> String {
    match device_id.filter(|id| !id.is_empty()) {
        Some(id) => format!("/v1/me/player/play?device_id={}", encode(id)),
        None => "/v1/me/player/play".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use super::*;
    use crate::test_http::{Reply, Request, TestServer};

    const NO_DEVICE: &str = r#"{"error":{"status":404,"message":"Player command failed: No active device found","reason":"NO_ACTIVE_DEVICE"}}"#;
    const PREMIUM: &str = r#"{"error":{"status":403,"message":"Player command failed: Premium required","reason":"PREMIUM_REQUIRED"}}"#;

    fn valid_tokens() -> SpotifyTokens {
        SpotifyTokens {
            access_token: "access-1".to_string(),
            refresh_token: "refresh-1".to_string(),
            expires_at_unix: now_unix() + 3600,
        }
    }

    fn endpoints(server: &TestServer) -> SpotifyEndpoints {
        SpotifyEndpoints {
            accounts: server.url.clone(),
            api: server.url.clone(),
        }
    }

    fn client(server: &TestServer) -> SpotifyClient {
        SpotifyClient::with_endpoints("client-1", valid_tokens(), endpoints(server))
    }

    fn summary(requests: &[Request]) -> Vec<String> {
        requests
            .iter()
            .map(|request| format!("{} {}", request.method, request.path))
            .collect()
    }

    #[test]
    fn pkce_challenge_matches_the_rfc_7636_example() {
        assert_eq!(
            challenge_for("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn pkce_pairs_and_states_are_random_and_url_safe() {
        let url_safe = |text: &str| {
            text.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        };
        let first = new_pkce_pair();
        let second = new_pkce_pair();
        assert_eq!(first.verifier.len(), 64);
        assert!(url_safe(&first.verifier));
        assert_eq!(first.challenge, challenge_for(&first.verifier));
        assert_eq!(first.challenge.len(), 43);
        assert_ne!(first.verifier, second.verifier);

        let state = random_state();
        assert!(state.len() >= 16);
        assert!(url_safe(&state));
        assert_ne!(state, random_state());
    }

    #[test]
    fn authorize_url_has_the_right_encoded_parameters() {
        let url = authorize_url(
            "abc123",
            "http://127.0.0.1:8888/callback",
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
            "st_ate-1",
        );
        let (base, query) = url.split_once('?').unwrap();
        assert_eq!(base, "https://accounts.spotify.com/authorize");
        let parameters: Vec<&str> = query.split('&').collect();
        assert_eq!(
            parameters,
            [
                "response_type=code",
                "client_id=abc123",
                "redirect_uri=http%3A%2F%2F127.0.0.1%3A8888%2Fcallback",
                "code_challenge_method=S256",
                "code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
                "state=st_ate-1",
                "scope=user-read-playback-state%20user-modify-playback-state%20user-read-currently-playing%20playlist-read-private%20playlist-read-collaborative%20user-library-read%20user-read-recently-played%20user-read-private",
            ]
        );
        assert!(!url.contains(' '));
    }

    #[test]
    fn code_from_redirect_accepts_urls_and_query_strings() {
        assert_eq!(
            code_from_redirect(
                "  http://127.0.0.1:8888/callback?code=AQD%2Dx_y%2Fz&state=s1\n",
                "s1"
            )
            .unwrap(),
            "AQD-x_y/z"
        );
        assert_eq!(
            code_from_redirect("state=s1&code=AQDxyz", "s1").unwrap(),
            "AQDxyz"
        );
        assert_eq!(
            code_from_redirect("?code=AQDxyz&state=s1#_=_", "s1").unwrap(),
            "AQDxyz"
        );
    }

    #[test]
    fn code_from_redirect_rejects_bad_redirects() {
        let wrong_state = code_from_redirect(
            "http://127.0.0.1:8888/callback?code=AQDxyz&state=other",
            "s1",
        )
        .unwrap_err();
        assert!(wrong_state.to_string().contains("state mismatch"));

        let missing_state =
            code_from_redirect("http://127.0.0.1:8888/callback?code=AQDxyz", "s1").unwrap_err();
        assert!(missing_state.to_string().contains("state mismatch"));

        let denied = code_from_redirect(
            "http://127.0.0.1:8888/callback?error=access_denied&state=s1",
            "s1",
        )
        .unwrap_err();
        assert!(denied.to_string().contains("access_denied"));

        let no_code =
            code_from_redirect("http://127.0.0.1:8888/callback?state=s1", "s1").unwrap_err();
        assert!(no_code.to_string().contains("no login code"));
        assert!(code_from_redirect("http://127.0.0.1:8888/callback", "s1").is_err());
        assert!(code_from_redirect("", "s1").is_err());
    }

    #[tokio::test]
    async fn exchange_code_posts_the_form_and_returns_tokens() {
        let server = TestServer::start(|request| {
            assert_eq!(request.path, "/api/token");
            Reply::json(
                200,
                r#"{"access_token":"new-access","token_type":"Bearer","scope":"user-read-private","expires_in":3600,"refresh_token":"new-refresh"}"#,
            )
        })
        .await;

        let before = now_unix();
        let tokens = exchange_code(
            &endpoints(&server),
            "client-1",
            "the/code",
            "http://127.0.0.1:8888/callback",
            "verifier-123",
        )
        .await
        .unwrap();
        assert_eq!(tokens.access_token, "new-access");
        assert_eq!(tokens.refresh_token, "new-refresh");
        assert!((before + 3600..=before + 3605).contains(&tokens.expires_at_unix));

        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].method, "POST");
        assert_eq!(
            requests[0].header("content-type"),
            Some("application/x-www-form-urlencoded")
        );
        assert_eq!(requests[0].header("authorization"), None);
        assert_eq!(
            requests[0].body,
            "grant_type=authorization_code&code=the%2Fcode&redirect_uri=http%3A%2F%2F127.0.0.1%3A8888%2Fcallback&client_id=client-1&code_verifier=verifier-123"
        );
    }

    #[tokio::test]
    async fn exchange_code_reports_a_rejected_code() {
        let server = TestServer::start(|_| {
            Reply::json(
                400,
                r#"{"error":"invalid_grant","error_description":"Invalid authorization code"}"#,
            )
        })
        .await;
        let error = exchange_code(&endpoints(&server), "client-1", "bad", "http://x", "v")
            .await
            .unwrap_err();
        assert_eq!(
            format!("{error:#}"),
            "Spotify login could not be completed: Spotify: Invalid authorization code (400)"
        );
    }

    #[tokio::test]
    async fn expired_token_is_refreshed_before_the_call() {
        let server = TestServer::start(|request| match request.path.as_str() {
            "/api/token" => Reply::json(
                200,
                r#"{"access_token":"access-2","token_type":"Bearer","expires_in":3600}"#,
            ),
            "/v1/me" if request.header("authorization") == Some("Bearer access-2") => Reply::json(
                200,
                r#"{"id":"aik","display_name":"Aik","product":"premium"}"#,
            ),
            _ => Reply::json(
                401,
                r#"{"error":{"status":401,"message":"The access token expired"}}"#,
            ),
        })
        .await;
        let about_to_expire = SpotifyTokens {
            expires_at_unix: now_unix() + 30,
            ..valid_tokens()
        };
        let client = SpotifyClient::with_endpoints("client-1", about_to_expire, endpoints(&server));

        let profile = client.profile().await.unwrap();
        assert_eq!(
            profile,
            SpotifyProfile {
                id: "aik".to_string(),
                display_name: "Aik".to_string(),
                product: "premium".to_string(),
            }
        );

        let requests = server.requests();
        assert_eq!(summary(&requests), ["POST /api/token", "GET /v1/me"]);
        assert_eq!(
            requests[0].body,
            "grant_type=refresh_token&refresh_token=refresh-1&client_id=client-1"
        );

        let tokens = client.tokens();
        assert_eq!(tokens.access_token, "access-2");
        // Spotify sent no new refresh token, so the old one stays.
        assert_eq!(tokens.refresh_token, "refresh-1");
        assert!(tokens.expires_at_unix >= now_unix() + 3590);

        client.profile().await.unwrap();
        assert_eq!(
            server.requests().len(),
            3,
            "a fresh token is not refreshed again"
        );
    }

    #[tokio::test]
    async fn a_401_triggers_one_refresh_and_a_retry() {
        let server = TestServer::start(|request| match request.path.as_str() {
            "/api/token" => Reply::json(
                200,
                r#"{"access_token":"access-2","expires_in":3600,"refresh_token":"refresh-2"}"#,
            ),
            _ if request.header("authorization") == Some("Bearer access-2") => {
                Reply::json(200, r#"{"devices":[]}"#)
            }
            _ => Reply::json(
                401,
                r#"{"error":{"status":401,"message":"The access token expired"}}"#,
            ),
        })
        .await;
        let client = client(&server);

        assert!(client.devices().await.unwrap().is_empty());
        assert_eq!(
            summary(&server.requests()),
            [
                "GET /v1/me/player/devices",
                "POST /api/token",
                "GET /v1/me/player/devices"
            ]
        );
        let tokens = client.tokens();
        assert_eq!(tokens.access_token, "access-2");
        assert_eq!(tokens.refresh_token, "refresh-2");
    }

    #[tokio::test]
    async fn a_repeated_401_gives_up_after_one_refresh() {
        let server = TestServer::start(|request| match request.path.as_str() {
            "/api/token" => Reply::json(200, r#"{"access_token":"access-2","expires_in":3600}"#),
            _ => Reply::json(
                401,
                r#"{"error":{"status":401,"message":"Invalid access token"}}"#,
            ),
        })
        .await;
        let error = client(&server).pause().await.unwrap_err();
        assert_eq!(error.to_string(), "Spotify: Invalid access token (401)");
        assert_eq!(server.requests().len(), 3);
    }

    #[tokio::test]
    async fn a_revoked_login_says_to_log_in_again() {
        let server = TestServer::start(|request| match request.path.as_str() {
            "/api/token" => Reply::json(
                400,
                r#"{"error":"invalid_grant","error_description":"Refresh token revoked"}"#,
            ),
            _ => Reply::json(401, "{}"),
        })
        .await;
        let error = client(&server).profile().await.unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("log in again"), "{message}");
        assert!(message.contains("Refresh token revoked (400)"), "{message}");
        assert_eq!(client(&server).tokens(), valid_tokens());
    }

    #[tokio::test]
    async fn concurrent_calls_share_one_refresh() {
        let refreshes = Arc::new(AtomicUsize::new(0));
        let counter = refreshes.clone();
        let server = TestServer::start(move |request| match request.path.as_str() {
            "/api/token" => {
                counter.fetch_add(1, Ordering::SeqCst);
                Reply::json(200, r#"{"access_token":"access-2","expires_in":3600}"#)
            }
            _ => Reply::json(200, r#"{"devices":[]}"#),
        })
        .await;
        let expired = SpotifyTokens {
            expires_at_unix: 0,
            ..valid_tokens()
        };
        let client = SpotifyClient::with_endpoints("client-1", expired, endpoints(&server));
        let (a, b, c) = tokio::join!(client.devices(), client.devices(), client.devices());
        assert!(a.is_ok() && b.is_ok() && c.is_ok());
        assert_eq!(refreshes.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn playback_with_no_content_is_none() {
        let server = TestServer::start(|_| Reply::new(204, "")).await;
        assert!(client(&server).playback().await.unwrap().is_none());
        let requests = server.requests();
        assert_eq!(summary(&requests), ["GET /v1/me/player"]);
        assert_eq!(requests[0].header("authorization"), Some("Bearer access-1"));
    }

    const TRACK: &str = r#"{
        "id": "4uLU6hMCjMI75M1A2tKUQC", "name": "Never Gonna Give You Up", "duration_ms": 213573,
        "uri": "spotify:track:4uLU6hMCjMI75M1A2tKUQC", "type": "track",
        "artists": [{"name": "Rick Astley"}, {"name": "Someone Else"}],
        "album": {"name": "Whenever You Need Somebody", "images": [
            {"url": "https://i.scdn.co/image/large", "width": 640, "height": 640},
            {"url": "https://i.scdn.co/image/medium", "width": 300, "height": 300},
            {"url": "https://i.scdn.co/image/small", "width": 64, "height": 64}]}
    }"#;

    #[tokio::test]
    async fn playback_is_mapped_with_device_and_track() {
        let body = format!(
            r#"{{"device":{{"id":"dev-1","is_active":true,"name":"Living Room","type":"Speaker","volume_percent":35}},
                "progress_ms":65432,"is_playing":true,"item":{TRACK}}}"#
        );
        let server = TestServer::start(move |_| Reply::json(200, &body)).await;
        let playback = client(&server).playback().await.unwrap().unwrap();
        assert!(playback.is_playing);
        assert_eq!(playback.progress_secs, 65);
        assert_eq!(
            playback.device,
            Some(SpotifyConnectDevice {
                id: "dev-1".to_string(),
                name: "Living Room".to_string(),
                kind: "Speaker".to_string(),
                is_active: true,
                volume_percent: Some(35),
            })
        );
        let track = playback.track.unwrap();
        assert_eq!(track.id, "4uLU6hMCjMI75M1A2tKUQC");
        assert_eq!(track.title, "Never Gonna Give You Up");
        assert_eq!(track.artist, "Rick Astley, Someone Else");
        assert_eq!(track.album, "Whenever You Need Somebody");
        assert_eq!(track.duration_secs, 213);
        assert_eq!(track.uri, "spotify:track:4uLU6hMCjMI75M1A2tKUQC");
        assert_eq!(
            track.image_url.as_deref(),
            Some("https://i.scdn.co/image/medium")
        );
        assert!(track.art.is_none());
        assert_eq!(track.accent_rgb, accent_for("4uLU6hMCjMI75M1A2tKUQC"));
    }

    #[tokio::test]
    async fn playback_between_tracks_has_no_track() {
        let server = TestServer::start(|_| {
            Reply::json(
                200,
                r#"{"device":null,"progress_ms":null,"is_playing":false,"item":null}"#,
            )
        })
        .await;
        let playback = client(&server).playback().await.unwrap().unwrap();
        assert!(!playback.is_playing);
        assert!(playback.device.is_none() && playback.track.is_none());
        assert_eq!(playback.progress_secs, 0);
    }

    #[tokio::test]
    async fn playlists_are_mapped_and_null_entries_skipped() {
        let server = TestServer::start(|_| {
            Reply::json(
                200,
                r#"{"items":[
                    {"id":"pl1","name":"Morning","description":"Wake up","uri":"spotify:playlist:pl1",
                     "owner":{"display_name":"Aik"},"tracks":{"href":"x","total":42},
                     "images":[{"url":"https://img/one","width":null,"height":null},{"url":"https://img/two"}]},
                    null,
                    {"id":"pl2","name":"Bare","description":"Just a description","uri":"spotify:playlist:pl2",
                     "owner":{"display_name":null},"images":null},
                    {"id":"pl3","name":"Newer shape","uri":"spotify:playlist:pl3","items":{"total":7}}
                ],"total":4}"#,
            )
        })
        .await;
        let playlists = client(&server).playlists(500).await.unwrap();
        assert_eq!(
            summary(&server.requests()),
            ["GET /v1/me/playlists?limit=50"]
        );
        assert_eq!(playlists.len(), 3);

        let first = &playlists[0];
        assert_eq!(first.id, "pl1");
        assert_eq!(first.name, "Morning");
        assert_eq!(first.subtitle, "Aik");
        assert_eq!(first.track_count, 42);
        assert_eq!(first.uri, "spotify:playlist:pl1");
        assert_eq!(first.image_url.as_deref(), Some("https://img/one"));
        assert!(first.art.is_none());
        assert_eq!(first.accent_rgb, accent_for("pl1"));
        assert_ne!(first.accent_rgb, playlists[1].accent_rgb);

        let bare = &playlists[1];
        assert_eq!(bare.subtitle, "Just a description");
        assert_eq!(bare.track_count, 0);
        assert_eq!(bare.image_url, None);

        assert_eq!(playlists[2].track_count, 7);
        assert_eq!(playlists[2].subtitle, "");
    }

    #[tokio::test]
    async fn recent_tracks_are_deduplicated_in_order() {
        let body = format!(
            r#"{{"items":[
                {{"track":{TRACK},"played_at":"2026-11-23T10:00:00Z"}},
                {{"track":null}},
                null,
                {{"track":{{"id":"t2","name":"Second","uri":"spotify:track:t2","artists":[],"album":{{"name":"B","images":[]}},"duration_ms":1000}}}},
                {{"track":{TRACK},"played_at":"2026-11-23T09:00:00Z"}},
                {{"track":{{"id":null,"name":"Local file","uri":"spotify:local:a:b:c:10","artists":null}}}}
            ]}}"#
        );
        let server = TestServer::start(move |_| Reply::json(200, &body)).await;
        let tracks = client(&server).recent_tracks(20).await.unwrap();
        assert_eq!(
            summary(&server.requests()),
            ["GET /v1/me/player/recently-played?limit=20"]
        );
        let titles: Vec<&str> = tracks.iter().map(|track| track.title.as_str()).collect();
        assert_eq!(titles, ["Never Gonna Give You Up", "Second", "Local file"]);
        assert_eq!(tracks[1].image_url, None);
        assert_eq!(tracks[1].artist, "");
        assert_eq!(tracks[2].id, "");
        assert_eq!(tracks[2].album, "");
    }

    #[tokio::test]
    async fn search_encodes_the_query_and_maps_tracks() {
        let body = format!(r#"{{"tracks":{{"items":[{TRACK},null],"total":2}}}}"#);
        let server = TestServer::start(move |_| Reply::json(200, &body)).await;
        let client = client(&server);
        let tracks = client.search_tracks(" AC/DC & friends ", 25).await.unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(
            summary(&server.requests()),
            ["GET /v1/search?q=AC%2FDC%20%26%20friends&type=track&limit=10"]
        );

        assert!(client.search_tracks("   ", 5).await.unwrap().is_empty());
        assert_eq!(server.requests().len(), 1, "an empty search is not sent");
    }

    #[tokio::test]
    async fn devices_are_listed_even_without_an_id() {
        let server = TestServer::start(|_| {
            Reply::json(
                200,
                r#"{"devices":[
                    {"id":"dev-1","is_active":false,"name":"Kitchen","type":"Speaker","volume_percent":20},
                    {"id":null,"is_active":true,"is_restricted":true,"name":"Car","type":"Automobile","volume_percent":null}
                ]}"#,
            )
        })
        .await;
        let devices = client(&server).devices().await.unwrap();
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].id, "dev-1");
        assert_eq!(devices[0].volume_percent, Some(20));
        assert_eq!(devices[1].id, "");
        assert_eq!(devices[1].kind, "Automobile");
        assert!(devices[1].is_active);
        assert_eq!(devices[1].volume_percent, None);
    }

    #[tokio::test]
    async fn errors_read_like_sentences() {
        let server = TestServer::start(|request| match request.path.as_str() {
            "/v1/me/player/pause" => Reply::json(404, NO_DEVICE),
            "/v1/me/player/next" => Reply::json(403, PREMIUM),
            "/v1/me/player/previous" => Reply::json(429, r#"{"error":{"status":429,"message":"API rate limit exceeded"}}"#)
                .header("Retry-After", "7"),
            "/v1/me/player/devices" => Reply::new(502, "<html>Bad Gateway</html>"),
            _ => Reply::json(403, r#"{"error":{"status":403,"message":"Player command failed: Restriction violated","reason":"UNKNOWN"}}"#),
        })
        .await;
        let client = client(&server);

        assert_eq!(
            client.pause().await.unwrap_err().to_string(),
            "Spotify: Player command failed: No active device found (404)"
        );
        assert_eq!(
            client.next().await.unwrap_err().to_string(),
            "Spotify: this needs a Spotify Premium account (403)"
        );
        assert_eq!(
            client.previous().await.unwrap_err().to_string(),
            "Spotify: too many requests, try again in 7 s (429)"
        );
        assert_eq!(
            client.devices().await.unwrap_err().to_string(),
            "Spotify: the request failed (502)"
        );
        assert_eq!(
            client.seek(5).await.unwrap_err().to_string(),
            "Spotify: Player command failed: Restriction violated (403)"
        );
    }

    #[tokio::test]
    async fn play_uri_sends_a_context_for_playlists_and_uris_for_tracks() {
        let server = TestServer::start(|_| Reply::new(204, "")).await;
        let client = client(&server);
        client
            .play_uri("dev 1/x", "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M")
            .await
            .unwrap();
        client
            .play_uri("dev-2", "spotify:track:4uLU6hMCjMI75M1A2tKUQC")
            .await
            .unwrap();
        client.play_uri("", "spotify:album:abc").await.unwrap();

        let requests = server.requests();
        assert_eq!(
            summary(&requests),
            [
                "PUT /v1/me/player/play?device_id=dev%201%2Fx",
                "PUT /v1/me/player/play?device_id=dev-2",
                "PUT /v1/me/player/play"
            ]
        );
        let bodies: Vec<Value> = requests
            .iter()
            .map(|request| serde_json::from_str(&request.body).unwrap())
            .collect();
        assert_eq!(
            bodies[0],
            json!({"context_uri": "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M"})
        );
        assert_eq!(
            bodies[1],
            json!({"uris": ["spotify:track:4uLU6hMCjMI75M1A2tKUQC"]})
        );
        assert_eq!(bodies[2], json!({"context_uri": "spotify:album:abc"}));
        assert_eq!(requests[0].header("content-type"), Some("application/json"));
        assert_eq!(requests[0].header("authorization"), Some("Bearer access-1"));
    }

    #[tokio::test]
    async fn transport_commands_use_the_documented_methods_and_paths() {
        let server = TestServer::start(|_| Reply::new(204, "")).await;
        let client = client(&server);
        client.resume(None).await.unwrap();
        client.resume(Some("dev-1")).await.unwrap();
        client.pause().await.unwrap();
        client.next().await.unwrap();
        client.previous().await.unwrap();
        client.seek(95).await.unwrap();
        client.set_volume(140).await.unwrap();

        let requests = server.requests();
        assert_eq!(
            summary(&requests),
            [
                "PUT /v1/me/player/play",
                "PUT /v1/me/player/play?device_id=dev-1",
                "PUT /v1/me/player/pause",
                "POST /v1/me/player/next",
                "POST /v1/me/player/previous",
                "PUT /v1/me/player/seek?position_ms=95000",
                "PUT /v1/me/player/volume?volume_percent=100"
            ]
        );
        for request in &requests {
            assert_eq!(request.body, "");
            let lengths: Vec<&str> = request
                .headers
                .iter()
                .filter(|(name, _)| name == "content-length")
                .map(|(_, value)| value.as_str())
                .collect();
            assert_eq!(lengths, ["0"], "{} {}", request.method, request.path);
        }
    }

    #[test]
    fn accent_colours_are_stable_and_varied() {
        assert_eq!(accent_for("pl1"), accent_for("pl1"));
        let distinct: HashSet<[u8; 3]> = ["a", "b", "c", "d", "e", "f"]
            .iter()
            .map(|id| accent_for(id))
            .collect();
        assert!(distinct.len() >= 5);
    }

    #[test]
    fn tokens_survive_a_json_round_trip() {
        let tokens = valid_tokens();
        let saved = serde_json::to_string(&tokens).unwrap();
        assert_eq!(
            serde_json::from_str::<SpotifyTokens>(&saved).unwrap(),
            tokens
        );
    }
}
