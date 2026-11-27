//! Local control of Sonos speakers over UPnP/SOAP on port 1400. No account is needed.

use std::collections::HashSet;
use std::fmt;
use std::io::Cursor;
use std::net::IpAddr;
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{anyhow, bail, Context};
use homeview_core::models::{AudioSourceKind, RgbaFrame, TransportState};
use homeview_i18n::{tr, trf};
use tokio::net::UdpSocket;
use tokio::time::Instant;

/// Port used by Sonos ZonePlayers for local UPnP SOAP control.
pub const SONOS_UPNP_PORT: u16 = 1400;

const HTTP_TIMEOUT: Duration = Duration::from_secs(4);
const SSDP_ADDR: &str = "239.255.255.250:1900";
const SSDP_SEARCH_TARGET: &str = "urn:schemas-upnp-org:device:ZonePlayer:1";
const MAX_COVER_BYTES: usize = 8 * 1024 * 1024;
const MAX_COVER_SIDE: u32 = 4096;

struct Service {
    path: &'static str,
    urn: &'static str,
}

const RENDERING_CONTROL: Service = Service {
    path: "/MediaRenderer/RenderingControl/Control",
    urn: "urn:schemas-upnp-org:service:RenderingControl:1",
};

const AV_TRANSPORT: Service = Service {
    path: "/MediaRenderer/AVTransport/Control",
    urn: "urn:schemas-upnp-org:service:AVTransport:1",
};

fn http() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(reqwest::Client::new)
}

/// A Sonos player found on the local network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SonosSpeaker {
    pub uuid: String,
    pub ip: String,
    pub room_name: String,
    pub model_name: String,
}

/// What a speaker is playing right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SonosNowPlaying {
    pub transport: TransportState,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Absolute URL of the cover image.
    pub art_url: Option<String>,
    pub position_secs: u32,
    pub duration_secs: u32,
    pub source: AudioSourceKind,
    pub track_uri: String,
}

/// A UPnP error returned by a speaker in a SOAP fault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpnpFault {
    pub action: String,
    pub code: u32,
    /// The action was a playback command, which only a group's coordinator accepts.
    pub transport_command: bool,
}

impl UpnpFault {
    /// The speaker most likely refused because another speaker leads its group.
    pub fn is_probably_grouped(&self) -> bool {
        self.transport_command && matches!(self.code, 701 | 800)
    }
}

impl fmt::Display for UpnpFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_probably_grouped() {
            write!(
                f,
                "{}",
                trf!(
                    "Sonos refused {action} (UPnP error {code}): the speaker is probably grouped under another speaker, which controls playback for the group",
                    action = self.action,
                    code = self.code
                )
            )
        } else {
            write!(
                f,
                "{}",
                trf!(
                    "Sonos {action} failed with UPnP error {code}",
                    action = self.action,
                    code = self.code
                )
            )
        }
    }
}

impl std::error::Error for UpnpFault {}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// Replaces XML entities once. Unknown entities are left as they are.
fn xml_unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        let decoded = tail
            .find(';')
            .filter(|&semi| semi <= 10)
            .and_then(|semi| Some((decode_entity(&tail[1..semi])?, semi)));
        match decoded {
            Some((c, semi)) => {
                out.push(c);
                rest = &tail[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn decode_entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

/// The raw text inside the first `<name>` element, attributes allowed. Empty for `<name/>`.
fn tag_text<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut from = 0;
    while let Some(found) = xml[from..].find(&open) {
        let after = from + found + open.len();
        let rest = &xml[after..];
        match rest.as_bytes().first() {
            Some(b'>') => {
                let end = rest.find(&close)?;
                return Some(&rest[1..end]);
            }
            Some(b'/') if rest.starts_with("/>") => return Some(""),
            Some(c) if c.is_ascii_whitespace() => {
                let gt = rest.find('>')?;
                if rest[..gt].ends_with('/') {
                    return Some("");
                }
                let body = &rest[gt + 1..];
                let end = body.find(&close)?;
                return Some(&body[..end]);
            }
            // A longer tag name that merely starts the same way, e.g. <TrackDuration> for <Track>.
            _ => from = after,
        }
    }
    None
}

fn soap_envelope(service_urn: &str, action: &str, args: &[(&str, &str)]) -> String {
    let mut body = String::new();
    for (name, value) in args {
        body.push_str(&format!("<{name}>{}</{name}>", xml_escape(value)));
    }
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action} xmlns:u="{service_urn}">{body}</u:{action}></s:Body></s:Envelope>"#
    )
}

/// The SOAP body that sets the master volume (0–100).
pub fn build_set_volume_soap(volume: u8) -> String {
    let volume = volume.min(100).to_string();
    soap_envelope(
        RENDERING_CONTROL.urn,
        "SetVolume",
        &[
            ("InstanceID", "0"),
            ("Channel", "Master"),
            ("DesiredVolume", &volume),
        ],
    )
}

/// Reads the volume out of a `GetVolume` response.
pub fn parse_current_volume_xml(xml: &str) -> Option<u8> {
    let volume: u32 = tag_text(xml, "CurrentVolume")?.trim().parse().ok()?;
    Some(volume.min(100) as u8)
}

