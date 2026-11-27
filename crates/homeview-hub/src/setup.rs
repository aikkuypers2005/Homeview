//! Setting integrations up and removing them: searching the network, connecting to what was
//! found, and acting on forms sent from the phone setup page.

use std::collections::HashMap;
use std::time::Duration;

use homeview_audio::sonos::{self, SonosSpeaker};
use homeview_audio::spotify::{self, SpotifyClient, SpotifyProfile, SpotifyTokens};
use homeview_core::accounts::IntegrationApp;
use homeview_core::qr_portal::SPOTIFY_REDIRECT_URI;
use homeview_core::setup::{FoundDevice, LinkStatus, PortalReply, PortalRequest, SetupState};
use homeview_i18n::{tr, trf, trn};
use homeview_lighting::hue::{self, HueLinkError};
use homeview_lighting::wiz::{self, WizBulb};
use tokio::sync::oneshot;

use crate::audio::{to_stored, PendingLogin};
use crate::lights::{device_count_label, light_count_label};
use crate::{plain, Hub, HubMsg};

const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(4);
/// How long the owner has to press the button on the Hue Bridge.
const HUE_LINK_WINDOW_SECS: u32 = 30;
const HUE_LINK_RETRY: Duration = Duration::from_secs(2);
pub(crate) const DEFAULT_EUFY_URL: &str = "ws://127.0.0.1:3000";
/// How long to wait for the Eufy helper to answer before calling it unreachable.
const EUFY_CONNECT_TIMEOUT: Duration = Duration::from_secs(8);

type Reply = oneshot::Sender<PortalReply>;

pub(crate) enum SetupMsg {
    HueFound(Result<Vec<FoundDevice>, String>),
    /// The countdown while waiting for the bridge button.
    HueWaiting {
        bridge_name: String,
        seconds_left: u32,
    },
    HueLinked {
        address: String,
        bridge_name: String,
        result: Result<String, String>,
    },
    SonosFound(Result<Vec<SonosSpeaker>, String>),
    SonosDescribed {
        result: Result<SonosSpeaker, String>,
        reply: Option<Reply>,
    },
    WizFound(Result<Vec<WizBulb>, String>),
    EufyTimedOut,
    SpotifySignedIn {
        client_id: String,
        result: Result<(SpotifyTokens, SpotifyProfile), String>,
        reply: Reply,
    },
}

/// A connection attempt to the Eufy helper whose outcome is still awaited.
pub(crate) struct PendingEufy {
    reply: Option<Reply>,
}

fn done(heading: &str, detail: impl Into<String>) -> PortalReply {
    PortalReply::Done {
        heading: heading.to_string(),
        detail: detail.into(),
    }
}

fn failed(message: impl Into<String>) -> PortalReply {
    PortalReply::Failed {
        message: message.into(),
    }
}

/// Accepts "192.168.1.5", "192.168.1.5:1400" or "http://192.168.1.5/": returns the host part.
fn host_from_input(input: &str) -> Option<String> {
    let trimmed = input.trim();
    let without_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let host = without_scheme
        .split(['/', ':'])
        .next()
        .unwrap_or_default()
        .trim();
    let plausible = !host.is_empty()
        && host.len() <= 64
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    plausible.then(|| host.to_string())
}

/// Accepts "ws://host:3000", "host:3000" or "host": returns a ws:// address.
fn eufy_url_from_input(input: &str) -> Option<String> {
    let trimmed = input.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Some(DEFAULT_EUFY_URL.to_string());
    }
    let (scheme, rest) = match trimmed.split_once("://") {
        Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
        None => ("ws".to_string(), trimmed),
    };
    if scheme != "ws" && scheme != "wss" {
        return None;
    }
    let (host, port) = rest.split_once(':').unwrap_or((rest, "3000"));
    host_from_input(host)?;
    let port: u16 = port.parse().ok()?;
    Some(format!("{scheme}://{host}:{port}"))
}

