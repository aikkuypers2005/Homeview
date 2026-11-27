//! The one task that carries out what Settings asks of the system, and reports back.
//!
//! The app sends it [`SystemCommand`]s and hears [`SystemEvent`]s. It does one thing at a
//! time, which is what a single radio and a single program on disk need anyway.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::NaiveDateTime;
use homeview_i18n::{tr, trf};
use semver::Version;
use tokio::sync::mpsc;

use crate::device::{self, TimeZoneError};
use crate::power::{self, PowerAction, PowerError};
use crate::setup_page::{self, Page, ServingPage};
use crate::update::{
    self, InstallPaths, Offers, Progress, Release, UpdateClient, UpdateError, UpdateOutcome,
};
use crate::wifi::{self, Secret, SetupNetwork, Wifi, WifiError, WifiStatus};

/// The setup network closes by itself after this long.
const SETUP_NETWORK_LASTS: Duration = Duration::from_secs(10 * 60);
/// GitHub is asked for new releases this often.
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// ...and this soon again when it could not be asked (no network yet, say).
const CHECK_AGAIN_AFTER_FAILING: Duration = Duration::from_secs(15 * 60);
/// The first check waits this long after the start, for the network to come up.
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(60);

/// How long to wait before asking GitHub again, after a check that worked or one that did
/// not.
fn wait_before_next_check(worked: bool) -> Duration {
    if worked {
        CHECK_EVERY
    } else {
        CHECK_AGAIN_AFTER_FAILING
    }
}
/// A new version counts as working once it has been up this long.
const HEALTHY_AFTER: Duration = Duration::from_secs(60);

/// Where updates come from and how they are checked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateSettings {
    /// "owner/name" on GitHub. Empty means updates are not set up.
    pub repository: String,
    /// The public half of the key releases are signed with.
    pub public_key: String,
}

/// The public half of the signing key, as kept in the repository.
const KEY_IN_REPOSITORY: &str = include_str!("../../../deploy/update-key.pub");

/// The first of `candidates` that says anything.
fn first_given(candidates: &[&str]) -> String {
    candidates
        .iter()
        .map(|candidate| candidate.trim())
        .find(|candidate| !candidate.is_empty())
        .unwrap_or_default()
        .to_string()
}

impl UpdateSettings {
    /// What the settings file says, falling back on what was built into this program.
    ///
    /// The repository: the settings file, then the one the release was built from (the
    /// release workflow passes it in), then the `repository` line of `Cargo.toml`. The key:
    /// the settings file, then `deploy/update-key.pub` as it was when this was built.
    pub fn resolve(repository: &str, public_key: &str) -> Self {
        let from_cargo = update::repository_of(option_env!("CARGO_PKG_REPOSITORY").unwrap_or(""))
            .unwrap_or_default();
        Self {
            repository: first_given(&[
                repository,
                option_env!("HOMEVIEW_UPDATE_REPOSITORY").unwrap_or(""),
                &from_cargo,
            ]),
            public_key: first_given(&[
                update::key_line(public_key),
                update::key_line(KEY_IN_REPOSITORY),
            ]),
        }
    }
}

/// What the Software Update pane shows.
#[derive(Debug, Clone, PartialEq)]
pub struct UpdateStatus {
    /// The version that is running.
    pub running: String,
    /// A repository has been named.
    pub set_up: bool,
    /// This device can replace its own program (the Raspberry Pi can; a PC cannot).
    pub can_install: bool,
    pub checking: bool,
    /// When GitHub last answered, local time.
    pub last_checked: Option<NaiveDateTime>,
    pub offers: Offers,
    /// Why the last check or install failed, as a sentence.
    pub problem: Option<String>,
    /// The version being installed, and how far it has got.
    pub installing: Option<(String, Progress)>,
    /// The new version is in place and the program is about to restart.
    pub restarting: bool,
    /// How the last update ended, until it has been seen.
    pub outcome: Option<UpdateOutcome>,
}

