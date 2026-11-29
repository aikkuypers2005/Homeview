//! Settings that reach the system: Wi-Fi, software updates, power, and what the display is
//! called. The work itself is done by the task in `homeview-system`; this is the part of
//! the app that asks it and shows what it reports.

use std::time::{Duration, Instant};

use chrono::{Local, NaiveDateTime};
use homeview_core::prefs_store::PersistedPrefs;
use homeview_core::qr_portal::render_qr_rgba;
use homeview_system::device::{self, FoundSensor};
use homeview_system::power::PowerAction;
use homeview_system::service::{SystemCommand, SystemEvent, SystemService, UpdateStatus};
use homeview_system::update::{self, AutomaticUpdates, Channel};
use homeview_system::wifi::{self, Secret, SetupNetwork, WifiStatus};
use iced::widget::image;

use homeview_i18n::tr;

use super::{ActiveModal, ActiveScreen, HomeviewApp, Page, SetupStep, TimeZone, Toast};
use crate::motion::clock;
use crate::views::keyboard::{KeyboardState, KeyboardTarget};
use crate::views::settings_screen::SettingsPane;

/// The Wi-Fi list is looked at afresh this often while its pane is showing.
const WIFI_LOOK_EVERY: Duration = Duration::from_secs(10);
/// How times are written in the saved settings.
const SAVED_TIME: &str = "%Y-%m-%dT%H:%M:%S";
/// Side of a QR code picture in pixels.
const QR_PIXELS: u32 = 440;

/// What Settings can ask of the system.
#[derive(Debug, Clone)]
pub enum SystemMessage {
    WifiSetEnabled(bool),
    /// A network in the list was tapped.
    WifiChoose(String),
    /// "Other…": a network that does not announce its name.
    WifiOther,
    WifiNameTyped(String),
    WifiPasswordTyped(String),
    WifiTogglePasswordShown,
    /// Join, in the password card.
    WifiJoin,
    WifiForget(String),
    /// "Set Up from Your Phone".
    WifiPhoneSetup,
    UpdateTab(Channel),
    CheckForUpdates,
    /// Install the offered version with this number.
    Install(String),
    SetAutomaticUpdates(bool),
    /// "Later", when asked about an update.
    UpdateLater,
    /// The note about how the last update ended has been read.
    OutcomeSeen,
    OpenSoftwareUpdate,
    NameTyped(String),
    /// Restart or Shut Down was tapped: ask first.
    AskPower(PowerAction),
    ConfirmPower(PowerAction),
    ChooseRoomSensor(Option<String>),
}

/// What is being typed into the Wi-Fi password card.
#[derive(Clone, Default)]
pub struct WifiEntry {
    /// The network picked from the list; `None` for "Other…", where the name is typed too.
    pub network: Option<String>,
    pub name: String,
    pub password: String,
    /// Show the password as typed instead of as dots.
    pub shown: bool,
    /// When the last character of the password was typed, on the animation clock (so a
    /// scripted picture run sees the same moment every time; otherwise the real time).
    pub typed_at: Option<Instant>,
}

impl WifiEntry {
    /// The password has been changed by typing.
    pub fn typed(&mut self, password: String) {
        self.password = password;
        self.typed_at = Some(clock::instant());
    }

    /// The last character stays readable for a moment after it is typed, as on a phone.
    pub fn reveal_last(&self) -> bool {
        self.typed_at.is_some_and(|at| {
            clock::instant().saturating_duration_since(at) < Duration::from_millis(1500)
        })
    }
}

/// Everything the system panes and cards draw from.
pub struct SystemUi {
    pub service: SystemService,
    pub wifi: WifiStatus,
    /// The network being joined right now.
    pub joining: Option<String>,
    /// Why the last Wi-Fi request failed, as a sentence.
    pub wifi_problem: Option<String>,
    pub entry: WifiEntry,
    pub setup_network: Option<SetupNetwork>,
    /// QR code that makes a phone join the setup network.
    pub join_qr: Option<image::Handle>,
    /// The phone page's address, and the QR code that opens it.
    pub page_address: Option<String>,
    pub page_qr: Option<image::Handle>,
    wifi_looked: Instant,