/// Spotify client IDs are 32 hexadecimal characters.
fn is_client_id(text: &str) -> bool {
    text.len() == 32 && text.chars().all(|c| c.is_ascii_hexdigit())
}

impl Hub {
    /// Marks pp's search or connection attempt as finished. False means it was cancelled
    /// in the meantime, and its result must be ignored.
    fn take_setup_task(&mut self, app: IntegrationApp) -> bool {
        self.setup_tasks.remove(&app).is_some()
    }

    fn run_setup_task(&mut self, app: IntegrationApp, task: tokio::task::JoinHandle<()>) {
        if let Some(previous) = self.setup_tasks.insert(app, task) {
            previous.abort();
        }
    }

    // ---- Searching -----------------------------------------------------------------------

    pub(crate) fn start_discovery(&mut self, app: IntegrationApp) {
        match app {
            IntegrationApp::PhilipsHue => {
                self.set_setup(app, SetupState::Searching);
                let url = self.endpoints.hue_discovery_url.clone();
                let task = self.spawn_job(async move {
                    let found = hue::discover_bridges_at(&url, DISCOVERY_TIMEOUT)
                        .await
                        .map(|bridges| {
                            bridges
                                .into_iter()
                                .map(|b| FoundDevice {
                                    name: b.name.unwrap_or_else(|| "Hue Bridge".into()),
                                    detail: b.ip.clone(),
                                    address: b.ip,
                                    id: b.id,
                                })
                                .collect()
                        })
                        .map_err(|e| plain(&e));
                    HubMsg::Setup(SetupMsg::HueFound(found))
                });
                self.run_setup_task(app, task);
            }
            IntegrationApp::Sonos => {
                self.set_setup(app, SetupState::Searching);
                let task = self.spawn_job(async move {
                    let found = sonos::discover_speakers(DISCOVERY_TIMEOUT)
                        .await
                        .map_err(|e| plain(&e));
                    HubMsg::Setup(SetupMsg::SonosFound(found))
                });
                self.run_setup_task(app, task);
            }
            IntegrationApp::Wiz => {
                self.set_setup(app, SetupState::Searching);
                let broadcast = self.endpoints.wiz_broadcast.clone();
                let task = self.spawn_job(async move {
                    let found = wiz::discover_bulbs(&broadcast, DISCOVERY_TIMEOUT)
                        .await
                        .map_err(|e| plain(&e));
                    HubMsg::Setup(SetupMsg::WizFound(found))
                });
                self.run_setup_task(app, task);
            }
            IntegrationApp::Eufy => {
                self.begin_eufy_setup(self.endpoints.eufy_default_url.clone(), None);
            }
            // Spotify is signed in to from the phone; there is nothing to search for.
            IntegrationApp::Spotify => {}
        }
    }

    pub(crate) fn choose_device(&mut self, app: IntegrationApp, device: FoundDevice) {
        match app {
            IntegrationApp::PhilipsHue => self.begin_hue_link(device.address, device.name),
            IntegrationApp::Sonos => {
                self.connect_sonos(SonosSpeaker {
                    uuid: device.id,
                    ip: device.address,
                    room_name: device.name,
                    model_name: device.detail,
                });
            }
            _ => {}
        }
    }

    pub(crate) fn cancel_setup(&mut self, app: IntegrationApp) {
        if let Some(task) = self.setup_tasks.remove(&app) {
            task.abort();
        }
        if app == IntegrationApp::Eufy && self.eufy_setup.take().is_some() {
            self.restore_eufy();
        }
        self.set_setup(app, SetupState::Idle);
    }

    // ---- Philips Hue ---------------------------------------------------------------------