impl UpdateStatus {
    pub fn new(running: &Version, settings: &UpdateSettings, can_install: bool) -> Self {
        Self {
            running: running.to_string(),
            set_up: !settings.repository.is_empty(),
            can_install,
            checking: false,
            last_checked: None,
            offers: Offers::default(),
            problem: None,
            installing: None,
            restarting: false,
            outcome: None,
        }
    }

    /// The release with this version among what is on offer.
    pub fn offered(&self, version: &str) -> Option<&Release> {
        [
            &self.offers.stable,
            &self.offers.experimental,
            &self.offers.back_to_stable,
        ]
        .into_iter()
        .flatten()
        .find(|release| release.version.to_string() == version)
    }
}

/// What the app can ask for.
#[derive(Debug, Clone)]
pub enum SystemCommand {
    /// Report the Wi-Fi status; `look_again` asks the radio for a fresh look first.
    WifiRefresh {
        look_again: bool,
    },
    WifiJoin {
        name: String,
        password: Option<Secret>,
        hidden: bool,
    },
    WifiForget(String),
    WifiSetEnabled(bool),
    OpenSetupNetwork,
    CloseSetupNetwork,
    /// Serve the page a phone uses to choose the display's network.
    OpenPhonePage,
    ClosePhonePage,
    CheckForUpdates,
    /// Install the offered release with this version.
    Install(String),
    /// The outcome of the last update has been shown.
    OutcomeSeen,
    Power(PowerAction),
    /// Set the Raspberry Pi's time zone, by its name ("Europe/Amsterdam").
    SetTimeZone(String),
}

/// What the app hears back.
#[derive(Debug, Clone, PartialEq)]
pub enum SystemEvent {
    Wifi(WifiStatus),
    /// The network being joined right now, if any.
    WifiJoining(Option<String>),
    WifiJoined(String),
    WifiFailed(WifiError),
    /// The setup network that is open, if any.
    SetupNetwork(Option<SetupNetwork>),
    /// The address of the phone page while it is being served, code included.
    PhonePage(Option<String>),
    Updates(UpdateStatus),
    PowerFailed(PowerError),
    /// The time zone is now the one named.
    TimeZoneSet(String),
    TimeZoneFailed(TimeZoneError),
}

/// A handle on the running task.
#[derive(Debug, Clone)]
pub struct SystemService {
    commands: mpsc::UnboundedSender<SystemCommand>,
}

impl SystemService {
    /// Starts the task. `sample` is for `--demo` and screenshots: pretend networks, pretend
    /// releases, nothing real is touched. `emit` is called with everything there is to
    /// report.
    pub fn spawn(
        wifi: Wifi,
        settings: UpdateSettings,
        running: Version,
        sample: bool,
        emit: impl Fn(SystemEvent) + Send + Sync + 'static,
    ) -> Self {
        let (commands, mut inbox) = mpsc::unbounded_channel();
        let to_self = commands.clone();
        let paths = std::env::current_exe()
            .map(|program| InstallPaths::beside(&program))
            .unwrap_or_else(|_| InstallPaths::beside(&PathBuf::from("homeview")));
        let mut worker = Worker {
            updates: UpdateStatus::new(&running, &settings, sample || update::can_install_here()),
            client: UpdateClient::new(&settings.repository, &running),
            wifi,
            settings,
            started_as: running.clone(),
            running,
            sample,
            paths,
            setup_network: None,
            known_networks: Vec::new(),
            phone_page: None,
            to_self,
            next_check: Instant::now() + FIRST_CHECK_AFTER,
            started: Instant::now(),
            confirmed: false,
            emit: Box::new(emit),
        };
        tokio::spawn(async move {
            worker.start().await;
            let mut minute = tokio::time::interval(Duration::from_secs(60));
            minute.tick().await;
            loop {
                tokio::select! {
                    command = inbox.recv() => match command {
                        Some(command) => worker.handle(command).await,
                        None => break,
                    },
                    _ = minute.tick() => worker.every_minute().await,
                }
            }
        });
        Self { commands }
    }

    pub fn send(&self, command: SystemCommand) {
        let _ = self.commands.send(command);
    }
}

