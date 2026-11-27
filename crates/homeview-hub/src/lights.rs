//! Philips Hue and WiZ lights.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use homeview_core::accounts::{IntegrationApp, SavedWizBulb};
use homeview_core::events::HomeEvent;
use homeview_core::models::{LightBackend, LightChange, LightDevice};
use homeview_core::setup::LinkStatus;
use homeview_i18n::{tr, trf, trn};
use homeview_lighting::hue::HueBridgeClient;
use homeview_lighting::wiz::{self, WizBulb, WizPilot, WIZ_UDP_PORT};

use crate::{plain, Hub, HubMsg};

/// How often each kind of light is asked for its state.
const HUE_POLL_SECS: u64 = 5;
const WIZ_POLL_SECS: u64 = 10;
/// After a change is sent, what the light reports is ignored for this long. Lights take a moment
/// to settle, and showing the old value would make sliders jump back.
const SETTLE: Duration = Duration::from_secs(3);
const WIZ_TIMEOUT: Duration = Duration::from_millis(1500);
/// A WiZ bulb that has not answered this many checks in a row is shown as unreachable.
const WIZ_MISSES_BEFORE_UNREACHABLE: u8 = 2;

pub(crate) enum LightsMsg {
    HuePolled(Result<Vec<LightDevice>, String>),
    WizPolled(Vec<(String, Option<WizPilot>)>),
    /// A change finished sending; `Err` carries what went wrong.
    Sent {
        id: String,
        result: Result<(), String>,
    },
}

#[derive(Default)]
pub(crate) struct Lights {
    pub(crate) hue: Option<Arc<HueBridgeClient>>,
    hue_lights: Vec<LightDevice>,
    wiz_lights: Vec<LightDevice>,
    wiz_misses: HashMap<String, u8>,
    /// Changes waiting to be sent, merged per light so a dragged slider sends its latest value.
    pending: HashMap<String, LightChange>,
    /// Lights with a change on its way; the next one waits so they cannot overtake each other.
    in_flight: HashSet<String>,
    settle_until: HashMap<String, Instant>,
    hue_poll_running: bool,
    wiz_poll_running: bool,
}

/// Folds `newer` into `older`. Colour and colour temperature replace each other, and switching
/// off replaces everything (a queued brightness would otherwise switch the light back on).
fn merge_changes(older: LightChange, newer: LightChange) -> LightChange {
    if newer.on == Some(false) {
        return LightChange {
            on: Some(false),
            ..Default::default()
        };
    }
    let mut merged = LightChange {
        on: newer.on.or(older.on),
        brightness: newer.brightness.or(older.brightness),
        kelvin: newer.kelvin.or(older.kelvin),
        rgb: newer.rgb.or(older.rgb),
    };
    if newer.rgb.is_some() {
        merged.kelvin = None;
    } else if newer.kelvin.is_some() {
        merged.rgb = None;
    }
    merged
}

fn wiz_id(mac: &str) -> String {
    format!("wiz:{mac}")
}

fn wiz_addr(bulb: &SavedWizBulb) -> Option<SocketAddr> {
    bulb.ip
        .parse::<IpAddr>()
        .ok()
        .map(|ip| SocketAddr::new(ip, WIZ_UDP_PORT))
}

impl Hub {
    // ---- Starting and stopping -----------------------------------------------------------

    pub(crate) fn start_hue(&mut self) {
        let Some(account) = self.account(IntegrationApp::PhilipsHue) else {
            return;
        };
        let Some(key) = self.secrets.hue_app_key.clone() else {
            self.set_link(
                IntegrationApp::PhilipsHue,
                LinkStatus::Offline(
                    tr("The key for the Hue Bridge is missing. Remove Philips Hue and set it up again.")
                        .into(),
                ),
            );
            return;
        };
        let client = match &self.endpoints.hue_base_url {
            Some(base) => HueBridgeClient::with_base_url(base.clone(), key),
            None => HueBridgeClient::new(account.account_id.clone(), key),
        };
        match client {
            Ok(client) => {
                self.lights.hue = Some(Arc::new(client));
                self.set_link(IntegrationApp::PhilipsHue, LinkStatus::Connecting);
                self.poll_hue();
            }
            Err(err) => {
                self.set_link(IntegrationApp::PhilipsHue, LinkStatus::Offline(plain(&err)));
            }
        }
    }

    pub(crate) fn stop_hue(&mut self) {
        self.lights.hue = None;
        self.lights.hue_lights.clear();
        self.publish_lights();
    }

    pub(crate) fn start_wiz(&mut self) {
        if self.account(IntegrationApp::Wiz).is_none() {
            return;
        }
        self.set_link(IntegrationApp::Wiz, LinkStatus::Connecting);
        self.rebuild_wiz_lights();
        self.poll_wiz();
    }