    pub updates: UpdateStatus,
    /// The tab showing in Software Update.
    pub tab: Channel,
    pub automatic: AutomaticUpdates,
    /// The Stable update that is waiting, and when it was first found.
    pub first_seen: Option<(String, String)>,
    /// The Stable version the display has already asked about.
    pub asked: Option<String>,
    pub install_hour: u32,

    /// What the display runs on ("Raspberry Pi 4 Model B").
    pub model: String,
    pub sensors: Vec<FoundSensor>,
    pub room_sensor: Option<String>,
}

fn qr_picture(text: &str) -> image::Handle {
    let frame = render_qr_rgba(text, QR_PIXELS);
    image::Handle::from_rgba(frame.width, frame.height, frame.data.as_ref().clone())
}

impl SystemUi {
    pub fn new(
        service: SystemService,
        updates: UpdateStatus,
        saved: &PersistedPrefs,
        install_hour: u32,
    ) -> Self {
        Self {
            service,
            wifi: WifiStatus::default(),
            joining: None,
            wifi_problem: None,
            entry: WifiEntry::default(),
            setup_network: None,
            join_qr: None,
            page_address: None,
            page_qr: None,
            wifi_looked: Instant::now(),
            updates,
            tab: Channel::Stable,
            automatic: saved.automatic_updates,
            first_seen: saved.update_first_seen.clone(),
            asked: saved.update_asked.clone(),
            install_hour,
            model: device::model(),
            sensors: device::temperature_sensors(),
            room_sensor: saved.room_sensor.clone(),
        }
    }

    /// The Stable version waiting to be installed, if there is one.
    pub fn waiting_update(&self) -> Option<String> {
        self.updates
            .offers
            .stable
            .as_ref()
            .map(|release| release.version.to_string())
    }

    /// True while a red badge belongs on Settings: a Stable update is waiting.
    pub fn badge(&self) -> bool {
        self.waiting_update().is_some()
    }

    /// Remembers when the waiting Stable update was first found, for the night install.
    fn note_offer(&mut self) {
        match self.waiting_update() {
            Some(version) => {
                let known = self
                    .first_seen
                    .as_ref()
                    .is_some_and(|(seen, _)| *seen == version);
                if !known {
                    let now = Local::now().naive_local().format(SAVED_TIME).to_string();
                    self.first_seen = Some((version, now));
                }
            }
            None => self.first_seen = None,
        }
    }

    /// True when the waiting update should install itself now.
    fn night_install_due(&self, idle: Duration) -> bool {
        let (Some(version), Some((seen_version, seen_at))) =
            (self.waiting_update(), self.first_seen.as_ref())
        else {
            return false;
        };
        let Ok(first_seen) = NaiveDateTime::parse_from_str(seen_at, SAVED_TIME) else {
            return false;
        };
        self.automatic.enabled()
            && *seen_version == version
            && self.updates.installing.is_none()
            && !self.updates.restarting
            && self.updates.can_install
            && update::night_install_due(
                first_seen,
                Local::now().naive_local(),
                idle,
                self.install_hour,
            )
    }
}