struct Worker {
    wifi: Wifi,
    settings: UpdateSettings,
    client: UpdateClient,
    running: Version,
    /// The version the program started as; the sample releases are counted from it.
    started_as: Version,
    sample: bool,
    paths: InstallPaths,
    updates: UpdateStatus,
    /// The setup network that is open, and when it closes.
    setup_network: Option<(SetupNetwork, Instant)>,
    /// The networks last seen in range. While the setup network has the radio nothing can
    /// be seen, so the phone page offers these.
    known_networks: Vec<wifi::Network>,
    /// The phone page while it is being served.
    phone_page: Option<(Arc<Mutex<Page>>, ServingPage)>,
    /// For the phone page to ask this task to join a network.
    to_self: mpsc::UnboundedSender<SystemCommand>,
    /// When GitHub is next asked without anybody asking for it.
    next_check: Instant,
    started: Instant,
    /// The running version has been confirmed as working.
    confirmed: bool,
    emit: Box<dyn Fn(SystemEvent) + Send + Sync>,
}

/// The releases shown with `--demo`: one on each channel, each a step on from the version
/// the program started as, so there is always something to show.
fn sample_releases(started_as: &Version) -> Vec<Release> {
    let (major, minor) = (started_as.major, started_as.minor);
    let release = |version: String, name: String, notes: &str| {
        let version = Version::parse(&version).unwrap_or_else(|_| Version::new(0, 0, 0));
        Release {
            channel: update::channel_of(&version),
            name,
            notes: notes.to_string(),
            published: "2026-12-01T10:00:00Z".to_string(),
            asset: Some(update::Asset {
                url: String::new(),
                size: 11_800_000,
                checksum_url: Some(String::new()),
                signature_url: Some(String::new()),
            }),
            version,
        }
    };
    vec![
        release(
            format!("{major}.{}.0-beta.1", minor + 2),
            format!("Homeview {major}.{} beta 1", minor + 2),
            tr("Trying a new look for the Weather sky.\nA first version of scenes for the lights."),
        ),
        release(
            format!("{major}.{}.0", minor + 1),
            format!("Homeview {major}.{}", minor + 1),
            tr("Wi-Fi can be set up from Settings or from your phone.\nSoftware Update, with a Stable and an Experimental channel.\nA new logo."),
        ),
    ]
}

impl Worker {
    fn report_updates(&self) {
        (self.emit)(SystemEvent::Updates(self.updates.clone()));
    }

    async fn report_wifi(&mut self, look_again: bool) {
        match self.wifi.status(look_again).await {
            Ok(status) => {
                if !status.networks.is_empty() {
                    self.known_networks = status.networks.clone();
                    // The phone page offers the same networks the display sees.
                    if let Some((page, _)) = &self.phone_page {
                        if let Ok(mut page) = page.lock() {
                            page.networks = status.networks.clone();
                        }
                    }
                }
                (self.emit)(SystemEvent::Wifi(status));
            }
            Err(error) => (self.emit)(SystemEvent::WifiFailed(error)),
        }
    }

    /// Starts serving the phone page and reports its address.
    async fn open_phone_page(&mut self) {
        self.phone_page = None;
        let status = self.wifi.status(false).await.unwrap_or_default();
        let code = wifi::made_up_digits(6);
        let networks = if status.networks.is_empty() {
            self.known_networks.clone()
        } else {
            status.networks.clone()
        };
        let page = Arc::new(Mutex::new(Page::new(code.clone(), networks)));
        let to_self = self.to_self.clone();
        // The sample page takes any free port, so several demos can run side by side.
        let port = if self.sample { 0 } else { setup_page::PORT };
        let serving = setup_page::serve(Arc::clone(&page), port, move |wanted| {
            let _ = to_self.send(SystemCommand::WifiJoin {
                name: wanted.name,
                password: wanted.password,
                hidden: wanted.hidden,
            });
        })
        .await;
        match serving {
            Ok(serving) => {
                // On the setup network the display has a fixed address; otherwise the one
                // its own network gave it.
                let host = match &self.setup_network {
                    Some((network, _)) => network.address.clone(),
                    None => status
                        .address
                        .or_else(wifi::local_address)
                        .unwrap_or_else(|| "127.0.0.1".to_string()),
                };
                let address = format!("http://{host}:{}/?code={code}", serving.port);
                self.phone_page = Some((page, serving));
                (self.emit)(SystemEvent::PhonePage(Some(address)));
            }
            Err(error) => (self.emit)(SystemEvent::WifiFailed(WifiError::Other(trf!(
                "the phone page could not be opened ({error})",
                error = error
            )))),
        }
    }