    /// Keeps asking the bridge for a key until the owner presses its button or time runs out.
    fn begin_hue_link(&mut self, address: String, bridge_name: String) {
        let app = IntegrationApp::PhilipsHue;
        self.set_setup(
            app,
            SetupState::WaitingForLinkButton {
                bridge_name: bridge_name.clone(),
                seconds_left: HUE_LINK_WINDOW_SECS,
            },
        );
        let base_url = self.endpoints.hue_base_url.clone();
        let tx = self.tx.clone();
        let task = self.spawn_job(async move {
            let started = tokio::time::Instant::now();
            let result = loop {
                let attempt = match &base_url {
                    Some(base) => hue::request_app_key_at(base, "panel").await,
                    None => hue::request_app_key(&address, "panel").await,
                };
                match attempt {
                    Ok(key) => break Ok(key),
                    Err(HueLinkError::LinkButtonNotPressed) => {}
                    Err(HueLinkError::Other(err)) => {
                        break Err(trf!(
                            "The Hue Bridge did not answer. {reason}",
                            reason = plain(&err)
                        ))
                    }
                }
                let elapsed = started.elapsed().as_secs() as u32;
                if elapsed >= HUE_LINK_WINDOW_SECS {
                    break Err(tr(
                        "The button on the Hue Bridge was not pressed in time. Try again.",
                    )
                    .into());
                }
                let _ = tx.send(HubMsg::Setup(SetupMsg::HueWaiting {
                    bridge_name: bridge_name.clone(),
                    seconds_left: HUE_LINK_WINDOW_SECS - elapsed,
                }));
                tokio::time::sleep(HUE_LINK_RETRY).await;
            };
            HubMsg::Setup(SetupMsg::HueLinked {
                address,
                bridge_name,
                result,
            })
        });
        self.run_setup_task(app, task);
    }

    // ---- Sonos ---------------------------------------------------------------------------

    fn connect_sonos(&mut self, speaker: SonosSpeaker) {
        self.stop_sonos();
        self.save_account(
            IntegrationApp::Sonos,
            speaker.room_name,
            speaker.ip,
            speaker.model_name,
        );
        self.set_setup(IntegrationApp::Sonos, SetupState::Idle);
        self.start_sonos();
    }

    // ---- Eufy ----------------------------------------------------------------------------

    fn begin_eufy_setup(&mut self, url: String, reply: Option<Reply>) {
        let app = IntegrationApp::Eufy;
        self.set_setup(
            app,
            SetupState::Connecting(trf!("Looking for the helper at {url}", url = url)),
        );
        self.eufy_setup = Some(PendingEufy { reply });
        self.eufy_setup_url = url.clone();
        self.connect_eufy(&url);
        let task = self.spawn_job(async move {
            tokio::time::sleep(EUFY_CONNECT_TIMEOUT).await;
            HubMsg::Setup(SetupMsg::EufyTimedOut)
        });
        self.run_setup_task(app, task);
    }

    /// After an attempt that did not work out: goes back to the helper that was set up before,
    /// if there was one.
    fn restore_eufy(&mut self) {
        self.disconnect_eufy();
        match self.account(IntegrationApp::Eufy) {
            Some(account) => self.connect_eufy(&account.account_id),
            None => self.set_link(IntegrationApp::Eufy, LinkStatus::NotSetUp),
        }
    }

    /// Called when the helper answers (with its device count) or cannot be reached.
    pub(crate) fn finish_eufy_setup(&mut self, outcome: Result<usize, String>) {
        let Some(pending) = self.eufy_setup.take() else {
            return;
        };
        let app = IntegrationApp::Eufy;
        if let Some(task) = self.setup_tasks.remove(&app) {
            task.abort();
        }
        match outcome {
            Ok(count) => {
                let url = self.eufy_setup_url.clone();
                self.save_account(app, "Eufy Security", url, device_count_label(count));
                self.set_setup(app, SetupState::Idle);
                if let Some(reply) = pending.reply {
                    let _ = reply.send(done(
                        tr("Connected"),
                        trn!(
                            count,
                            "The Eufy helper answered with {n} device.",
                            "The Eufy helper answered with {n} devices."
                        ),
                    ));
                }
            }
            Err(message) => {
                self.restore_eufy();
                self.set_setup(app, SetupState::Failed(message.clone()));
                if let Some(reply) = pending.reply {
                    let _ = reply.send(failed(message));
                }
            }
        }
    }