/// Formats seconds the way AVTransport `Seek` wants them: H:MM:SS.
fn format_hms(secs: u32) -> String {
    format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

/// Parses H:MM:SS. Anything else (such as `NOT_IMPLEMENTED`) counts as zero.
fn parse_hms(text: &str) -> u32 {
    let mut total: u32 = 0;
    for part in text.trim().split(':') {
        let whole = part.split('.').next().unwrap_or_default();
        let Ok(value) = whole.parse::<u32>() else {
            return 0;
        };
        total = total.saturating_mul(60).saturating_add(value);
    }
    total
}

fn parse_transport_state(xml: &str) -> TransportState {
    match tag_text(xml, "CurrentTransportState").map(str::trim) {
        Some("PLAYING") | Some("TRANSITIONING") => TransportState::Playing,
        Some("PAUSED_PLAYBACK") => TransportState::Paused,
        _ => TransportState::Stopped,
    }
}

fn source_for_uri(track_uri: &str) -> AudioSourceKind {
    if track_uri.starts_with("x-sonos-spotify")
        || (track_uri.starts_with("x-sonos-vli") && track_uri.contains("spotify"))
    {
        AudioSourceKind::Spotify
    } else if track_uri.starts_with("x-sonos-htastream") {
        AudioSourceKind::TvArc
    } else {
        AudioSourceKind::LineIn
    }
}

fn absolute_url(base_url: &str, link: &str) -> Option<String> {
    let link = link.trim();
    if link.is_empty() {
        None
    } else if link.starts_with("http://") || link.starts_with("https://") {
        Some(link.to_string())
    } else if link.starts_with('/') {
        Some(format!("{base_url}{link}"))
    } else {
        Some(format!("{base_url}/{link}"))
    }
}

fn parse_now_playing(base_url: &str, transport_xml: &str, position_xml: &str) -> SonosNowPlaying {
    let field = |name: &str| tag_text(position_xml, name).unwrap_or_default();
    let track_uri = xml_unescape(field("TrackURI").trim());

    // The DIDL-Lite document travels as escaped text inside the SOAP body,
    // and its own text nodes are escaped once more.
    let didl = xml_unescape(field("TrackMetaData"));
    let meta = |name: &str| {
        tag_text(&didl, name)
            .map(|text| xml_unescape(text).trim().to_string())
            .unwrap_or_default()
    };

    SonosNowPlaying {
        transport: parse_transport_state(transport_xml),
        title: meta("dc:title"),
        artist: meta("dc:creator"),
        album: meta("upnp:album"),
        art_url: absolute_url(base_url, &meta("upnp:albumArtURI")),
        position_secs: parse_hms(field("RelTime")),
        duration_secs: parse_hms(field("TrackDuration")),
        source: source_for_uri(&track_uri),
        track_uri,
    }
}

/// Talks to one Sonos speaker on the local network.
pub struct SonosLocalClient {
    base_url: String,
}

impl SonosLocalClient {
    /// A client for the speaker at this IP address.
    pub fn new(speaker_ip: impl Into<String>) -> Self {
        Self::with_base_url(format!("http://{}:{SONOS_UPNP_PORT}", speaker_ip.into()))
    }

    /// For tests: e.g. "http://127.0.0.1:PORT".
    pub fn with_base_url(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
        }
    }

    async fn soap(
        &self,
        service: &Service,
        action: &str,
        args: &[(&str, &str)],
    ) -> anyhow::Result<String> {
        let response = http()
            .post(format!("{}{}", self.base_url, service.path))
            .timeout(HTTP_TIMEOUT)
            .header("Content-Type", "text/xml; charset=\"utf-8\"")
            .header("SOAPACTION", format!("\"{}#{action}\"", service.urn))
            .body(soap_envelope(service.urn, action, args))
            .send()
            .await
            .with_context(|| {
                trf!(
                    "could not reach the Sonos speaker at {url}",
                    url = self.base_url
                )
            })?;
        let status = response.status();
        let text = response.text().await.with_context(|| {
            trf!(
                "Sonos {action}: the reply could not be read",
                action = action
            )
        })?;
        if status.is_success() {
            return Ok(text);
        }
        let code = tag_text(&text, "errorCode").and_then(|code| code.trim().parse::<u32>().ok());
        match code {
            Some(code) => Err(UpnpFault {
                action: action.to_string(),
                code,
                transport_command: false,
            }
            .into()),
            None => bail!(
                "{}",
                trf!(
                    "Sonos {action} failed: HTTP {status}",
                    action = action,
                    status = status.as_u16()
                )
            ),
        }
    }

    async fn transport_command(&self, action: &str, args: &[(&str, &str)]) -> anyhow::Result<()> {
        match self.soap(&AV_TRANSPORT, action, args).await {
            Ok(_) => Ok(()),
            Err(error) => Err(match error.downcast::<UpnpFault>() {
                Ok(fault) => UpnpFault {
                    transport_command: true,
                    ..fault
                }
                .into(),
                Err(other) => other,
            }),
        }
    }

    /// The master volume, 0–100.
    pub async fn get_volume(&self) -> anyhow::Result<u8> {
        let xml = self
            .soap(
                &RENDERING_CONTROL,
                "GetVolume",
                &[("InstanceID", "0"), ("Channel", "Master")],
            )
            .await?;
        parse_current_volume_xml(&xml)
            .with_context(|| tr("Sonos GetVolume: the reply had no volume in it"))
    }

    /// Sets the master volume. Values above 100 are treated as 100.
    pub async fn set_volume(&self, volume: u8) -> anyhow::Result<()> {
        let volume = volume.min(100).to_string();
        self.soap(
            &RENDERING_CONTROL,
            "SetVolume",
            &[
                ("InstanceID", "0"),
                ("Channel", "Master"),
                ("DesiredVolume", &volume),
            ],
        )
        .await?;
        Ok(())
    }

    /// Whether the speaker is muted.
    pub async fn get_mute(&self) -> anyhow::Result<bool> {
        let xml = self
            .soap(
                &RENDERING_CONTROL,
                "GetMute",
                &[("InstanceID", "0"), ("Channel", "Master")],
            )
            .await?;
        match tag_text(&xml, "CurrentMute").map(str::trim) {
            Some("1") | Some("true") => Ok(true),
            Some("0") | Some("false") => Ok(false),
            _ => Err(anyhow!(
                "{}",
                tr("Sonos GetMute: the reply had no mute state in it")
            )),
        }
    }

    /// Mutes or unmutes the speaker.
    pub async fn set_mute(&self, muted: bool) -> anyhow::Result<()> {
        self.soap(
            &RENDERING_CONTROL,
            "SetMute",
            &[
                ("InstanceID", "0"),
                ("Channel", "Master"),
                ("DesiredMute", if muted { "1" } else { "0" }),
            ],
        )
        .await?;
        Ok(())
    }

    /// Starts or resumes playback.
    pub async fn play(&self) -> anyhow::Result<()> {
        self.transport_command("Play", &[("InstanceID", "0"), ("Speed", "1")])
            .await
    }

    /// Pauses playback.
    pub async fn pause(&self) -> anyhow::Result<()> {
        self.transport_command("Pause", &[("InstanceID", "0")])
            .await
    }

    /// Skips to the next track.
    pub async fn next(&self) -> anyhow::Result<()> {
        self.transport_command("Next", &[("InstanceID", "0")]).await
    }

    /// Goes back to the previous track.
    pub async fn previous(&self) -> anyhow::Result<()> {
        self.transport_command("Previous", &[("InstanceID", "0")])
            .await
    }

    /// Jumps to a position in the current track.
    pub async fn seek(&self, position_secs: u32) -> anyhow::Result<()> {
        let target = format_hms(position_secs);
        self.transport_command(
            "Seek",
            &[
                ("InstanceID", "0"),
                ("Unit", "REL_TIME"),
                ("Target", &target),
            ],
        )
        .await
    }

    /// Transport state plus the current track (GetTransportInfo + GetPositionInfo).
    pub async fn now_playing(&self) -> anyhow::Result<SonosNowPlaying> {
        let instance = [("InstanceID", "0")];
        let (transport_xml, position_xml) = tokio::try_join!(
            self.soap(&AV_TRANSPORT, "GetTransportInfo", &instance),
            self.soap(&AV_TRANSPORT, "GetPositionInfo", &instance),
        )?;
        Ok(parse_now_playing(
            &self.base_url,
            &transport_xml,
            &position_xml,
        ))
    }
}