    fn close_phone_page(&mut self) {
        if self.phone_page.take().is_some() {
            (self.emit)(SystemEvent::PhonePage(None));
        }
    }

    async fn start(&mut self) {
        // If the guard script had to put the old version back, say so.
        if !self.sample {
            self.updates.outcome = update::rolled_back(&self.paths);
        }
        self.report_updates();
        self.report_wifi(false).await;
    }

    async fn every_minute(&mut self) {
        // Up long enough: an update that was waiting to be confirmed has worked.
        if !self.confirmed && self.started.elapsed() >= HEALTHY_AFTER {
            self.confirmed = true;
            if !self.sample {
                if let Some(outcome) = update::confirm_healthy(&self.paths) {
                    self.updates.outcome = Some(outcome);
                    self.report_updates();
                }
            }
        }
        if self
            .setup_network
            .as_ref()
            .is_some_and(|(_, closes)| Instant::now() >= *closes)
        {
            self.close_setup_network().await;
        }
        let due = Instant::now() >= self.next_check;
        if due && self.updates.set_up && self.updates.installing.is_none() {
            self.check().await;
        }
    }

    async fn handle(&mut self, command: SystemCommand) {
        match command {
            SystemCommand::WifiRefresh { look_again } => self.report_wifi(look_again).await,
            SystemCommand::WifiJoin {
                name,
                password,
                hidden,
            } => self.join(name, password, hidden).await,
            SystemCommand::WifiForget(name) => {
                if let Err(error) = self.wifi.forget(&name).await {
                    (self.emit)(SystemEvent::WifiFailed(error));
                }
                self.report_wifi(false).await;
            }
            SystemCommand::WifiSetEnabled(on) => {
                if let Err(error) = self.wifi.set_enabled(on).await {
                    (self.emit)(SystemEvent::WifiFailed(error));
                }
                self.report_wifi(on).await;
            }
            SystemCommand::OpenSetupNetwork => self.open_setup_network().await,
            SystemCommand::CloseSetupNetwork => self.close_setup_network().await,
            SystemCommand::OpenPhonePage => self.open_phone_page().await,
            SystemCommand::ClosePhonePage => self.close_phone_page(),
            SystemCommand::CheckForUpdates => self.check().await,
            SystemCommand::Install(version) => self.install(&version).await,
            SystemCommand::OutcomeSeen => {
                self.updates.outcome = None;
                self.report_updates();
            }
            SystemCommand::Power(action) => {
                if self.sample {
                    return;
                }
                if let Err(error) = power::run(action).await {
                    (self.emit)(SystemEvent::PowerFailed(error));
                }
            }
            SystemCommand::SetTimeZone(name) => {
                // Checked here too, so the sample home refuses the same names the Pi would.
                if !device::valid_time_zone(&name) {
                    (self.emit)(SystemEvent::TimeZoneFailed(TimeZoneError::InvalidName));
                    return;
                }
                if self.sample {
                    (self.emit)(SystemEvent::TimeZoneSet(name));
                    return;
                }
                match device::set_time_zone(&name).await {
                    Ok(()) => (self.emit)(SystemEvent::TimeZoneSet(name)),
                    Err(error) => (self.emit)(SystemEvent::TimeZoneFailed(error)),
                }
            }
        }
    }