    // ---- Removing ------------------------------------------------------------------------

    pub(crate) fn sign_out(&mut self, app: IntegrationApp) {
        self.cancel_setup(app);
        match app {
            IntegrationApp::PhilipsHue => {
                self.secrets.hue_app_key = None;
                self.save_secrets();
                self.stop_hue();
            }
            IntegrationApp::Wiz => self.stop_wiz(),
            IntegrationApp::Sonos => self.stop_sonos(),
            IntegrationApp::Spotify => {
                // The client ID stays, so signing in again does not need it typed a second time.
                self.secrets.spotify_tokens = None;
                self.save_secrets();
                self.stop_spotify();
            }
            IntegrationApp::Eufy => self.disconnect_eufy(),
        }
        self.update_accounts(|store| {
            store.sign_out(app);
        });
        if app == IntegrationApp::Wiz {
            self.rebuild_wiz_lights();
        }
        self.set_link(app, LinkStatus::NotSetUp);
        // A fresh code, since the setup pane is shown again straight away.
        self.handle_command(homeview_core::events::HomeCommand::RefreshPairingQr { app });
    }

    /// Erase All Content and Settings: every family signed out, then every key and ID the
    /// hub keeps forgotten as well, including the Spotify Client ID signing out keeps.
    pub(crate) fn forget_everything(&mut self) {
        for app in IntegrationApp::ALL {
            self.sign_out(app);
        }
        self.secrets = Default::default();
        self.save_secrets();
    }
    // ---- Forms from the phone ------------------------------------------------------------

    pub(crate) fn handle_portal_request(&mut self, request: PortalRequest) {
        let PortalRequest { app, fields, reply } = request;
        let field = |name: &str| fields.get(name).map(|v| v.trim()).unwrap_or_default();
        match app {
            IntegrationApp::Sonos => match host_from_input(field("address")) {
                Some(host) => {
                    let base = self.endpoints.sonos_base_url.clone();
                    self.spawn_job(async move {
                        let result = match base {
                            // Stand-in speakers in tests have no port 1400 to describe.
                            Some(_) => Ok(SonosSpeaker {
                                uuid: String::new(),
                                ip: host,
                                room_name: tr("Speaker").into(),
                                model_name: String::new(),
                            }),
                            None => sonos::describe_speaker(&host).await.map_err(|_| {
                                trf!(
                                    "No Sonos speaker answered at {host}. Check the address.",
                                    host = host
                                )
                            }),
                        };
                        HubMsg::Setup(SetupMsg::SonosDescribed {
                            result,
                            reply: Some(reply),
                        })
                    });
                }
                None => {
                    let _ = reply.send(failed(tr(
                        "Type the speaker's IP address, like 192.168.1.60.",
                    )));
                }
            },
            IntegrationApp::PhilipsHue => match host_from_input(field("address")) {
                Some(host) => {
                    self.begin_hue_link(host, "Hue Bridge".into());
                    let _ = reply.send(done(
                        tr("Press the Button"),
                        tr("Press the round button on top of your Hue Bridge within 30 seconds. The display shows when it is connected."),
                    ));
                }
                None => {
                    let _ = reply.send(failed(tr(
                        "Type the bridge's IP address, like 192.168.1.50.",
                    )));
                }
            },
            IntegrationApp::Eufy => match eufy_url_from_input(field("address")) {
                Some(url) => self.begin_eufy_setup(url, Some(reply)),
                None => {
                    let _ = reply.send(failed(tr(
                        "Type the helper's address, like ws://127.0.0.1:3000.",
                    )));
                }
            },
            IntegrationApp::Wiz => {
                let renamed = self.rename_wiz_bulbs(&fields);
                let _ = reply.send(done(
                    tr("Saved"),
                    trn!(
                        renamed,
                        "{n} light updated on the display.",
                        "{n} lights updated on the display."
                    ),
                ));
            }
            IntegrationApp::Spotify => {
                if fields.contains_key("redirect") {
                    self.finish_spotify_login(field("redirect").to_string(), reply);
                } else {
                    let _ = reply.send(self.begin_spotify_login(field("client_id")));
                }
            }
        }
    }