impl HomeviewApp {
    /// Takes in what the system task reports.
    pub(super) fn apply_system_event(&mut self, event: SystemEvent) {
        match event {
            SystemEvent::Wifi(status) => {
                // The address shown in Settings follows the network, and goes with it.
                self.prefs.lan_ip = status
                    .address
                    .clone()
                    .unwrap_or_else(|| "127.0.0.1".to_string());
                self.sys.wifi = status;
            }
            SystemEvent::WifiJoining(name) => {
                if name.is_some() {
                    self.sys.wifi_problem = None;
                }
                self.sys.joining = name;
            }
            SystemEvent::WifiJoined(_) => {
                self.sys.wifi_problem = None;
                // The password has done its work; do not keep it.
                self.sys.entry = WifiEntry::default();
                if matches!(
                    self.active_modal,
                    ActiveModal::WifiPassword | ActiveModal::WifiPhone
                ) {
                    self.osk.target = None;
                    self.close_modal();
                }
            }
            SystemEvent::WifiFailed(error) => self.sys.wifi_problem = Some(error.to_string()),
            SystemEvent::SetupNetwork(network) => {
                self.sys.join_qr = network.as_ref().map(|network| {
                    qr_picture(&wifi::qr_text(&network.name, Some(&network.password)))
                });
                self.sys.setup_network = network;
            }
            SystemEvent::PhonePage(address) => {
                self.sys.page_qr = address.as_deref().map(qr_picture);
                self.sys.page_address = address;
            }
            SystemEvent::Updates(status) => {
                // Scripted runs set update states themselves; ignore background worker reports so
                // neither startup nor periodic checks alter screenshots, filmstrips, or benchmarks.
                if !self.is_scripted() {
                    self.sys.updates = status;
                    self.sys.note_offer();
                }
            }
            SystemEvent::PowerFailed(error) => {
                self.tell(tr("That Did Not Work"), error.to_string())
            }
            // Only the Setup Assistant asks for a time zone, and it shows how that went.
            SystemEvent::TimeZoneSet(zone) => {
                if let Some(assistant) = self.assistant.as_mut() {
                    assistant.time_zone = Some(TimeZone::Set(zone));
                }
            }
            SystemEvent::TimeZoneFailed(error) => {
                tracing::warn!("Could not set time zone: {error}");
                if let Some(assistant) = self.assistant.as_mut() {
                    assistant.time_zone = Some(TimeZone::Failed(error.to_string()));
                }
            }
        }
    }

    /// Shows a banner.
    fn tell(&mut self, title: &str, message: String) {
        self.toast = Some(Toast::new(title.to_string(), message));
    }

    /// Once a second: keeps the Wi-Fi list fresh while it is showing, asks once about a new
    /// Stable version, and installs a waiting one in the night if that is switched on.
    pub(super) fn system_tick(&mut self) {
        let on_wifi_pane = (self.active_screen == ActiveScreen::Settings
            && self.settings_pane == SettingsPane::WifiNetwork)
            || self.setup_page() == Some(Page::Step(SetupStep::Wifi));
        if on_wifi_pane
            && self.sys.joining.is_none()
            && self.sys.setup_network.is_none()
            && self.sys.wifi_looked.elapsed() >= WIFI_LOOK_EVERY
        {
            self.sys.wifi_looked = Instant::now();
            self.sys
                .service
                .send(SystemCommand::WifiRefresh { look_again: true });
        }

        let Some(version) = self.sys.waiting_update() else {
            return;
        };
        let busy = self.sys.updates.installing.is_some() || self.sys.updates.restarting;
        // Never during setup: the question waits for the Home Screen.
        let at_rest = self.active_screen == ActiveScreen::Home
            && self.assistant.is_none()
            && matches!(self.active_modal, ActiveModal::None)
            && self.active_doorbell.is_none()
            && !self.backlight.is_dimmed();
        if !busy && at_rest && self.sys.asked.as_deref() != Some(version.as_str()) {
            self.sys.asked = Some(version.clone());
            self.open_modal(ActiveModal::UpdatePrompt);
        }
        if self.sys.night_install_due(self.backlight.idle_for()) {
            tracing::info!("Installing Homeview {version} in the night, as Automatic Updates asks");
            self.sys.service.send(SystemCommand::Install(version));
        }
    }

    /// A system card is being closed: tidy what it leaves behind.
    pub(super) fn system_card_closing(&mut self) {
        match self.active_modal {
            ActiveModal::WifiPassword => {
                self.sys.entry = WifiEntry::default();
                self.osk.target = None;
            }
            ActiveModal::WifiPhone => {
                self.sys.service.send(SystemCommand::ClosePhonePage);
                self.sys.service.send(SystemCommand::CloseSetupNetwork);
            }
            _ => {}
        }
    }