    async fn join(&mut self, name: String, password: Option<Secret>, hidden: bool) {
        (self.emit)(SystemEvent::WifiJoining(Some(name.clone())));
        let was_setting_up = self.setup_network.take().is_some();
        let result = self.wifi.join(&name, password.as_ref(), hidden).await;
        (self.emit)(SystemEvent::WifiJoining(None));
        match result {
            Ok(()) => {
                if was_setting_up {
                    // Joining took the radio from the setup network; tidy what is left.
                    let _ = self.wifi.close_setup_network().await;
                    (self.emit)(SystemEvent::SetupNetwork(None));
                }
                // The display is online: the phone page has done its work.
                self.close_phone_page();
                (self.emit)(SystemEvent::WifiJoined(name));
            }
            Err(error) => {
                if let Some((page, _)) = &self.phone_page {
                    if let Ok(mut page) = page.lock() {
                        page.problem = Some(error.to_string());
                    }
                }
                (self.emit)(SystemEvent::WifiFailed(error));
                if was_setting_up {
                    // Still not online: give the phone its way in again.
                    self.open_setup_network().await;
                }
            }
        }
        self.report_wifi(false).await;
    }

    async fn open_setup_network(&mut self) {
        match self.wifi.open_setup_network().await {
            Ok(network) => {
                self.setup_network = Some((network.clone(), Instant::now() + SETUP_NETWORK_LASTS));
                (self.emit)(SystemEvent::SetupNetwork(Some(network)));
            }
            Err(error) => (self.emit)(SystemEvent::WifiFailed(error)),
        }
    }

    async fn close_setup_network(&mut self) {
        if self.setup_network.take().is_some() {
            let _ = self.wifi.close_setup_network().await;
        }
        (self.emit)(SystemEvent::SetupNetwork(None));
        self.report_wifi(false).await;
    }

    async fn check(&mut self) {
        self.updates.checking = true;
        self.updates.problem = None;
        self.report_updates();
        let releases = if self.sample {
            Ok(sample_releases(&self.started_as))
        } else {
            self.client.releases().await
        };
        self.updates.checking = false;
        self.next_check = Instant::now() + wait_before_next_check(releases.is_ok());
        match releases {
            Ok(releases) => {
                self.updates.offers = update::offers(&self.running, &releases);
                self.updates.last_checked = Some(chrono::Local::now().naive_local());
            }
            Err(UpdateError::NotSetUp) => self.updates.set_up = false,
            Err(error) => self.updates.problem = Some(error.to_string()),
        }
        self.report_updates();
    }

    async fn install(&mut self, version: &str) {
        let Some(release) = self.updates.offered(version).cloned() else {
            return;
        };
        let label = release.version.to_string();
        self.updates.problem = None;
        self.updates.installing = Some((
            label.clone(),
            Progress::Downloading {
                received: 0,
                total: release.asset.as_ref().map_or(0, |asset| asset.size),
            },
        ));
        self.report_updates();

        let result = if self.sample {
            self.pretend_to_install(&label, &release).await
        } else if !update::can_install_here() {
            Err(UpdateError::NotOnThisComputer)
        } else {
            self.really_install(&label, &release).await
        };

        self.updates.installing = None;
        match result {
            Ok(()) => {
                self.updates.restarting = true;
                self.report_updates();
                if self.sample {
                    // The demo "restarts" into the new version without going anywhere.
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    self.updates.restarting = false;
                    self.updates.running = label.clone();
                    self.running = release.version.clone();
                    self.updates.offers =
                        update::offers(&self.running, &sample_releases(&self.started_as));
                    self.updates.outcome = Some(UpdateOutcome::Updated(label));
                    self.report_updates();
                } else {
                    // Leave the screen a moment to say so, then let the service start the
                    // new program.
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    std::process::exit(0);
                }
            }
            Err(error) => {
                let _ = std::fs::remove_file(&self.paths.incoming);
                self.updates.problem = Some(error.to_string());
                self.report_updates();
            }
        }
    }