fn parse_device_description(xml: &str, ip: &str) -> anyhow::Result<SonosSpeaker> {
    let text = |name: &str| {
        tag_text(xml, name)
            .map(|value| xml_unescape(value).trim().to_string())
            .unwrap_or_default()
    };
    let udn = text("UDN");
    let uuid = udn.strip_prefix("uuid:").unwrap_or(&udn).to_string();
    let room_name = text("roomName");
    if uuid.is_empty() || room_name.is_empty() {
        bail!(
            "{}",
            trf!(
                "the device at {ip} did not describe itself as a Sonos speaker",
                ip = ip
            )
        );
    }
    Ok(SonosSpeaker {
        uuid,
        ip: ip.to_string(),
        room_name,
        model_name: text("modelName"),
    })
}

async fn describe_at(base_url: &str, ip: &str) -> anyhow::Result<SonosSpeaker> {
    let response = http()
        .get(format!("{base_url}/xml/device_description.xml"))
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
        .with_context(|| trf!("could not reach a Sonos speaker at {ip}", ip = ip))?;
    let status = response.status();
    if !status.is_success() {
        bail!(
            "{}",
            trf!(
                "the device at {ip} answered HTTP {status} to the Sonos description request",
                ip = ip,
                status = status.as_u16()
            )
        );
    }
    let xml = response
        .text()
        .await
        .with_context(|| trf!("the description from {ip} could not be read", ip = ip))?;
    parse_device_description(&xml, ip)
}

/// Reads one speaker's description, for when the owner types an IP address by hand.
pub async fn describe_speaker(ip: &str) -> anyhow::Result<SonosSpeaker> {
    let ip = ip.trim();
    describe_at(&format!("http://{ip}:{SONOS_UPNP_PORT}"), ip).await
}

/// Pulls the speaker's IP address out of one SSDP reply. `None` when the reply is not from a Sonos player.
pub fn parse_ssdp_response(response: &str) -> Option<String> {
    if !response.contains("ZonePlayer") {
        return None;
    }
    let location = response.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("location")
            .then(|| value.trim())
    })?;
    let after_scheme = location.strip_prefix("http://")?;
    let authority = after_scheme.split('/').next()?;
    let host = authority.split(':').next()?;
    // Only literal addresses are accepted, so a reply cannot point us at an arbitrary host name.
    host.parse::<IpAddr>().ok().map(|ip| ip.to_string())
}