    fn rename_wiz_bulbs(&mut self, fields: &HashMap<String, String>) -> usize {
        let clean = |value: Option<&String>| {
            value
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let mut renamed = 0;
        self.update_accounts(|store| {
            for bulb in &mut store.wiz_bulbs {
                let name = clean(fields.get(&format!("name_{}", bulb.mac)));
                let room = clean(fields.get(&format!("room_{}", bulb.mac)));
                if name.is_none() && room.is_none() {
                    continue;
                }
                if let Some(name) = name {
                    bulb.name = name;
                }
                if let Some(room) = room {
                    bulb.room = room;
                }
                renamed += 1;
            }
        });
        self.rebuild_wiz_lights();
        renamed
    }

    /// Step one of the Spotify sign-in: remember the client ID and hand back the sign-in link.
    fn begin_spotify_login(&mut self, typed_client_id: &str) -> PortalReply {
        let client_id = if typed_client_id.is_empty() {
            match &self.secrets.spotify_client_id {
                Some(saved) => saved.clone(),
                None => return failed(tr("Paste your Spotify client ID to continue.")),
            }
        } else if is_client_id(typed_client_id) {
            typed_client_id.to_ascii_lowercase()
        } else {
            return failed(tr(
                "That does not look like a client ID. It is 32 letters and digits, shown on your app's page at developer.spotify.com.",
            ));
        };

        let pkce = spotify::new_pkce_pair();
        let state = spotify::random_state();
        let authorize_url = if self.endpoints.spotify_accounts_url == "https://accounts.spotify.com"
        {
            spotify::authorize_url(&client_id, SPOTIFY_REDIRECT_URI, &pkce.challenge, &state)
        } else {
            // Tests: keep the same query but point at the stand-in.
            spotify::authorize_url(&client_id, SPOTIFY_REDIRECT_URI, &pkce.challenge, &state)
                .replacen(
                    "https://accounts.spotify.com",
                    &self.endpoints.spotify_accounts_url,
                    1,
                )
        };
        self.audio.login = Some(PendingLogin {
            client_id,
            verifier: pkce.verifier,
            state,
            authorize_url: authorize_url.clone(),
        });
        PortalReply::SpotifyLogin {
            authorize_url,
            error: None,
        }
    }

    /// Step two: turn the address Spotify redirected to into a signed-in account.
    fn finish_spotify_login(&mut self, pasted: String, reply: Reply) {
        let Some(login) = &self.audio.login else {
            let _ = reply.send(failed(tr(
                "The sign-in was started too long ago. Start again from the QR code.",
            )));
            return;
        };
        let retry = |message: String, authorize_url: &str| PortalReply::SpotifyLogin {
            authorize_url: authorize_url.to_string(),
            error: Some(message),
        };
        let code = match spotify::code_from_redirect(&pasted, &login.state) {
            Ok(code) => code,
            Err(err) => {
                let _ = reply.send(retry(
                    trf!(
                        "That address could not be used. Copy the whole address of the page Spotify sent you to. ({reason})",
                        reason = plain(&err)
                    ),
                    &login.authorize_url,
                ));
                return;
            }
        };

        let endpoints = self.spotify_endpoints();
        let client_id = login.client_id.clone();
        let verifier = login.verifier.clone();
        self.set_setup(
            IntegrationApp::Spotify,
            SetupState::Connecting(tr("Signing in to Spotify").into()),
        );
        self.spawn_job(async move {
            let sign_in = async {
                let tokens = spotify::exchange_code(
                    &endpoints,
                    &client_id,
                    &code,
                    SPOTIFY_REDIRECT_URI,
                    &verifier,
                )
                .await?;
                let client =
                    SpotifyClient::with_endpoints(client_id.clone(), tokens.clone(), endpoints);
                let profile = client.profile().await?;
                anyhow::Ok((client.tokens(), profile))
            };
            let result = sign_in.await.map_err(|e| plain(&e));
            HubMsg::Setup(SetupMsg::SpotifySignedIn {
                client_id,
                result,
                reply,
            })
        });
    }

    // ---- Results -------------------------------------------------------------------------

    pub(crate) fn on_setup_msg(&mut self, msg: SetupMsg) {
        match msg {
            SetupMsg::HueFound(result) => {
                let app = IntegrationApp::PhilipsHue;
                if !self.take_setup_task(app) {
                    return;
                }
                self.set_setup(
                    app,
                    match result {
                        Ok(found) if found.is_empty() => SetupState::NothingFound,
                        Ok(found) => SetupState::Found(found),
                        Err(reason) => SetupState::Failed(trf!(
                            "The search could not be completed. {reason}",
                            reason = reason
                        )),
                    },
                );
            }
            SetupMsg::HueWaiting {
                bridge_name,
                seconds_left,
            } => self.set_setup(
                IntegrationApp::PhilipsHue,
                SetupState::WaitingForLinkButton {
                    bridge_name,
                    seconds_left,
                },
            ),
            SetupMsg::HueLinked {
                address,
                bridge_name,
                result,
            } => {
                let app = IntegrationApp::PhilipsHue;
                if !self.take_setup_task(app) {
                    return;
                }
                match result {
                    Ok(key) => {
                        self.stop_hue();
                        self.secrets.hue_app_key = Some(key);
                        self.save_secrets();
                        self.save_account(app, bridge_name, address, tr("Connected"));
                        self.set_setup(app, SetupState::Idle);
                        self.start_hue();
                    }
                    Err(reason) => self.set_setup(app, SetupState::Failed(reason)),
                }
            }
            SetupMsg::SonosFound(result) => {
                let app = IntegrationApp::Sonos;
                if !self.take_setup_task(app) {
                    return;
                }
                self.set_setup(
                    app,
                    match result {
                        Ok(found) if found.is_empty() => SetupState::NothingFound,
                        Ok(found) => SetupState::Found(
                            found
                                .into_iter()
                                .map(|s| FoundDevice {
                                    id: s.uuid,
                                    name: s.room_name,
                                    address: s.ip,
                                    detail: s.model_name,
                                })
                                .collect(),
                        ),
                        Err(reason) => SetupState::Failed(trf!(
                            "The search could not be completed. {reason}",
                            reason = reason
                        )),
                    },
                );
            }
            SetupMsg::SonosDescribed { result, reply } => {
                let outcome = match result {
                    Ok(speaker) => {
                        let name = speaker.room_name.clone();
                        self.connect_sonos(speaker);
                        done(
                            tr("Connected"),
                            trf!("{name} is ready on the display.", name = name),
                        )
                    }
                    Err(message) => failed(message),
                };
                if let Some(reply) = reply {
                    let _ = reply.send(outcome);
                }
            }
            SetupMsg::WizFound(result) => {
                let app = IntegrationApp::Wiz;
                if !self.take_setup_task(app) {
                    return;
                }
                match result {
                    Ok(found) if found.is_empty() => {
                        self.set_setup(app, SetupState::NothingFound);
                    }
                    Ok(found) => {
                        self.remember_wiz_bulbs(&found);
                        let total = self.accounts_snapshot().wiz_bulbs.len();
                        self.save_account(
                            app,
                            tr("WiZ Lights"),
                            tr("This Wi-Fi network"),
                            light_count_label(total),
                        );
                        self.set_link(app, LinkStatus::Online);
                        self.set_setup(app, SetupState::Idle);
                    }
                    Err(reason) => self.set_setup(
                        app,
                        SetupState::Failed(trf!(
                            "The search could not be completed. {reason}",
                            reason = reason
                        )),
                    ),
                }
            }
            SetupMsg::EufyTimedOut => {
                self.setup_tasks.remove(&IntegrationApp::Eufy);
                self.finish_eufy_setup(Err(tr(
                    "No helper answered at that address. Check that eufy-security-ws is running.",
                )
                .into()));
            }
            SetupMsg::SpotifySignedIn {
                client_id,
                result,
                reply,
            } => {
                let app = IntegrationApp::Spotify;
                match result {
                    Ok((tokens, profile)) => {
                        self.stop_spotify();
                        self.secrets.spotify_client_id = Some(client_id);
                        self.secrets.spotify_tokens = Some(to_stored(&tokens));
                        self.save_secrets();
                        let plan = if profile.product == "premium" {
                            "Premium"
                        } else {
                            tr("Not Premium")
                        };
                        self.save_account(app, &profile.display_name, &profile.id, plan);
                        self.set_setup(app, SetupState::Idle);
                        self.start_spotify();
                        let detail = if profile.product == "premium" {
                            trf!("Signed in as {name}.", name = profile.display_name)
                        } else {
                            trf!(
                                "Signed in as {name}. Starting music from the display needs Spotify Premium.",
                                name = profile.display_name
                            )
                        };
                        let _ = reply.send(done(tr("Signed In"), detail));
                    }
                    Err(reason) => {
                        self.set_setup(app, SetupState::Idle);
                        let authorize_url = self
                            .audio
                            .login
                            .as_ref()
                            .map(|l| l.authorize_url.clone())
                            .unwrap_or_default();
                        let _ = reply.send(PortalReply::SpotifyLogin {
                            authorize_url,
                            error: Some(trf!(
                                "Spotify did not accept the sign-in. Tap the green button and try again. ({reason})",
                                reason = reason
                            )),
                        });
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_addresses_are_reduced_to_a_host() {
        assert_eq!(
            host_from_input(" 192.168.1.60 ").as_deref(),
            Some("192.168.1.60")
        );
        assert_eq!(
            host_from_input("192.168.1.60:1400").as_deref(),
            Some("192.168.1.60")
        );
        assert_eq!(
            host_from_input("http://192.168.1.60:1400/xml").as_deref(),
            Some("192.168.1.60")
        );
        assert_eq!(
            host_from_input("bridge.local").as_deref(),
            Some("bridge.local")
        );
        assert_eq!(host_from_input(""), None);
        assert_eq!(host_from_input("not an address"), None);
        assert_eq!(host_from_input("a/../b"), Some("a".into()));
    }

    #[test]
    fn eufy_addresses_get_a_scheme_and_port() {
        assert_eq!(eufy_url_from_input("").as_deref(), Some(DEFAULT_EUFY_URL));
        assert_eq!(
            eufy_url_from_input("192.168.1.9").as_deref(),
            Some("ws://192.168.1.9:3000")
        );
        assert_eq!(
            eufy_url_from_input("WS://pi.local:3100/").as_deref(),
            Some("ws://pi.local:3100")
        );
        assert_eq!(eufy_url_from_input("http://pi.local:3000"), None);
        assert_eq!(eufy_url_from_input("pi.local:notaport"), None);
    }

    #[test]
    fn client_ids_are_32_hex_characters() {
        assert!(is_client_id("0123456789abcdef0123456789ABCDEF"));
        assert!(!is_client_id("0123456789abcdef"));
        assert!(!is_client_id("0123456789abcdef0123456789abcdeg"));
    }
}