    pub(super) fn handle_system_message(&mut self, message: SystemMessage) {
        self.backlight.record_activity();
        let send = |app: &Self, command| app.sys.service.send(command);
        match message {
            SystemMessage::WifiSetEnabled(on) => send(self, SystemCommand::WifiSetEnabled(on)),
            SystemMessage::WifiChoose(name) => {
                let Some(network) = self
                    .sys
                    .wifi
                    .networks
                    .iter()
                    .find(|n| n.name == name)
                    .cloned()
                else {
                    return;
                };
                self.sys.wifi_problem = None;
                if network.in_use {
                    self.open_modal(ActiveModal::WifiDetails(name));
                } else if !network.secured {
                    send(
                        self,
                        SystemCommand::WifiJoin {
                            name,
                            password: None,
                            hidden: false,
                        },
                    );
                } else {
                    self.sys.entry = WifiEntry {
                        network: Some(name),
                        ..WifiEntry::default()
                    };
                    self.open_modal(ActiveModal::WifiPassword);
                    self.type_into(KeyboardTarget::WifiPassword);
                }
            }
            SystemMessage::WifiOther => {
                self.sys.wifi_problem = None;
                self.sys.entry = WifiEntry::default();
                self.open_modal(ActiveModal::WifiPassword);
                self.type_into(KeyboardTarget::WifiName);
            }
            SystemMessage::WifiNameTyped(name) => self.sys.entry.name = name,
            SystemMessage::WifiPasswordTyped(password) => self.sys.entry.typed(password),
            SystemMessage::WifiTogglePasswordShown => self.sys.entry.shown = !self.sys.entry.shown,
            SystemMessage::WifiJoin => {
                let entry = &self.sys.entry;
                let name = entry
                    .network
                    .clone()
                    .unwrap_or_else(|| entry.name.trim().to_string());
                if name.is_empty() || self.sys.joining.is_some() {
                    return;
                }
                let command = SystemCommand::WifiJoin {
                    name,
                    password: (!entry.password.is_empty())
                        .then(|| Secret::new(entry.password.clone())),
                    hidden: entry.network.is_none(),
                };
                self.osk.target = None;
                send(self, command);
            }
            SystemMessage::WifiForget(name) => {
                send(self, SystemCommand::WifiForget(name));
                self.close_modal();
            }
            SystemMessage::WifiPhoneSetup => {
                self.sys.wifi_problem = None;
                // With no network at all, the phone needs one to reach the display on.
                if !self.sys.wifi.online() {
                    send(self, SystemCommand::OpenSetupNetwork);
                }
                send(self, SystemCommand::OpenPhonePage);
                self.open_modal(ActiveModal::WifiPhone);
            }
            SystemMessage::UpdateTab(tab) => self.sys.tab = tab,
            SystemMessage::CheckForUpdates => send(self, SystemCommand::CheckForUpdates),
            SystemMessage::Install(version) => {
                if matches!(self.active_modal, ActiveModal::UpdatePrompt) {
                    self.close_modal();
                }
                // Show where it has got to.
                self.settings_pane = SettingsPane::SoftwareUpdate;
                self.active_screen = ActiveScreen::Settings;
                send(self, SystemCommand::Install(version));
            }
            SystemMessage::SetAutomaticUpdates(on) => {
                self.sys.automatic = AutomaticUpdates::chosen(on);
            }
            SystemMessage::UpdateLater => self.close_modal(),
            SystemMessage::OutcomeSeen => send(self, SystemCommand::OutcomeSeen),
            SystemMessage::OpenSoftwareUpdate => {
                self.settings_pane = SettingsPane::SoftwareUpdate;
                if !self.sys.updates.checking && self.sys.updates.installing.is_none() {
                    send(self, SystemCommand::CheckForUpdates);
                }
            }
            SystemMessage::NameTyped(name) => {
                self.prefs.device_name = name.chars().take(40).collect();
            }
            SystemMessage::AskPower(action) => self.open_modal(ActiveModal::ConfirmPower(action)),
            SystemMessage::ConfirmPower(action) => {
                self.close_modal();
                if self.is_demo() {
                    self.tell(
                        tr("Sample Home"),
                        tr("The sample home has nothing to restart or switch off.").to_string(),
                    );
                } else {
                    self.save_prefs_if_changed();
                    send(self, SystemCommand::Power(action));
                }
            }
            SystemMessage::ChooseRoomSensor(sensor) => self.sys.room_sensor = sensor,
        }
    }

    /// Opens the on-screen keyboard on `target`, where the on-screen keyboard is in use.
    pub(super) fn type_into(&mut self, target: KeyboardTarget) {
        if self.osk_enabled {
            self.osk = KeyboardState {
                target: Some(target),
                ..KeyboardState::default()
            };
        }
    }
}

// ---- States for the screenshot run -----------------------------------------------------------