/// Finds Sonos players with SSDP, then reads each one's description for its room and model.
pub async fn discover_speakers(timeout: Duration) -> anyhow::Result<Vec<SonosSpeaker>> {
    let socket = UdpSocket::bind(("0.0.0.0", 0)).await.context(tr(
        "could not open a network socket to search for Sonos speakers",
    ))?;
    let search = format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: {SSDP_ADDR}\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: {SSDP_SEARCH_TARGET}\r\n\r\n"
    );
    let deadline = Instant::now() + timeout;
    for attempt in 0..2 {
        socket
            .send_to(search.as_bytes(), SSDP_ADDR)
            .await
            .context(tr("could not send the Sonos search request"))?;
        if attempt == 0 {
            tokio::time::sleep(Duration::from_millis(150).min(timeout / 4)).await;
        }
    }

    let mut ips: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let mut buffer = [0u8; 2048];
    loop {
        match tokio::time::timeout_at(deadline, socket.recv_from(&mut buffer)).await {
            Err(_) => break,
            Ok(Ok((length, _))) => {
                let reply = String::from_utf8_lossy(&buffer[..length]);
                if let Some(ip) = parse_ssdp_response(&reply) {
                    if seen.insert(ip.clone()) {
                        ips.push(ip);
                    }
                }
            }
            // Windows reports an ICMP "port unreachable" for an earlier send as a reset here.
            Ok(Err(error)) if error.kind() == std::io::ErrorKind::ConnectionReset => continue,
            Ok(Err(error)) => {
                tracing::warn!("Sonos search stopped early: {error}");
                break;
            }
        }
    }

    let lookups: Vec<_> = ips
        .into_iter()
        .map(|ip| tokio::spawn(async move { describe_speaker(&ip).await }))
        .collect();
    let mut speakers = Vec::new();
    for lookup in lookups {
        match lookup.await {
            Ok(Ok(speaker)) => speakers.push(speaker),
            Ok(Err(error)) => tracing::debug!("skipping a Sonos search result: {error:#}"),
            Err(error) => tracing::debug!("a Sonos description lookup did not finish: {error}"),
        }
    }
    speakers.sort_by(|a, b| a.room_name.cmp(&b.room_name).then(a.ip.cmp(&b.ip)));
    Ok(speakers)
}

fn decode_cover(bytes: &[u8], max_px: u32) -> anyhow::Result<RgbaFrame> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .context("the cover image could not be read")?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_COVER_SIDE);
    limits.max_image_height = Some(MAX_COVER_SIDE);
    reader.limits(limits);
    let image = reader
        .decode()
        .context("the cover image could not be decoded")?;
    let max_px = max_px.max(1);
    let image = if image.width() > max_px || image.height() > max_px {
        image.thumbnail(max_px, max_px)
    } else {
        image
    };
    let rgba = image.to_rgba8();
    Ok(RgbaFrame::new(rgba.width(), rgba.height(), rgba.into_raw()))
}

/// Downloads a cover image and returns it decoded, scaled down so neither side exceeds `max_px`.
pub async fn fetch_cover(url: &str, max_px: u32) -> anyhow::Result<RgbaFrame> {
    let response = http()
        .get(url)
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
        .context("the cover image could not be downloaded")?;
    let status = response.status();
    if !status.is_success() {
        bail!("the cover image download failed: HTTP {}", status.as_u16());
    }
    let too_big = || anyhow!("the cover image is too large");
    if response
        .content_length()
        .is_some_and(|length| length > MAX_COVER_BYTES as u64)
    {
        return Err(too_big());
    }
    let bytes = response
        .bytes()
        .await
        .context("the cover image download was interrupted")?;
    if bytes.len() > MAX_COVER_BYTES {
        return Err(too_big());
    }
    tokio::task::spawn_blocking(move || decode_cover(&bytes, max_px))
        .await
        .context("the cover image decoder stopped unexpectedly")?
}

const FALLBACK_PALETTE: [[f32; 3]; 3] =
    [[0.20, 0.22, 0.28], [0.12, 0.13, 0.18], [0.30, 0.32, 0.40]];

/// How much a colour should count towards the palette: saturated, reasonably bright colours win.
fn vividness(rgb: [f32; 3]) -> f32 {
    let max = rgb[0].max(rgb[1]).max(rgb[2]);
    let min = rgb[0].min(rgb[1]).min(rgb[2]);
    let saturation = if max > 0.0 { (max - min) / max } else { 0.0 };
    (0.2 + saturation) * (0.1 + max)
}