    async fn really_install(&mut self, label: &str, release: &Release) -> Result<(), UpdateError> {
        let (progress, mut steps) = mpsc::unbounded_channel();
        let (client, key, incoming) = (
            self.client.clone(),
            self.settings.public_key.clone(),
            self.paths.incoming.clone(),
        );
        let download = client.download(release, &key, &incoming, move |step| {
            let _ = progress.send(step);
        });
        tokio::pin!(download);
        // Pass progress on while the download runs, at most a few times a second.
        let mut last_report = Instant::now();
        let result = loop {
            tokio::select! {
                result = &mut download => break result,
                Some(step) = steps.recv() => {
                    let milestone = !matches!(step, Progress::Downloading { .. });
                    if milestone || last_report.elapsed() >= Duration::from_millis(200) {
                        last_report = Instant::now();
                        self.updates.installing = Some((label.to_string(), step));
                        self.report_updates();
                    }
                }
            }
        };
        result?;
        self.updates.installing = Some((label.to_string(), Progress::Installing));
        self.report_updates();
        update::install(&self.paths, &self.running, &release.version)
    }

    async fn pretend_to_install(
        &mut self,
        label: &str,
        release: &Release,
    ) -> Result<(), UpdateError> {
        let total = release.asset.as_ref().map_or(1, |asset| asset.size.max(1));
        for step in 1..=12_u64 {
            tokio::time::sleep(Duration::from_millis(220)).await;
            self.updates.installing = Some((
                label.to_string(),
                Progress::Downloading {
                    received: total * step / 12,
                    total,
                },
            ));
            self.report_updates();
        }
        for step in [Progress::Verifying, Progress::Installing] {
            self.updates.installing = Some((label.to_string(), step));
            self.report_updates();
            tokio::time::sleep(Duration::from_millis(900)).await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::update::Channel;

    /// Starts the service on pretend networks and releases, collecting what it reports.
    fn started() -> (SystemService, Arc<Mutex<Vec<SystemEvent>>>) {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&heard);
        let service = SystemService::spawn(
            Wifi::for_this_device(true),
            UpdateSettings {
                repository: "someone/homeview".into(),
                public_key: String::new(),
            },
            Version::new(0, 1, 0),
            true,
            move |event| sink.lock().unwrap().push(event),
        );
        (service, heard)
    }

    /// Waits until something reported satisfies `found`, and returns it.
    async fn heard<T>(
        events: &Arc<Mutex<Vec<SystemEvent>>>,
        found: impl Fn(&SystemEvent) -> Option<T>,
    ) -> T {
        for _ in 0..400 {
            if let Some(value) = events.lock().unwrap().iter().rev().find_map(&found) {
                return value;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!(
            "the service never reported it: {:?}",
            events.lock().unwrap()
        );
    }

    #[tokio::test]
    async fn it_reports_wifi_at_start_and_after_every_change() {
        let (service, events) = started();
        let first = heard(&events, |event| match event {
            SystemEvent::Wifi(status) => Some(status.clone()),
            _ => None,
        })
        .await;
        assert_eq!(first.connected().unwrap().name, "Kuypers Home");

        service.send(SystemCommand::WifiJoin {
            name: "Kuypers Guests".into(),
            password: Some(Secret::new("not-the-one")),
            hidden: false,
        });
        heard(&events, |event| {
            (*event == SystemEvent::WifiFailed(WifiError::WrongPassword)).then_some(())
        })
        .await;

        service.send(SystemCommand::WifiJoin {
            name: "Kuypers Guests".into(),
            password: Some(Secret::new("welcome-in")),
            hidden: false,
        });
        heard(&events, |event| {
            (*event == SystemEvent::WifiJoined("Kuypers Guests".into())).then_some(())
        })
        .await;
        heard(&events, |event| match event {
            SystemEvent::Wifi(status) => status
                .connected()
                .is_some_and(|network| network.name == "Kuypers Guests")
                .then_some(()),
            _ => None,
        })
        .await;
    }

    #[tokio::test]
    async fn a_failed_join_from_the_phone_reopens_the_setup_network() {
        let (service, events) = started();
        service.send(SystemCommand::OpenSetupNetwork);
        let first = heard(&events, |event| match event {
            SystemEvent::SetupNetwork(Some(network)) => Some(network.clone()),
            _ => None,
        })
        .await;
        assert_eq!(first.name, crate::wifi::SETUP_NETWORK_NAME);

        service.send(SystemCommand::WifiJoin {
            name: "Kuypers Home".into(),
            password: Some(Secret::new("wrong-wrong")),
            hidden: false,
        });
        heard(&events, |event| {
            (*event == SystemEvent::WifiFailed(WifiError::WrongPassword)).then_some(())
        })
        .await;
        // A setup network is open again after the failure.
        let count = |events: &Arc<Mutex<Vec<SystemEvent>>>| {
            events
                .lock()
                .unwrap()
                .iter()
                .filter(|event| matches!(event, SystemEvent::SetupNetwork(Some(_))))
                .count()
        };
        for _ in 0..200 {
            if count(&events) >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(count(&events), 2);

        // The right password: online, and the setup network is reported closed.
        service.send(SystemCommand::WifiJoin {
            name: "Kuypers Home".into(),
            password: Some(Secret::new("sample-password")),
            hidden: false,
        });
        heard(&events, |event| {
            (*event == SystemEvent::WifiJoined("Kuypers Home".into())).then_some(())
        })
        .await;
        assert!(events
            .lock()
            .unwrap()
            .contains(&SystemEvent::SetupNetwork(None)));
    }

    #[tokio::test]
    async fn checking_offers_each_channel_and_installing_ends_on_the_new_version() {
        let (service, events) = started();
        service.send(SystemCommand::CheckForUpdates);
        let offered = heard(&events, |event| match event {
            SystemEvent::Updates(status) if status.offers.stable.is_some() => Some(status.clone()),
            _ => None,
        })
        .await;
        assert_eq!(offered.running, "0.1.0");
        assert!(offered.set_up && offered.can_install && !offered.checking);
        assert!(offered.last_checked.is_some());
        let stable = offered.offers.stable.clone().unwrap();
        let experimental = offered.offers.experimental.clone().unwrap();
        assert_eq!(
            (stable.channel, experimental.channel),
            (Channel::Stable, Channel::Experimental)
        );
        assert_eq!(offered.offered("0.2.0"), Some(&stable));
        assert_eq!(offered.offered("9.9.9"), None);

        // Asking for a version that is not on offer does nothing.
        service.send(SystemCommand::Install("9.9.9".into()));
        service.send(SystemCommand::Install("0.2.0".into()));
        let done = heard(&events, |event| match event {
            SystemEvent::Updates(status) if status.outcome.is_some() => Some(status.clone()),
            _ => None,
        })
        .await;
        assert_eq!(done.running, "0.2.0");
        assert_eq!(done.outcome, Some(UpdateOutcome::Updated("0.2.0".into())));
        assert_eq!(done.offers.stable, None, "nothing newer on Stable any more");
        assert!(done.offers.experimental.is_some());
        assert!(done.installing.is_none() && !done.restarting);

        // On the way there it downloaded, verified, installed and said it would restart.
        let all = events.lock().unwrap().clone();
        let saw = |wanted: fn(&UpdateStatus) -> bool| {
            all.iter()
                .any(|event| matches!(event, SystemEvent::Updates(status) if wanted(status)))
        };
        assert!(saw(
            |s| matches!(s.installing, Some((_, Progress::Downloading { received, total })) if received == total)
        ));
        assert!(saw(|s| matches!(
            s.installing,
            Some((_, Progress::Verifying))
        )));
        assert!(saw(|s| matches!(
            s.installing,
            Some((_, Progress::Installing))
        )));
        assert!(saw(|s| s.restarting));

        service.send(SystemCommand::OutcomeSeen);
        heard(&events, |event| match event {
            SystemEvent::Updates(status) => {
                (status.outcome.is_none() && status.running == "0.2.0").then_some(())
            }
            _ => None,
        })
        .await;
    }

    #[tokio::test]
    async fn a_phone_can_choose_the_network_through_the_page() {
        let (service, events) = started();
        service.send(SystemCommand::OpenSetupNetwork);
        service.send(SystemCommand::OpenPhonePage);
        let address = heard(&events, |event| match event {
            SystemEvent::PhonePage(Some(address)) => Some(address.clone()),
            _ => None,
        })
        .await;
        // On the setup network the page is at the display's fixed address there.
        assert!(address.starts_with(&format!("http://{}:", wifi::SETUP_NETWORK_ADDRESS)));
        let (port_and_code, code) = (
            address.rsplit(':').next().unwrap().to_string(),
            address.rsplit('=').next().unwrap().to_string(),
        );
        let port = port_and_code.split('/').next().unwrap();
        let reachable = format!("http://127.0.0.1:{port}");
        let http = reqwest::Client::new();

        // A wrong password from the phone: the display says why, and so does the page.
        let post = |password: &'static str| {
            http.post(format!("{reachable}/join"))
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body(format!(
                    "code={code}&network=Kuypers+Home&other=&password={password}"
                ))
                .send()
        };
        assert_eq!(post("wrong-wrong").await.unwrap().status(), 200);
        heard(&events, |event| {
            (*event == SystemEvent::WifiFailed(WifiError::WrongPassword)).then_some(())
        })
        .await;
        let form = http
            .get(format!("{reachable}/?code={code}"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(form.contains("That password is not right"), "{form}");
        // The setup network has the radio, so the page lists what was in range before.
        assert!(form.contains("Kuypers Guests"), "{form}");

        // The right one: the display joins, and the page closes.
        assert_eq!(post("sample-password").await.unwrap().status(), 200);
        heard(&events, |event| {
            (*event == SystemEvent::WifiJoined("Kuypers Home".into())).then_some(())
        })
        .await;
        heard(&events, |event| {
            (*event == SystemEvent::PhonePage(None)).then_some(())
        })
        .await;
    }

    #[test]
    fn a_check_that_failed_is_tried_again_much_sooner_than_one_that_worked() {
        assert_eq!(wait_before_next_check(true), Duration::from_secs(24 * 3600));
        assert_eq!(wait_before_next_check(false), Duration::from_secs(15 * 60));
        // Often enough to catch the network coming up, seldom enough for GitHub, which
        // answers sixty questions an hour from one address.
        assert!(3600 / wait_before_next_check(false).as_secs() < 60);
    }

    #[test]
    fn settings_fall_back_on_what_was_built_in() {
        // What the settings file says wins, tidied.
        let given = UpdateSettings::resolve(" someone/homeview ", "# mine\n KEY \n");
        assert_eq!(
            (given.repository.as_str(), given.public_key.as_str()),
            ("someone/homeview", "KEY")
        );
        // Otherwise the first thing that says anything.
        assert_eq!(first_given(&["", "  ", " b ", "c"]), "b");
        assert_eq!(first_given(&["", ""]), "");
        // The key built in is the one in the repository's key file, or none.
        assert_eq!(
            UpdateSettings::resolve("", "").public_key,
            update::key_line(KEY_IN_REPOSITORY)
        );

        // With no repository named anywhere, updates are not set up.
        let nowhere = UpdateSettings::default();
        let status = UpdateStatus::new(&Version::new(0, 1, 0), &nowhere, false);
        assert!(!status.set_up && !status.can_install);
    }

    #[tokio::test]
    async fn sample_service_pretends_valid_time_zones_worked_and_refuses_invalid_ones() {
        let (service, events) = started();

        service.send(SystemCommand::SetTimeZone("../etc/passwd".into()));
        heard(&events, |event| {
            (*event == SystemEvent::TimeZoneFailed(TimeZoneError::InvalidName)).then_some(())
        })
        .await;

        service.send(SystemCommand::SetTimeZone("Europe/Amsterdam".into()));
        heard(&events, |event| {
            (*event == SystemEvent::TimeZoneSet("Europe/Amsterdam".into())).then_some(())
        })
        .await;
    }
}