/// A release as the screenshot run shows it.
fn pictured_release(version: &str, name: &str, notes: &str) -> update::Release {
    let version = semver::Version::parse(version).unwrap_or_else(|_| semver::Version::new(0, 0, 0));
    update::Release {
        channel: update::channel_of(&version),
        name: name.to_string(),
        notes: notes.to_string(),
        published: "2026-12-01T10:00:00Z".to_string(),
        asset: Some(update::Asset {
            url: String::new(),
            size: 11_800_000,
            checksum_url: None,
            signature_url: None,
        }),
        version,
    }
}

impl SystemUi {
    /// Puts Wi-Fi and updates in a known state: a Raspberry Pi on its home network, with
    /// updates set up and nothing waiting. Each screenshot stage starts from here.
    pub(super) fn reset_for_pictures(&mut self) {
        let network = |name: &str, signal, secured, in_use| wifi::Network {
            name: name.to_string(),
            signal,
            secured,
            in_use,
        };
        self.wifi = WifiStatus {
            manageable: true,
            has_radio: true,
            enabled: true,
            ethernet: false,
            address: Some("192.168.1.42".to_string()),
            networks: vec![
                network("Kuypers Home", 88, true, true),
                network("Kuypers Guests", 71, true, false),
                network("Ziggo7741", 46, true, false),
                network("Cafe Hoek Free WiFi", 28, false, false),
            ],
        };
        self.joining = None;
        self.wifi_problem = None;
        self.entry = WifiEntry::default();
        self.setup_network = None;
        self.join_qr = None;
        self.page_address = None;
        self.page_qr = None;
        self.updates.set_up = true;
        self.updates.can_install = true;
        self.updates.checking = false;
        self.updates.last_checked =
            chrono::NaiveDate::from_ymd_opt(2026, 12, 2).and_then(|day| day.and_hms_opt(9, 41, 0));
        self.updates.offers = update::Offers::default();
        self.updates.problem = None;
        self.updates.installing = None;
        self.updates.restarting = false;
        self.updates.outcome = None;
        self.tab = Channel::Stable;
        self.automatic = AutomaticUpdates::NotChosen;
        self.model = "Raspberry Pi 4 Model B".to_string();
    }

    /// A Stable and an Experimental version are on offer.
    pub(super) fn picture_offers(&mut self) {
        self.updates.offers = update::Offers {
            stable: Some(pictured_release(
                "0.2.0",
                "Homeview 0.2",
                "Wi-Fi can be set up from Settings or from your phone.\nSoftware Update, with a Stable and an Experimental channel.\nA new logo.",
            )),
            experimental: Some(pictured_release(
                "0.3.0-beta.1",
                "Homeview 0.3 beta 1",
                "Trying a new look for the Weather sky.\nA first version of scenes for the lights.",
            )),
            back_to_stable: None,
        };
    }

    /// The phone page is open. With `offline`, the display has no network and has opened its
    /// own setup network for the phone to join first.
    pub(super) fn picture_phone_setup(&mut self, offline: bool) {
        let host = if offline {
            let network = SetupNetwork {
                name: wifi::SETUP_NETWORK_NAME.to_string(),
                password: Secret::new("48203917"),
                address: wifi::SETUP_NETWORK_ADDRESS.to_string(),
            };
            self.join_qr = Some(qr_picture(&wifi::qr_text(
                &network.name,
                Some(&network.password),
            )));
            self.setup_network = Some(network);
            for network in &mut self.wifi.networks {
                network.in_use = false;
            }
            self.wifi.address = None;
            wifi::SETUP_NETWORK_ADDRESS
        } else {
            "192.168.1.42"
        };
        let address = format!("http://{host}:8901/?code=271828");
        self.page_qr = Some(qr_picture(&address));
        self.page_address = Some(address);
    }

    /// An install is part-way through its download.
    pub(super) fn picture_installing(&mut self) {
        self.picture_offers();
        self.updates.installing = Some((
            "0.2.0".to_string(),
            update::Progress::Downloading {
                received: 7_300_000,
                total: 11_800_000,
            },
        ));
    }
}

#[cfg(test)]
mod tests {
    use homeview_system::update::{channel_of, Offers, Release};
    use semver::Version;

    use super::*;