/// Three representative colours (0.0–1.0 RGB) from a cover, for tinting the background: a dominant vivid colour first.
pub fn palette_from_cover(frame: &RgbaFrame) -> [[f32; 3]; 3] {
    const BUCKETS: usize = 16 * 16 * 16;
    const MAX_SAMPLES: usize = 16_384;
    const MIN_DISTANCE: f32 = 0.25;

    let pixel_count = frame.data.len() / 4;
    let step = (pixel_count / MAX_SAMPLES).max(1);
    let mut sums = vec![[0u64; 3]; BUCKETS];
    let mut counts = vec![0u64; BUCKETS];
    for pixel in frame.data.chunks_exact(4).step_by(step) {
        if pixel[3] < 128 {
            continue;
        }
        let bucket = ((pixel[0] as usize >> 4) << 8)
            | ((pixel[1] as usize >> 4) << 4)
            | (pixel[2] as usize >> 4);
        counts[bucket] += 1;
        for channel in 0..3 {
            sums[bucket][channel] += u64::from(pixel[channel]);
        }
    }

    let mut candidates: Vec<(f32, [f32; 3])> = counts
        .iter()
        .zip(&sums)
        .filter(|(&count, _)| count > 0)
        .map(|(&count, sum)| {
            let rgb = sum.map(|total| total as f32 / count as f32 / 255.0);
            (count as f32 * vividness(rgb), rgb)
        })
        .collect();
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut picked: Vec<[f32; 3]> = Vec::with_capacity(3);
    for (_, rgb) in &candidates {
        let distinct = picked.iter().all(|other| {
            let squared: f32 = (0..3).map(|i| (rgb[i] - other[i]).powi(2)).sum();
            squared.sqrt() >= MIN_DISTANCE
        });
        if distinct {
            picked.push(*rgb);
            if picked.len() == 3 {
                break;
            }
        }
    }

    let Some(&main) = picked.first() else {
        return FALLBACK_PALETTE;
    };
    // A cover with fewer than three distinct colours gets shades of its main colour.
    let darker = main.map(|c| c * 0.55);
    let lighter = main.map(|c| c + (1.0 - c) * 0.35);
    [
        main,
        picked.get(1).copied().unwrap_or(darker),
        picked.get(2).copied().unwrap_or(lighter),
    ]
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::test_http::{Reply, Request, TestServer};

    fn soap_reply(action: &str, service_urn: &str, inner: &str) -> Reply {
        Reply::new(
            200,
            format!(
                r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action}Response xmlns:u="{service_urn}">{inner}</u:{action}Response></s:Body></s:Envelope>"#
            ),
        )
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
    }

    fn soap_fault(code: u32) -> Reply {
        Reply::new(
            500,
            format!(
                r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring><detail><UPnPError xmlns="urn:schemas-upnp-org:control-1-0"><errorCode>{code}</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>"#
            ),
        )
    }

    fn action_of(request: &Request) -> String {
        request
            .header("soapaction")
            .and_then(|value| value.trim_matches('"').split('#').nth(1))
            .unwrap_or_default()
            .to_string()
    }

    fn position_reply(
        duration: &str,
        metadata_escaped: &str,
        uri_escaped: &str,
        rel: &str,
    ) -> Reply {
        soap_reply(
            "GetPositionInfo",
            AV_TRANSPORT.urn,
            &format!(
                "<Track>3</Track><TrackDuration>{duration}</TrackDuration><TrackMetaData>{metadata_escaped}</TrackMetaData><TrackURI>{uri_escaped}</TrackURI><RelTime>{rel}</RelTime><AbsTime>NOT_IMPLEMENTED</AbsTime><RelCount>2147483647</RelCount><AbsCount>2147483647</AbsCount>"
            ),
        )
    }

    fn transport_reply(state: &str) -> Reply {
        soap_reply(
            "GetTransportInfo",
            AV_TRANSPORT.urn,
            &format!(
                "<CurrentTransportState>{state}</CurrentTransportState><CurrentTransportStatus>OK</CurrentTransportStatus><CurrentSpeed>1</CurrentSpeed>"
            ),
        )
    }

    #[test]
    fn unescape_handles_named_numeric_and_unknown_entities() {
        assert_eq!(
            xml_unescape(
                "a &amp; b &lt;c&gt; &quot;d&quot; &apos;e&apos; &#233;&#xE9; &nope; & end"
            ),
            "a & b <c> \"d\" 'e' éé &nope; & end"
        );
        assert_eq!(xml_unescape("&amp;amp;"), "&amp;");
        assert_eq!(
            xml_unescape(&xml_escape("<a href=\"x\">'&'</a>")),
            "<a href=\"x\">'&'</a>"
        );
    }

    #[test]
    fn tag_text_does_not_confuse_tags_with_a_shared_prefix() {
        let xml = r#"<TrackDuration>0:03:21</TrackDuration><Track>3</Track><res size="1">x</res><Empty/>"#;
        assert_eq!(tag_text(xml, "Track"), Some("3"));
        assert_eq!(tag_text(xml, "res"), Some("x"));
        assert_eq!(tag_text(xml, "Empty"), Some(""));
        assert_eq!(tag_text(xml, "Missing"), None);
    }

    #[test]
    fn times_are_formatted_and_parsed_as_h_mm_ss() {
        assert_eq!(format_hms(65), "0:01:05");
        assert_eq!(format_hms(3 * 3600 + 59 * 60 + 9), "3:59:09");
        assert_eq!(parse_hms("0:03:21"), 201);
        assert_eq!(parse_hms("1:00:00"), 3600);
        assert_eq!(parse_hms("NOT_IMPLEMENTED"), 0);
        assert_eq!(parse_hms(""), 0);
    }

    #[tokio::test]
    async fn volume_and_mute_round_trip() {
        let state = Arc::new(Mutex::new((20u8, false)));
        let shared = state.clone();
        let server = TestServer::start(move |request| {
            let mut state = shared.lock().unwrap();
            match action_of(request).as_str() {
                "SetVolume" => {
                    state.0 = tag_text(&request.body, "DesiredVolume")
                        .unwrap()
                        .parse()
                        .unwrap();
                    soap_reply("SetVolume", RENDERING_CONTROL.urn, "")
                }
                "GetVolume" => soap_reply(
                    "GetVolume",
                    RENDERING_CONTROL.urn,
                    &format!("<CurrentVolume>{}</CurrentVolume>", state.0),
                ),
                "SetMute" => {
                    state.1 = tag_text(&request.body, "DesiredMute") == Some("1");
                    soap_reply("SetMute", RENDERING_CONTROL.urn, "")
                }
                "GetMute" => soap_reply(
                    "GetMute",
                    RENDERING_CONTROL.urn,
                    &format!("<CurrentMute>{}</CurrentMute>", u8::from(state.1)),
                ),
                other => panic!("unexpected action {other}"),
            }
        })
        .await;
        let client = SonosLocalClient::with_base_url(&server.url);

        assert_eq!(client.get_volume().await.unwrap(), 20);
        client.set_volume(37).await.unwrap();
        assert_eq!(client.get_volume().await.unwrap(), 37);
        client.set_volume(250).await.unwrap();
        assert_eq!(client.get_volume().await.unwrap(), 100);

        assert!(!client.get_mute().await.unwrap());
        client.set_mute(true).await.unwrap();
        assert!(client.get_mute().await.unwrap());
        client.set_mute(false).await.unwrap();
        assert!(!client.get_mute().await.unwrap());

        let requests = server.requests();
        assert!(requests
            .iter()
            .all(|r| r.method == "POST" && r.path == "/MediaRenderer/RenderingControl/Control"));
        assert_eq!(
            requests[1].header("soapaction"),
            Some("\"urn:schemas-upnp-org:service:RenderingControl:1#SetVolume\"")
        );
        assert!(requests[1].body.contains(
            "<InstanceID>0</InstanceID><Channel>Master</Channel><DesiredVolume>37</DesiredVolume>"
        ));
    }

    #[tokio::test]
    async fn now_playing_reads_an_escaped_spotify_track() {
        let didl = r#"<DIDL-Lite xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/" xmlns:r="urn:schemas-rinconnetworks-com:metadata-1-0/" xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/"><item id="-1" parentID="-1" restricted="true"><res protocolInfo="sonos.com-spotify:*:audio/x-spotify:*" duration="0:03:21">x-sonos-spotify:spotify%3atrack%3a4uLU6hMCjMI75M1A2tKUQC?sid=9&amp;flags=8224&amp;sn=7</res><r:streamContent></r:streamContent><upnp:albumArtURI>/getaa?s=1&amp;u=x-sonos-spotify%3aspotify%253atrack%253a4uLU6hMCjMI75M1A2tKUQC%3fsid%3d9%26flags%3d8224%26sn%3d7</upnp:albumArtURI><dc:title>Rock &amp; Roll (It&apos;s &lt;Live&gt;)</dc:title><upnp:class>object.item.audioItem.musicTrack</upnp:class><dc:creator>Simon &amp; Garfunkel</dc:creator><upnp:album>Greatest Hits</upnp:album></item></DIDL-Lite>"#;
        let escaped_didl = didl
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;");
        assert!(escaped_didl.contains("Rock &amp;amp; Roll"));

        let server = TestServer::start(move |request| match action_of(request).as_str() {
            "GetTransportInfo" => transport_reply("PLAYING"),
            "GetPositionInfo" => position_reply(
                "0:03:21",
                &escaped_didl,
                "x-sonos-spotify:spotify%3atrack%3a4uLU6hMCjMI75M1A2tKUQC?sid=9&amp;flags=8224&amp;sn=7",
                "0:01:05",
            ),
            other => panic!("unexpected action {other}"),
        })
        .await;
        let client = SonosLocalClient::with_base_url(&server.url);

        let playing = client.now_playing().await.unwrap();
        assert_eq!(
            playing,
            SonosNowPlaying {
                transport: TransportState::Playing,
                title: "Rock & Roll (It's <Live>)".to_string(),
                artist: "Simon & Garfunkel".to_string(),
                album: "Greatest Hits".to_string(),
                art_url: Some(format!(
                    "{}/getaa?s=1&u=x-sonos-spotify%3aspotify%253atrack%253a4uLU6hMCjMI75M1A2tKUQC%3fsid%3d9%26flags%3d8224%26sn%3d7",
                    server.url
                )),
                position_secs: 65,
                duration_secs: 201,
                source: AudioSourceKind::Spotify,
                track_uri:
                    "x-sonos-spotify:spotify%3atrack%3a4uLU6hMCjMI75M1A2tKUQC?sid=9&flags=8224&sn=7"
                        .to_string(),
            }
        );

        for request in server.requests() {
            assert_eq!(request.path, "/MediaRenderer/AVTransport/Control");
            assert!(!request.body.contains("<Speed>"));
        }
    }

    #[tokio::test]
    async fn now_playing_on_tv_input_has_empty_metadata() {
        let server = TestServer::start(|request| match action_of(request).as_str() {
            "GetTransportInfo" => transport_reply("PLAYING"),
            "GetPositionInfo" => position_reply(
                "NOT_IMPLEMENTED",
                "",
                "x-sonos-htastream:RINCON_347E5C0CF1E301400:spdif",
                "NOT_IMPLEMENTED",
            ),
            other => panic!("unexpected action {other}"),
        })
        .await;
        let playing = SonosLocalClient::with_base_url(&server.url)
            .now_playing()
            .await
            .unwrap();
        assert_eq!(playing.source, AudioSourceKind::TvArc);
        assert_eq!(playing.transport, TransportState::Playing);
        assert_eq!(
            (
                playing.title.as_str(),
                playing.artist.as_str(),
                playing.album.as_str()
            ),
            ("", "", "")
        );
        assert_eq!(playing.art_url, None);
        assert_eq!((playing.position_secs, playing.duration_secs), (0, 0));
    }

    #[test]
    fn now_playing_parsing_covers_other_states_and_sources() {
        let position = |metadata: &str, uri: &str| {
            format!("<TrackDuration>0:00:00</TrackDuration><TrackMetaData>{metadata}</TrackMetaData><TrackURI>{uri}</TrackURI><RelTime>0:00:00</RelTime>")
        };
        let state = |name: &str| format!("<CurrentTransportState>{name}</CurrentTransportState>");

        let paused = parse_now_playing(
            "http://10.0.0.5:1400",
            &state("PAUSED_PLAYBACK"),
            &position(
                "NOT_IMPLEMENTED",
                "x-rincon-stream:RINCON_000E58A0123401400",
            ),
        );
        assert_eq!(paused.transport, TransportState::Paused);
        assert_eq!(paused.source, AudioSourceKind::LineIn);
        assert_eq!(paused.title, "");

        let absolute_art = parse_now_playing(
            "http://10.0.0.5:1400",
            &state("TRANSITIONING"),
            &position(
                "&lt;DIDL-Lite&gt;&lt;item&gt;&lt;upnp:albumArtURI&gt;https://i.scdn.co/image/abc&lt;/upnp:albumArtURI&gt;&lt;/item&gt;&lt;/DIDL-Lite&gt;",
                "x-sonos-vli:RINCON_000E58A0123401400:2,spotify:0123456789abcdef",
            ),
        );
        assert_eq!(absolute_art.transport, TransportState::Playing);
        assert_eq!(absolute_art.source, AudioSourceKind::Spotify);
        assert_eq!(
            absolute_art.art_url.as_deref(),
            Some("https://i.scdn.co/image/abc")
        );

        let stopped = parse_now_playing("http://10.0.0.5:1400", &state("STOPPED"), "");
        assert_eq!(stopped.transport, TransportState::Stopped);
        assert_eq!(stopped.track_uri, "");
    }

    #[tokio::test]
    async fn soap_fault_becomes_an_error_with_its_code() {
        let server = TestServer::start(|request| match action_of(request).as_str() {
            "SetVolume" => soap_fault(402),
            "Next" => soap_fault(701),
            "Pause" => soap_fault(800),
            "GetMute" => Reply::new(500, "boom"),
            other => panic!("unexpected action {other}"),
        })
        .await;
        let client = SonosLocalClient::with_base_url(&server.url);

        let error = client.set_volume(10).await.unwrap_err();
        assert_eq!(
            error.to_string(),
            "Sonos SetVolume failed with UPnP error 402"
        );
        let fault = error.downcast_ref::<UpnpFault>().unwrap();
        assert_eq!(fault.code, 402);
        assert!(!fault.is_probably_grouped());

        for error in [
            client.next().await.unwrap_err(),
            client.pause().await.unwrap_err(),
        ] {
            let fault = error.downcast_ref::<UpnpFault>().unwrap();
            assert!(fault.is_probably_grouped());
            let message = error.to_string();
            assert!(
                message.contains("grouped under another speaker"),
                "{message}"
            );
            assert!(message.contains(&fault.code.to_string()), "{message}");
        }

        let error = client.get_mute().await.unwrap_err();
        assert_eq!(error.to_string(), "Sonos GetMute failed: HTTP 500");
    }

    #[tokio::test]
    async fn seek_sends_the_exact_header_and_body() {
        let server = TestServer::start(|_| soap_reply("Seek", AV_TRANSPORT.urn, "")).await;
        SonosLocalClient::with_base_url(&server.url)
            .seek(3725)
            .await
            .unwrap();

        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/MediaRenderer/AVTransport/Control");
        assert_eq!(
            request.header("soapaction"),
            Some("\"urn:schemas-upnp-org:service:AVTransport:1#Seek\"")
        );
        assert_eq!(
            request.header("content-type"),
            Some("text/xml; charset=\"utf-8\"")
        );
        assert_eq!(
            request.body,
            r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:Seek xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID><Unit>REL_TIME</Unit><Target>1:02:05</Target></u:Seek></s:Body></s:Envelope>"#
        );
    }

    #[tokio::test]
    async fn only_play_carries_a_speed() {
        let server =
            TestServer::start(|request| soap_reply(&action_of(request), AV_TRANSPORT.urn, ""))
                .await;
        let client = SonosLocalClient::with_base_url(&server.url);
        client.play().await.unwrap();
        client.pause().await.unwrap();
        client.next().await.unwrap();
        client.previous().await.unwrap();

        let requests = server.requests();
        let actions: Vec<String> = requests.iter().map(action_of).collect();
        assert_eq!(actions, ["Play", "Pause", "Next", "Previous"]);
        assert!(requests[0]
            .body
            .contains("<u:Play xmlns:u=\"urn:schemas-upnp-org:service:AVTransport:1\"><InstanceID>0</InstanceID><Speed>1</Speed></u:Play>"));
        for request in &requests[1..] {
            assert!(!request.body.contains("Speed"));
            assert!(request.body.contains("<InstanceID>0</InstanceID>"));
        }
    }

    #[tokio::test]
    async fn unreachable_speaker_is_an_error_not_a_hang() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let error = SonosLocalClient::with_base_url(&url)
            .get_volume()
            .await
            .unwrap_err();
        assert!(error
            .to_string()
            .contains("could not reach the Sonos speaker"));
    }

    #[test]
    fn ssdp_reply_yields_the_speaker_address() {
        let reply = "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age = 1800\r\nEXT:\r\nLOCATION: http://192.168.1.57:1400/xml/device_description.xml\r\nSERVER: Linux UPnP/1.0 Sonos/79.1-52290 (ZPS13)\r\nST: urn:schemas-upnp-org:device:ZonePlayer:1\r\nUSN: uuid:RINCON_347E5C0CF1E301400::urn:schemas-upnp-org:device:ZonePlayer:1\r\nX-RINCON-HOUSEHOLD: Sonos_abcdefghijklmnopqrstuvwxyz\r\n\r\n";
        assert_eq!(parse_ssdp_response(reply), Some("192.168.1.57".to_string()));

        let lower = reply.replace("LOCATION:", "location:");
        assert_eq!(
            parse_ssdp_response(&lower),
            Some("192.168.1.57".to_string())
        );

        let other_device = "HTTP/1.1 200 OK\r\nLOCATION: http://192.168.1.1:5000/rootDesc.xml\r\nST: upnp:rootdevice\r\n\r\n";
        assert_eq!(parse_ssdp_response(other_device), None);

        let host_name = reply.replace("192.168.1.57", "evil.example");
        assert_eq!(parse_ssdp_response(&host_name), None);

        let no_location = "HTTP/1.1 200 OK\r\nST: urn:schemas-upnp-org:device:ZonePlayer:1\r\n\r\n";
        assert_eq!(parse_ssdp_response(no_location), None);
    }

    const DEVICE_DESCRIPTION: &str = r#"<?xml version="1.0" encoding="utf-8" ?>