    pub(crate) fn stop_wiz(&mut self) {
        self.lights.wiz_lights.clear();
        self.lights.wiz_misses.clear();
        self.publish_lights();
    }

    /// Rebuilds the WiZ part of the list from the saved bulbs, keeping each bulb's last known
    /// state. Called after bulbs are found or renamed.
    pub(crate) fn rebuild_wiz_lights(&mut self) {
        let saved = self.accounts_snapshot().wiz_bulbs;
        let previous: HashMap<String, LightDevice> = self
            .lights
            .wiz_lights
            .drain(..)
            .map(|light| (light.id.clone(), light))
            .collect();
        self.lights.wiz_lights = saved
            .iter()
            .map(|bulb| match previous.get(&wiz_id(&bulb.mac)) {
                Some(known) => LightDevice {
                    name: bulb.name.clone(),
                    room: bulb.room.clone(),
                    ..known.clone()
                },
                None => {
                    let mut light = wiz_light(bulb, &WizPilot::default());
                    // Not heard from yet.
                    light.reachable = false;
                    light
                }
            })
            .collect();
        self.publish_lights();
    }

    // ---- Commands ------------------------------------------------------------------------

    pub(crate) fn toggle_light(&mut self, id: &str) {
        let Some(on) = self.state.lights.iter().find(|l| l.id == id).map(|l| l.on) else {
            return;
        };
        self.change_light(
            id,
            LightChange {
                on: Some(!on),
                ..Default::default()
            },
        );
    }

    pub(crate) fn set_room_power(&mut self, room: &str, on: bool) {
        let ids: Vec<String> = self
            .state
            .lights
            .iter()
            .filter(|l| room == "All" || l.room == room)
            .map(|l| l.id.clone())
            .collect();
        for id in ids {
            self.change_light(
                &id,
                LightChange {
                    on: Some(on),
                    ..Default::default()
                },
            );
        }
    }

    /// Shows the change at once and queues it for the light.
    pub(crate) fn change_light(&mut self, id: &str, change: LightChange) {
        let lists = [&mut self.lights.hue_lights, &mut self.lights.wiz_lights];
        let Some(light) = lists
            .into_iter()
            .flat_map(|list| list.iter_mut())
            .find(|l| l.id == id)
        else {
            return;
        };
        change.apply_to(light);
        let queued = match self.lights.pending.remove(id) {
            Some(older) => merge_changes(older, change),
            None => change,
        };
        self.lights.pending.insert(id.to_string(), queued);
        self.lights
            .settle_until
            .insert(id.to_string(), Instant::now() + SETTLE);
        self.publish_lights();
    }

    /// Sends queued changes, at most one at a time per light.
    pub(crate) fn flush_lights(&mut self) {
        if self.lights.pending.is_empty() {
            return;
        }
        let ready: Vec<String> = self
            .lights
            .pending
            .keys()
            .filter(|id| !self.lights.in_flight.contains(*id))
            .cloned()
            .collect();
        let saved_bulbs = self.accounts_snapshot().wiz_bulbs;

        for id in ready {
            let Some(change) = self.lights.pending.remove(&id) else {
                continue;
            };
            if let Some(mac) = id.strip_prefix("wiz:") {
                let Some(addr) = saved_bulbs.iter().find(|b| b.mac == mac).and_then(wiz_addr)
                else {
                    continue;
                };
                self.lights.in_flight.insert(id.clone());
                self.spawn_job(async move {
                    let result = wiz::set_pilot(addr, change, WIZ_TIMEOUT)
                        .await
                        .map_err(|e| plain(&e));
                    HubMsg::Lights(LightsMsg::Sent { id, result })
                });
            } else if let Some(hue) = self.lights.hue.clone() {
                self.lights.in_flight.insert(id.clone());
                self.spawn_job(async move {
                    let result = hue.set_light(&id, change).await.map_err(|e| plain(&e));
                    HubMsg::Lights(LightsMsg::Sent { id, result })
                });
            }
        }
    }

    // ---- Keeping up to date --------------------------------------------------------------

    pub(crate) fn tick_lights(&mut self) {
        if self.uptime_secs % HUE_POLL_SECS == 0 {
            self.poll_hue();
        }
        if self.uptime_secs % WIZ_POLL_SECS == 0 {
            self.poll_wiz();
        }
    }

    fn poll_hue(&mut self) {
        let Some(hue) = self.lights.hue.clone() else {
            return;
        };
        if self.lights.hue_poll_running {
            return;
        }
        self.lights.hue_poll_running = true;
        self.spawn_job(async move {
            let result = hue.fetch_lights().await.map_err(|e| plain(&e));
            HubMsg::Lights(LightsMsg::HuePolled(result))
        });
    }