    fn stable(version: &str) -> Release {
        let version = Version::parse(version).unwrap();
        Release {
            channel: channel_of(&version),
            name: String::new(),
            notes: String::new(),
            published: String::new(),
            asset: None,
            version,
        }
    }

    fn ui() -> SystemUi {
        let service = SystemService::spawn(
            wifi::Wifi::for_this_device(true),
            Default::default(),
            Version::new(0, 1, 0),
            true,
            |_| {},
        );
        let updates = UpdateStatus::new(&Version::new(0, 1, 0), &Default::default(), true);
        SystemUi::new(service, updates, &PersistedPrefs::default(), 2)
    }

    /// Reads a QR code picture back, as a phone's camera would.
    fn read_back(text: &str) -> String {
        let frame = render_qr_rgba(text, QR_PIXELS);
        let (width, height) = (frame.width as usize, frame.height as usize);
        let pixels = frame.data.as_ref();
        let mut picture = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| {
            pixels[(y * width + x) * 4]
        });
        let codes = picture.detect_grids();
        assert_eq!(codes.len(), 1, "one code in the picture");
        codes[0].decode().expect("the code can be read").1
    }

    #[test]
    fn the_codes_on_the_phone_card_read_back_as_what_was_put_in() {
        // The code a phone joins the setup network with.
        let join = wifi::qr_text(wifi::SETUP_NETWORK_NAME, Some(&Secret::new("48203917")));
        assert!(join.starts_with("WIFI:"));
        assert_eq!(read_back(&join), join);
        // The code that opens the page, with its six digits.
        let page = format!("http://{}:8901/?code=271828", wifi::SETUP_NETWORK_ADDRESS);
        assert_eq!(read_back(&page), page);
    }

    #[tokio::test]
    async fn a_waiting_update_is_dated_once_and_forgotten_when_installed() {
        let mut ui = ui();
        assert!(!ui.badge());
        ui.updates.offers = Offers {
            stable: Some(stable("0.2.0")),
            ..Offers::default()
        };
        ui.note_offer();
        assert!(ui.badge());
        let (version, first) = ui.first_seen.clone().unwrap();
        assert_eq!(version, "0.2.0");

        // Seeing the same version again does not move the date.
        ui.first_seen = Some((version, "2026-12-01T15:00:00".to_string()));
        ui.note_offer();
        assert_eq!(ui.first_seen.as_ref().unwrap().1, "2026-12-01T15:00:00");
        assert_ne!(first, "", "the date is written in the saved form");

        // A newer one starts its own day of waiting.
        ui.updates.offers.stable = Some(stable("0.2.1"));
        ui.note_offer();
        assert_eq!(ui.first_seen.as_ref().unwrap().0, "0.2.1");

        // Installed: nothing waits.
        ui.updates.offers.stable = None;
        ui.note_offer();
        assert_eq!(ui.first_seen, None);
    }

    #[tokio::test]
    async fn nothing_installs_itself_unless_automatic_updates_is_on() {
        let mut ui = ui();
        ui.updates.offers.stable = Some(stable("0.2.0"));
        // Found long ago, the display untouched for an hour, and every hour is "night".
        ui.first_seen = Some(("0.2.0".to_string(), "2020-01-01T00:00:00".to_string()));
        ui.install_hour = Local::now()
            .naive_local()
            .format("%H")
            .to_string()
            .parse()
            .unwrap();
        let idle = Duration::from_secs(3600);

        assert_eq!(ui.automatic, AutomaticUpdates::NotChosen);
        assert_eq!(ui.night_install_due(idle), update::AUTOMATIC_BY_DEFAULT);
        ui.automatic = AutomaticUpdates::Off;
        assert!(!ui.night_install_due(idle));
        ui.automatic = AutomaticUpdates::On;
        assert!(ui.night_install_due(idle));

        // In use, on a computer that cannot install, or dated for another version: no.
        assert!(!ui.night_install_due(Duration::from_secs(30)));
        ui.updates.can_install = false;
        assert!(!ui.night_install_due(idle));
        ui.updates.can_install = true;
        ui.first_seen = Some(("0.1.9".to_string(), "2020-01-01T00:00:00".to_string()));
        assert!(!ui.night_install_due(idle));
    }
}