<root xmlns="urn:schemas-upnp-org:device-1-0">
  <specVersion><major>1</major><minor>0</minor></specVersion>
  <device>
    <deviceType>urn:schemas-upnp-org:device:ZonePlayer:1</deviceType>
    <friendlyName>192.168.1.57 - Sonos One</friendlyName>
    <manufacturer>Sonos, Inc.</manufacturer>
    <modelNumber>S13</modelNumber>
    <modelName>Sonos One</modelName>
    <UDN>uuid:RINCON_347E5C0CF1E301400</UDN>
    <roomName>Kitchen &amp; Dining</roomName>
    <displayName>One</displayName>
    <deviceList>
      <device>
        <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
        <modelName>Sonos One Media Renderer</modelName>
        <UDN>uuid:RINCON_347E5C0CF1E301400_MR</UDN>
      </device>
    </deviceList>
  </device>
</root>"#;

    #[tokio::test]
    async fn describe_speaker_reads_room_and_model() {
        let server = TestServer::start(|request| {
            assert_eq!(request.path, "/xml/device_description.xml");
            Reply::new(200, DEVICE_DESCRIPTION)
        })
        .await;
        let speaker = describe_at(&server.url, "192.168.1.57").await.unwrap();
        assert_eq!(
            speaker,
            SonosSpeaker {
                uuid: "RINCON_347E5C0CF1E301400".to_string(),
                ip: "192.168.1.57".to_string(),
                room_name: "Kitchen & Dining".to_string(),
                model_name: "Sonos One".to_string(),
            }
        );
    }

    #[tokio::test]
    async fn describe_speaker_rejects_other_devices() {
        let server = TestServer::start(|request| match request.path.as_str() {
            "/xml/device_description.xml" => Reply::new(404, "nope"),
            _ => Reply::new(200, "<root><device><UDN>uuid:router</UDN></device></root>"),
        })
        .await;
        assert!(describe_at(&server.url, "192.168.1.1").await.is_err());
        assert!(parse_device_description(
            "<root><device><UDN>uuid:router</UDN></device></root>",
            "192.168.1.1"
        )
        .is_err());
    }

    fn png_bytes(width: u32, height: u32, colour_at: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let picture = image::RgbaImage::from_fn(width, height, |x, y| image::Rgba(colour_at(x, y)));
        let mut bytes = Vec::new();
        picture
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    #[tokio::test]
    async fn cover_is_downloaded_scaled_and_summarised() {
        const RED: [u8; 4] = [220, 30, 40, 255];
        const BLUE: [u8; 4] = [20, 40, 200, 255];
        const GREY: [u8; 4] = [128, 128, 128, 255];
        // Mostly grey, with a broad red band and a narrower blue one.
        let png = png_bytes(64, 32, |x, _| match x {
            0..=19 => RED,
            20..=29 => BLUE,
            _ => GREY,
        });
        let server = TestServer::start(move |request| match request.path.as_str() {
            "/cover.png" => Reply::new(200, png.clone()).header("Content-Type", "image/png"),
            "/broken.png" => Reply::new(200, "not an image"),
            _ => Reply::new(404, ""),
        })
        .await;

        let small = fetch_cover(&format!("{}/cover.png", server.url), 16)
            .await
            .unwrap();
        assert_eq!((small.width, small.height), (16, 8));
        assert_eq!(small.data.len(), 16 * 8 * 4);

        let full = fetch_cover(&format!("{}/cover.png", server.url), 300)
            .await
            .unwrap();
        assert_eq!((full.width, full.height), (64, 32));
        assert_eq!(&full.data[..4], &RED);

        let palette = palette_from_cover(&full);
        let close = |colour: [f32; 3], expected: [u8; 4]| {
            (0..3).all(|i| (colour[i] - f32::from(expected[i]) / 255.0).abs() < 0.02)
        };
        assert!(close(palette[0], RED), "{palette:?}");
        assert!(close(palette[1], BLUE), "{palette:?}");
        assert!(close(palette[2], GREY), "{palette:?}");

        assert!(fetch_cover(&format!("{}/broken.png", server.url), 300)
            .await
            .is_err());
        let missing = fetch_cover(&format!("{}/missing.png", server.url), 300)
            .await
            .unwrap_err();
        assert!(missing.to_string().contains("404"));
    }

    #[test]
    fn palette_copes_with_plain_and_empty_covers() {
        let plain = RgbaFrame::new(2, 2, [10, 200, 100, 255].repeat(4));
        let palette = palette_from_cover(&plain);
        assert!((palette[0][1] - 200.0 / 255.0).abs() < 0.01);
        assert!(palette[1][1] < palette[0][1]);
        assert!(palette[2][0] > palette[0][0]);

        let transparent = RgbaFrame::new(2, 2, vec![0; 16]);
        assert_eq!(palette_from_cover(&transparent), FALLBACK_PALETTE);
        let empty = RgbaFrame::new(0, 0, Vec::new());
        assert_eq!(palette_from_cover(&empty), FALLBACK_PALETTE);
        for colour in palette_from_cover(&plain) {
            assert!(colour.iter().all(|c| (0.0..=1.0).contains(c)));
        }
    }
}