    fn poll_wiz(&mut self) {
        if self.lights.wiz_poll_running || self.account(IntegrationApp::Wiz).is_none() {
            return;
        }
        let bulbs = self.accounts_snapshot().wiz_bulbs;
        if bulbs.is_empty() {
            self.set_link(IntegrationApp::Wiz, LinkStatus::Online);
            return;
        }
        self.lights.wiz_poll_running = true;
        self.spawn_job(async move {
            let checks = bulbs.into_iter().map(|bulb| async move {
                let pilot = match wiz_addr(&bulb) {
                    Some(addr) => wiz::get_pilot(addr, WIZ_TIMEOUT).await.ok(),
                    None => None,
                };
                (bulb.mac, pilot)
            });
            let mut results = Vec::new();
            let mut set = tokio::task::JoinSet::new();
            for check in checks {
                set.spawn(check);
            }
            while let Some(Ok(result)) = set.join_next().await {
                results.push(result);
            }
            HubMsg::Lights(LightsMsg::WizPolled(results))
        });
    }

    pub(crate) fn on_lights_msg(&mut self, msg: LightsMsg) {
        match msg {
            LightsMsg::HuePolled(result) => {
                self.lights.hue_poll_running = false;
                if self.lights.hue.is_none() {
                    return;
                }
                match result {
                    Ok(polled) => {
                        let now = Instant::now();
                        let previous: HashMap<String, LightDevice> = self
                            .lights
                            .hue_lights
                            .drain(..)
                            .map(|light| (light.id.clone(), light))
                            .collect();
                        let count = polled.len();
                        self.lights.hue_lights = polled
                            .into_iter()
                            .map(|fresh| {
                                let settling = self
                                    .lights
                                    .settle_until
                                    .get(&fresh.id)
                                    .is_some_and(|until| *until > now);
                                match previous.get(&fresh.id) {
                                    Some(shown) if settling => LightDevice {
                                        name: fresh.name,
                                        room: fresh.room,
                                        reachable: fresh.reachable,
                                        ..shown.clone()
                                    },
                                    _ => fresh,
                                }
                            })
                            .collect();
                        self.set_link(IntegrationApp::PhilipsHue, LinkStatus::Online);
                        self.set_account_detail(
                            IntegrationApp::PhilipsHue,
                            light_count_label(count),
                        );
                        self.publish_lights();
                    }
                    Err(reason) => {
                        self.set_link(
                            IntegrationApp::PhilipsHue,
                            LinkStatus::Offline(trf!(
                                "The Hue Bridge did not answer. {reason}",
                                reason = reason
                            )),
                        );
                        for light in &mut self.lights.hue_lights {
                            light.reachable = false;
                        }
                        self.publish_lights();
                    }
                }
            }
            LightsMsg::WizPolled(results) => {
                self.lights.wiz_poll_running = false;
                if self.account(IntegrationApp::Wiz).is_none() {
                    return;
                }
                let now = Instant::now();
                let saved = self.accounts_snapshot().wiz_bulbs;
                let mut answered = 0;
                for (mac, pilot) in results {
                    let id = wiz_id(&mac);
                    let Some(bulb) = saved.iter().find(|b| b.mac == mac) else {
                        continue;
                    };
                    let Some(light) = self.lights.wiz_lights.iter_mut().find(|l| l.id == id) else {
                        continue;
                    };
                    match pilot {
                        Some(pilot) => {
                            answered += 1;
                            self.lights.wiz_misses.remove(&mac);
                            let settling = self
                                .lights
                                .settle_until
                                .get(&id)
                                .is_some_and(|until| *until > now);
                            if settling {
                                light.reachable = true;
                            } else {
                                *light = wiz_light(bulb, &pilot);
                            }
                        }
                        None => {
                            let misses = self.lights.wiz_misses.entry(mac).or_insert(0);
                            *misses = misses.saturating_add(1);
                            if *misses >= WIZ_MISSES_BEFORE_UNREACHABLE {
                                light.reachable = false;
                            }
                        }
                    }
                }
                // One missed answer is not yet a problem; the lights are only called
                // unreachable once every one of them has stayed silent.
                let all_silent = saved.iter().all(|bulb| {
                    self.lights.wiz_misses.get(&bulb.mac).copied().unwrap_or(0)
                        >= WIZ_MISSES_BEFORE_UNREACHABLE
                });
                if answered > 0 || saved.is_empty() {
                    self.set_link(IntegrationApp::Wiz, LinkStatus::Online);
                } else if all_silent {
                    self.set_link(
                        IntegrationApp::Wiz,
                        LinkStatus::Offline(tr("None of the WiZ lights answered.").into()),
                    );
                }
                self.publish_lights();
            }
            LightsMsg::Sent { id, result } => {
                self.lights.in_flight.remove(&id);
                if let Err(reason) = result {
                    let name = self
                        .state
                        .lights
                        .iter()
                        .find(|l| l.id == id)
                        .map(|l| l.name.clone())
                        .unwrap_or_else(|| tr("The light").into());
                    self.notice(
                        tr("Light did not respond"),
                        trf!(
                            "{name} could not be changed. {reason}",
                            name = name,
                            reason = reason
                        ),
                    );
                    // Show what the light is really doing again as soon as it is asked.
                    self.lights.settle_until.remove(&id);
                    if id.starts_with("wiz:") {
                        self.poll_wiz();
                    } else {
                        self.poll_hue();
                    }
                }
            }
        }
    }

    /// Records bulbs that a search found, keeping the names of ones already known.
    pub(crate) fn remember_wiz_bulbs(&mut self, found: &[WizBulb]) {
        self.update_accounts(|store| {
            for bulb in found {
                let ip = bulb.ip.to_string();
                match store.wiz_bulbs.iter_mut().find(|b| b.mac == bulb.mac) {
                    Some(known) => {
                        known.ip = ip;
                        if bulb.module_name.is_some() {
                            known.module_name = bulb.module_name.clone();
                        }
                    }
                    None => store.wiz_bulbs.push(SavedWizBulb {
                        mac: bulb.mac.clone(),
                        ip,
                        name: wiz::default_bulb_name(&bulb.mac),
                        room: homeview_lighting::hue::unassigned_room().to_string(),
                        module_name: bulb.module_name.clone(),
                    }),
                }
            }
        });
        self.rebuild_wiz_lights();
        // Use the state that came with the search answer straight away.
        let saved = self.accounts_snapshot().wiz_bulbs;
        for bulb in found {
            let id = wiz_id(&bulb.mac);
            if let (Some(saved), Some(light)) = (
                saved.iter().find(|b| b.mac == bulb.mac),
                self.lights.wiz_lights.iter_mut().find(|l| l.id == id),
            ) {
                *light = wiz_light(saved, &bulb.pilot);
            }
        }
        self.publish_lights();
    }

    fn publish_lights(&mut self) {
        let mut all = self.lights.hue_lights.clone();
        all.extend(self.lights.wiz_lights.iter().cloned());
        // Rooms in alphabetical order, then lights by name, so the list does not shuffle.
        all.sort_by(|a, b| {
            (a.room.to_lowercase(), a.name.to_lowercase())
                .cmp(&(b.room.to_lowercase(), b.name.to_lowercase()))
        });
        if all == self.state.lights {
            return;
        }
        self.state.lights = all.clone();
        self.publish(HomeEvent::LightsUpdated(all));
    }
}

/// The UI's view of a saved WiZ bulb in the given state.
fn wiz_light(bulb: &SavedWizBulb, pilot: &WizPilot) -> LightDevice {
    let ip = bulb
        .ip
        .parse::<IpAddr>()
        .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED));
    let as_found = WizBulb {
        mac: bulb.mac.clone(),
        ip,
        pilot: pilot.clone(),
        module_name: bulb.module_name.clone(),
    };
    let light = wiz::light_from_wiz(&as_found, &bulb.name, &bulb.room);
    debug_assert_eq!(light.backend, LightBackend::Wiz);
    light
}

pub(crate) fn light_count_label(count: usize) -> String {
    trn!(count, "{n} light", "{n} lights")
}

pub(crate) fn device_count_label(count: usize) -> String {
    trn!(count, "{n} device", "{n} devices")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merging_keeps_the_latest_value_and_one_colour_mode() {
        let brightness = LightChange {
            brightness: Some(40),
            ..Default::default()
        };
        let warm = LightChange {
            kelvin: Some(2700),
            ..Default::default()
        };
        let red = LightChange {
            rgb: Some([255, 0, 0]),
            ..Default::default()
        };

        let merged = merge_changes(merge_changes(brightness, warm), red);
        assert_eq!(merged.brightness, Some(40));
        assert_eq!(merged.rgb, Some([255, 0, 0]));
        assert_eq!(merged.kelvin, None, "colour replaces colour temperature");

        let back_to_white = merge_changes(merged, warm);
        assert_eq!(back_to_white.kelvin, Some(2700));
        assert_eq!(back_to_white.rgb, None);

        let dimmer = merge_changes(
            brightness,
            LightChange {
                brightness: Some(10),
                ..Default::default()
            },
        );
        assert_eq!(dimmer.brightness, Some(10));

        let off = merge_changes(
            dimmer,
            LightChange {
                on: Some(false),
                ..Default::default()
            },
        );
        assert_eq!(off.on, Some(false));
        assert_eq!(
            off.brightness, None,
            "switching off must not carry a brightness"
        );
    }
}
