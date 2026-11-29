//! The Setup Assistant: what it remembers while a new display is being set up, how it moves
//! from one step to the next, and what each of its choices does to the rest of the display.
//! The first half only decides, and is tested on its own; the second half (`impl
//! HomeviewApp`) carries the decisions out.

use homeview_core::accounts::{
    AccountStore, IntegrationApp, SystemPreferences, TempUnit, TextSize,
};
use homeview_core::events::HomeCommand;
use homeview_core::prefs_store::PersistedPrefs;
use homeview_core::region;
use homeview_core::setup::{FoundDevice, LinkStatus, SetupState};
use homeview_core::weather::SavedLocation;
use homeview_i18n::tr;
use homeview_system::service::SystemCommand;
use homeview_system::update::AutomaticUpdates;
use iced::Task;

use super::{ActiveModal, ActiveScreen, HomeviewApp, Message, SystemMessage};
use crate::motion::pager::Direction;
use crate::motion::{clock, tuning};
use crate::theme::UiAccessSettings;
use crate::views;
use crate::views::keyboard::{KeyboardState, KeyboardTarget};

/// The ten steps, in the order they come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupStep {
    Hello,
    Language,
    Appearance,
    Wifi,
    Privacy,
    Location,
    Name,
    Updates,
    Devices,
    Welcome,
}

impl SetupStep {
    pub const ALL: [Self; 10] = [
        Self::Hello,
        Self::Language,
        Self::Appearance,
        Self::Wifi,
        Self::Privacy,
        Self::Location,
        Self::Name,
        Self::Updates,
        Self::Devices,
        Self::Welcome,
    ];

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|step| *step == self)
            .unwrap_or_default()
    }

    pub fn next(self) -> Option<Self> {
        Self::ALL.get(self.index() + 1).copied()
    }

    pub fn previous(self) -> Option<Self> {
        self.index().checked_sub(1).map(|index| Self::ALL[index])
    }
}

/// One screen of the assistant: a step, or one device family's own setup, which is pushed
/// over "Add Your Devices" and goes back to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Step(SetupStep),
    Device(IntegrationApp),
}

impl Page {
    /// A number that names the page for the sideways push; different for every page.
    pub fn key(self) -> u64 {
        match self {
            Self::Step(step) => step.index() as u64,
            Self::Device(app) => {
                100 + IntegrationApp::ALL
                    .iter()
                    .position(|family| *family == app)
                    .unwrap_or_default() as u64
            }
        }
    }

    /// Where Back leads from here; `None` on Hello, which has no Back.
    pub fn back(self) -> Option<Self> {
        match self {
            Self::Step(step) => step.previous().map(Self::Step),
            Self::Device(_) => Some(Self::Step(SetupStep::Devices)),
        }
    }
}

/// The rooms offered on "Name This Display".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    LivingRoom,
    Kitchen,
    Hallway,
    Bedroom,
    Office,
    /// "Other…": a name typed by hand.
    Other,
}

impl Room {
    pub const ALL: [Self; 6] = [
        Self::LivingRoom,
        Self::Kitchen,
        Self::Hallway,
        Self::Bedroom,
        Self::Office,
        Self::Other,
    ];

    /// The room's name in the chosen language.
    pub fn name(self) -> &'static str {
        match self {
            Self::LivingRoom => tr("Living Room"),
            Self::Kitchen => tr("Kitchen"),
            Self::Hallway => tr("Hallway"),
            Self::Bedroom => tr("Bedroom"),
            Self::Office => tr("Office"),
            Self::Other => tr("Other…"),
        }
    }
}

/// What the display is called once its room is known: "Kitchen Homeview".
pub fn display_name(room: &str) -> String {
    homeview_i18n::trf!("{room} Homeview", room = room.trim())
}

/// Where asking the system for the city's time zone has got to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimeZone {
    Setting(String),
    Set(String),
    /// It could not be changed; the reason, as a sentence.
    Failed(String),
}

/// What the person has asked the assistant to do.
#[derive(Debug, Clone)]
pub enum SetupMessage {
    /// A tap anywhere on Hello.
    Begin,
    /// The filled button at the bottom of a step.
    Continue,
    Back,
    /// The sideways push between two pages has come to rest.
    Settled,
    ChooseLanguage(&'static str),
    ChooseTextSize(homeview_core::accounts::TextSize),
    /// "Continue Without Wi-Fi": asks first.
    AskSkipWifi,
    /// The question was answered with "Continue Without Wi-Fi".
    SkipWifi,
    CitySearch(String),
    ChooseCity(SavedLocation),
    /// "Set Up Later in Settings".
    Later,
    ChooseRoom(Room),
    RoomTyped(String),
    OpenDevice(IntegrationApp),
    GetStarted,
}

/// What the filled button does on the page showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    Go(Page),
    /// Not online yet: ask "Continue Without Wi-Fi?" first.
    AskAboutWifi,
    /// Nothing yet: the button is dimmed until a choice is made.
    Stay,
}

/// Everything the assistant remembers while it is on screen. Each choice itself (language,
/// text size, city, name, updates) is saved as it is made, so going back loses nothing and a
/// display that loses power half-way keeps what was chosen.
#[derive(Debug, Clone)]
pub struct SetupAssistant {
    pub page: Page,
    /// The page sliding away while the push to `page` is under way.
    pub leaving: Option<Page>,
    pub direction: Direction,
    pub room: Option<Room>,
    /// What has been typed after "Other…".
    pub typed_room: String,
    pub city: Option<SavedLocation>,
    pub time_zone: Option<TimeZone>,
    /// When Hello appeared, on the animation clock; the greetings are timed from there.
    pub hello_since: f64,
    /// The searches for lights and speakers have been started.
    pub searched: bool,
}

impl SetupAssistant {
    /// A fresh start at Hello. `now` is the animation clock.
    pub fn new(now: f64) -> Self {
        Self {
            page: Page::Step(SetupStep::Hello),
            leaving: None,
            direction: Direction::Forward,
            room: None,
            typed_room: String::new(),
            city: None,
            time_zone: None,
            hello_since: now + tuning::HELLO_START_DELAY_SECS,
            searched: false,
        }
    }

    /// A push between two pages is under way. Nothing else moves until it has settled: a
    /// second push the same way would make the page in the middle jump.
    pub fn moving(&self) -> bool {
        self.leaving.is_some()
    }

    fn push(&mut self, to: Page, direction: Direction) -> bool {
        if self.moving() || to == self.page {
            return false;
        }
        self.leaving = Some(self.page);
        self.page = to;
        self.direction = direction;
        true
    }

    /// Pushes `to` in from the right. False (and nothing happens) while a push is moving.
    pub fn forward(&mut self, to: Page) -> bool {
        self.push(to, Direction::Forward)
    }

    /// Goes back to the page before. False on Hello, or while a push is moving.
    pub fn back(&mut self) -> bool {
        match self.page.back() {
            Some(to) => self.push(to, Direction::Back),
            None => false,
        }
    }

    pub fn settled(&mut self) {
        self.leaving = None;
    }

    /// What Continue leads to from the page showing, as the plan's chart has it.
    pub fn next(&self, online: bool) -> Next {
        match self.page {
            Page::Step(SetupStep::Wifi) if !online => Next::AskAboutWifi,
            Page::Step(SetupStep::Location) if self.city.is_none() => Next::Stay,
            Page::Step(SetupStep::Name) if !self.has_room() => Next::Stay,
            // Hello is left with a tap, Language with a choice, Welcome with Get Started; a
            // device family's own page only goes back.
            Page::Step(SetupStep::Hello | SetupStep::Language | SetupStep::Welcome)
            | Page::Device(_) => Next::Stay,
            Page::Step(step) => step
                .next()
                .map_or(Next::Stay, |next| Next::Go(Page::Step(next))),
        }
    }

    /// A room has been chosen, or a name typed after "Other…".
    pub fn has_room(&self) -> bool {
        match self.room {
            Some(Room::Other) => !self.typed_room.trim().is_empty(),
            Some(_) => true,
            None => false,
        }
    }

    /// Chooses a language from the list: `apply` switches the display to it (and says
    /// whether it knows it), and the assistant moves on to Appearance, as an iPad does.
    pub fn choose_language(&mut self, code: &str, apply: impl FnOnce(&str) -> bool) -> bool {
        if self.moving() || self.page != Page::Step(SetupStep::Language) || !apply(code) {
            return false;
        }
        self.forward(Page::Step(SetupStep::Appearance))
    }
}

/// Something on the Home Screen that has to be fetched again in the new language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refetch {
    /// The forecast: its "Now", "Today" and summary line are written when it arrives.
    Weather,
    /// The picture of the home the hub keeps: names it gives things itself (the room of a
    /// light that has none) are written when it is made.
    Home,
}

/// What is fetched again whenever the display's language changes, so the screen that follows
/// shows nothing left over in the language before.
pub fn refetch_on_language_change() -> &'static [Refetch] {
    &[Refetch::Weather, Refetch::Home]
}

/// The weather cities to save, and the one shown: a list just handed to the weather service
/// wins until it reports it; then what it reports; before its first report, what was loaded.
pub fn cities_to_save(
    expected: Option<&(Vec<SavedLocation>, Option<String>)>,
    reported: Option<(&Vec<SavedLocation>, &String)>,
    loaded: (&Vec<SavedLocation>, &Option<String>),
) -> (Vec<SavedLocation>, Option<String>) {
    match (expected, reported) {
        (Some((cities, active)), _) => (cities.clone(), active.clone()),
        (None, Some((cities, active))) => (cities.clone(), Some(active.clone())),
        (None, None) => (loaded.0.clone(), loaded.1.clone()),
    }
}

/// Whether a weather report lists exactly the cities that were asked for (an empty request
/// meaning the built-in ones), so a report from before the request can be told apart.
pub fn lists_the_cities(asked: &[SavedLocation], reported: &[SavedLocation]) -> bool {
    let built_in;
    let asked = if asked.is_empty() {
        built_in = SavedLocation::default_presets();
        &built_in[..]
    } else {
        asked
    };
    asked.len() == reported.len()
        && asked
            .iter()
            .zip(reported)
            .all(|(a, b)| a.name.eq_ignore_ascii_case(&b.name))
}

/// The display's name again after a language change, when its room was chosen from the list
/// (a typed name stays as typed).
pub fn name_in_new_language(room: Option<Room>) -> Option<String> {
    match room {
        Some(Room::Other) | None => None,
        Some(room) => Some(display_name(room.name())),
    }
}
/// Whether a display starts with the assistant.
pub fn needs_setup(settings_file_exists: bool, saved: Option<bool>, forced: bool) -> bool {
    forced
        || match (settings_file_exists, saved) {
            // A new display.
            (false, _) => true,
            // Set up before the assistant existed.
            (true, None) => false,
            // Interrupted, or erased.
            (true, Some(done)) => !done,
        }
}

/// Celsius or Fahrenheit, and whether the clock shows 24 hours, as people in that country
/// expect them.
pub fn units_for(country_code: &str) -> (TempUnit, bool) {
    let unit = if region::uses_fahrenheit(country_code) {
        TempUnit::Fahrenheit
    } else {
        TempUnit::Celsius
    };
    (unit, !region::uses_12_hour_clock(country_code))
}

/// Automatic Updates after Continue on "Keep Your Display Up to Date": exactly what the switch
/// showed. A switch nobody touched showed off, so it is remembered as off.
pub fn automatic_after_continue(shown: AutomaticUpdates) -> AutomaticUpdates {
    AutomaticUpdates::chosen(shown.enabled())
}

/// Signs every device family out and forgets the WiZ lights. Returns the families that were
/// connected, so the device hub can be told to forget their keys as well.
pub fn sign_everything_out(accounts: &mut AccountStore) -> Vec<IntegrationApp> {
    IntegrationApp::ALL
        .into_iter()
        .filter(|app| accounts.sign_out(*app))
        .collect()
}

/// The settings of an erased display: those of a new one, with setup due again. `new_display`
/// is what a display starts with when it has no settings file at all.
///
/// The display's name is made now, in the language speaking at this moment (English, after
/// erasing has switched back to it), not kept from when the program started.
pub fn erased(new_display: &PersistedPrefs) -> PersistedPrefs {
    let mut fresh = PersistedPrefs {
        setup_done: Some(false),
        language: None,
        ..new_display.clone()
    };
    fresh.system.device_name = SystemPreferences::default().device_name;
    fresh
}

/// Messages that would open something other than the assistant (Settings, an app, a card
/// from the Home Screen). A device family's own setup has links to some of them; while the
/// assistant is on screen they do nothing.
pub(super) fn opens_something_else(message: &Message) -> bool {
    matches!(
        message,
        Message::OpenSettings
            | Message::OpenSettingsPane(_)
            | Message::OpenAppSettings(_)
            | Message::OpenWeatherApp
            | Message::OpenLightsOverview
            | Message::OpenLightModal(_)
            | Message::OpenSonosModal
            | Message::OpenSpotifyDrawer
            | Message::OpenCameras
            | Message::OpenLightsFromSettings
            | Message::OpenSpotifyFromSettings
            | Message::OpenSonosFromSettings
            | Message::OpenEufyFromSettings
            | Message::AskErase
            | Message::System(
                SystemMessage::Install(_)
                    | SystemMessage::OpenSoftwareUpdate
                    | SystemMessage::AskPower(_)
            )
    )
}

/// The device families whose searches start on arriving at "Add Your Devices": the ones
/// that can be found on the network by themselves.
const SEARCHED: [IntegrationApp; 3] = [
    IntegrationApp::PhilipsHue,
    IntegrationApp::Wiz,
    IntegrationApp::Sonos,
];

impl HomeviewApp {
    /// The assistant's page, while it is on screen and taking taps.
    pub(super) fn setup_page(&self) -> Option<Page> {
        self.assistant
            .as_ref()
            .filter(|_| !self.assistant_leaving)
            .map(|assistant| assistant.page)
    }

    /// On a network, by Wi-Fi or by cable. Where Homeview does not manage Wi-Fi (a computer
    /// other than the Raspberry Pi) having an address is enough.
    pub(super) fn online(&self) -> bool {
        let wifi = &self.sys.wifi;
        let lan_ip = self.prefs.lan_ip.as_str();
        wifi.online() || (!wifi.manageable && !lan_ip.is_empty() && lan_ip != "127.0.0.1")
    }

    /// Homeview sets the time zone only on the Raspberry Pi; elsewhere it is not mentioned.
    fn time_zone_here(&self) -> bool {
        self.sys.model.starts_with("Raspberry Pi")
    }

    /// What the assistant's pages draw from.
    pub(super) fn setup_context<'a>(
        &'a self,
        assistant: &'a SetupAssistant,
        access: UiAccessSettings,
    ) -> views::setup::Context<'a> {
        views::setup::Context {
            setup: assistant,
            settings: views::settings_screen::Context {
                pane: self.settings_pane,
                search: &self.settings_search,
                accounts: &self.accounts,
                qr_sessions: &self.qr_sessions,
                setup: &self.setup,
                confirm_sign_out: self.confirm_sign_out,
                prefs: &self.prefs,
                snapshot: &self.snapshot,
                demo: self.is_demo(),
                system: &self.sys,
                in_setup: true,
                access,
            },
            city_query: &self.weather_search_query,
            city_results: &self.weather_search_results,
            city_searching: self.weather_search_pending,
            online: self.online(),
            time_zone_here: self.time_zone_here(),
            viewport: self.viewport,
            frozen: self.smoke_test.enabled,
        }
    }

    pub(super) fn handle_setup_message(&mut self, message: SetupMessage) -> Task<Message> {
        self.backlight.record_activity();
        let online = self.online();
        let Some(page) = self.setup_page() else {
            return Task::none();
        };
        let step = |step| Page::Step(step);
        let mut moved = false;
        match message {
            SetupMessage::Settled => {
                if let Some(assistant) = self.assistant.as_mut() {
                    assistant.settled();
                }
            }
            SetupMessage::Begin => {
                if page == step(SetupStep::Hello) {
                    moved = self.setup_forward(step(SetupStep::Language));
                }
            }
            SetupMessage::Continue => {
                let next = self
                    .assistant
                    .as_ref()
                    .map_or(Next::Stay, |assistant| assistant.next(online));
                match next {
                    Next::Go(to) => {
                        let leaving_updates = page == step(SetupStep::Updates);
                        moved = self.setup_forward(to);
                        if moved && leaving_updates {
                            self.sys.automatic = automatic_after_continue(self.sys.automatic);
                        }
                    }
                    Next::AskAboutWifi => self.open_modal(ActiveModal::SetupSkipWifi),
                    Next::Stay => {}
                }
            }
            SetupMessage::Back => {
                moved = self.assistant.as_mut().is_some_and(SetupAssistant::back);
            }
            SetupMessage::ChooseLanguage(code) => {
                moved = self.assistant.as_mut().is_some_and(|assistant| {
                    assistant.choose_language(code, homeview_i18n::set_language)
                });
                if moved {
                    self.language = Some(code.to_string());
                    self.language_changed();
                }
            }
            SetupMessage::ChooseTextSize(size) => self.access.text_size = size,
            SetupMessage::AskSkipWifi => {
                if page == step(SetupStep::Wifi) {
                    self.open_modal(ActiveModal::SetupSkipWifi);
                }
            }
            SetupMessage::SkipWifi => {
                if matches!(self.active_modal, ActiveModal::SetupSkipWifi) {
                    self.close_modal();
                }
                if page == step(SetupStep::Wifi) {
                    moved = self.setup_forward(step(SetupStep::Privacy));
                }
            }
            SetupMessage::CitySearch(query) => self.set_weather_query(query),
            SetupMessage::ChooseCity(city) => self.choose_setup_city(city),
            SetupMessage::Later => match page {
                Page::Step(SetupStep::Location) => {
                    moved = self.setup_forward(step(SetupStep::Name));
                }
                Page::Step(SetupStep::Devices) => {
                    moved = self.setup_forward(step(SetupStep::Welcome));
                }
                _ => {}
            },
            SetupMessage::ChooseRoom(room) => self.choose_room(room),
            SetupMessage::RoomTyped(name) => self.type_room(name),
            SetupMessage::OpenDevice(app) => {
                if page == step(SetupStep::Devices) {
                    moved = self.setup_forward(Page::Device(app));
                }
            }
            SetupMessage::GetStarted => {
                let at_rest = self
                    .assistant
                    .as_ref()
                    .is_some_and(|assistant| !assistant.moving());
                if page == step(SetupStep::Welcome) && at_rest {
                    self.setup_done = Some(true);
                    self.assistant_leaving = true;
                    self.osk.target = None;
                    self.dismiss_cards();
                    self.active_screen = ActiveScreen::Home;
                    // At once, so losing power now does not bring setup back.
                    self.save_prefs_if_changed();
                }
            }
        }
        if moved {
            self.setup_arrived();
        }
        Task::none()
    }

    /// The display speaks another language from now on: whatever was written in the old one
    /// when it arrived is fetched again.
    pub(super) fn language_changed(&mut self) {
        // A room chosen from the list gives the display its name in the new language too.
        if let Some(name) = self
            .assistant
            .as_ref()
            .and_then(|assistant| name_in_new_language(assistant.room))
        {
            self.prefs.device_name = name;
        }
        for refetch in refetch_on_language_change() {
            match refetch {
                Refetch::Weather => {
                    // The built-in cities carry their countries' names; they are made again
                    // in the new language. A list of the owner's own is only fetched again.
                    let (cities, shown) = self.weather_to_save();
                    if cities.is_empty() || lists_the_cities(&[], &cities) {
                        // The city shown is the one a list just given asks for (none after
                        // Erase: a new display's first city), else the one showing now.
                        self.replace_weather_cities(Vec::new(), shown);
                    } else {
                        self.weather_service.refresh();
                    }
                }
                Refetch::Home => self.bus.send_command(HomeCommand::RequestSnapshot),
            }
        }
    }

    /// The weather cities and the city shown, as they would be saved now.
    pub(super) fn weather_to_save(&self) -> (Vec<SavedLocation>, Option<String>) {
        cities_to_save(
            self.weather_expected.as_ref(),
            self.weather_synced.then(|| {
                (
                    &self.snapshot.weather.saved_locations,
                    &self.snapshot.weather.location.name,
                )
            }),
            (&self.persisted.weather_cities, &self.persisted.active_city),
        )
    }

    /// The event bus dropped events: the weather report answering a new city list may be
    /// among them, so the list is no longer waited for, and the weather is asked again.
    pub(super) fn weather_after_lost_events(&mut self) {
        self.weather_expected = None;
        self.weather_service.refresh();
    }

    /// Gives the weather service a new list of cities, and remembers it until the service
    /// reports it.
    fn replace_weather_cities(&mut self, cities: Vec<SavedLocation>, active: Option<String>) {
        self.weather_service
            .replace_cities(cities.clone(), active.clone());
        self.weather_expected = Some((cities, active));
    }

    fn setup_forward(&mut self, to: Page) -> bool {
        self.assistant
            .as_mut()
            .is_some_and(|assistant| assistant.forward(to))
    }

    /// What arriving at a page sets going.
    fn setup_arrived(&mut self) {
        // The keyboard and the city search belong to the page just left.
        self.osk.target = None;
        self.clear_searches();
        match self.setup_page() {
            Some(Page::Step(SetupStep::Hello)) => {
                if let Some(assistant) = self.assistant.as_mut() {
                    assistant.hello_since = clock::now() + tuning::HELLO_START_DELAY_SECS;
                }
            }
            Some(Page::Step(SetupStep::Wifi)) => {
                self.sys
                    .service
                    .send(SystemCommand::WifiRefresh { look_again: true });
            }
            Some(Page::Step(SetupStep::Devices)) => self.start_device_searches(),
            _ => {}
        }
    }

    /// Starts looking for Hue Bridges, WiZ lights and Sonos speakers, once.
    fn start_device_searches(&mut self) {
        let searched = self
            .assistant
            .as_ref()
            .is_none_or(|assistant| assistant.searched);
        // Screenshot and scripted runs show the states they set themselves.
        if searched || self.is_scripted() {
            return;
        }
        for app in SEARCHED {
            let under_way = self
                .setup
                .get(&app)
                .is_some_and(|state| state.is_busy() || matches!(state, SetupState::Found(_)));
            if !self.accounts.is_connected(app) && !under_way {
                self.bus.send_command(HomeCommand::StartDiscovery { app });
            }
        }
        if let Some(assistant) = self.assistant.as_mut() {
            assistant.searched = true;
        }
    }

    /// A city was chosen: it becomes the display's only weather city (the built-in list is
    /// what a display has when Location is skipped), brings its country's units and clock,
    /// and (on the Raspberry Pi) its time zone.
    fn choose_setup_city(&mut self, city: SavedLocation) {
        self.replace_weather_cities(vec![city.clone()], Some(city.name.clone()));
        if let Some(code) = city.country_code.as_deref() {
            let (unit, clock_24h) = units_for(code);
            self.prefs.temp_unit = unit;
            self.prefs.use_24h_time = clock_24h;
        }
        let zone = city.time_zone.clone().filter(|_| self.time_zone_here());
        if let Some(zone) = &zone {
            self.sys
                .service
                .send(SystemCommand::SetTimeZone(zone.clone()));
        }
        self.weather_search_query.clear();
        self.weather_search_results.clear();
        self.weather_search_pending = false;
        self.osk.target = None;
        if let Some(assistant) = self.assistant.as_mut() {
            assistant.time_zone = zone.map(TimeZone::Setting);
            assistant.city = Some(city);
        }
    }

    fn choose_room(&mut self, room: Room) {
        let Some(assistant) = self.assistant.as_mut() else {
            return;
        };
        assistant.room = Some(room);
        if room == Room::Other {
            let typed = assistant.typed_room.clone();
            if !typed.trim().is_empty() {
                self.prefs.device_name = display_name(&typed);
            }
            self.type_into(KeyboardTarget::SetupRoom);
        } else {
            self.prefs.device_name = display_name(room.name());
            self.osk.target = None;
        }
    }

    /// A room's name typed after "Other…".
    pub(super) fn type_room(&mut self, typed: String) {
        let Some(assistant) = self.assistant.as_mut() else {
            return;
        };
        // Room for the name and " Homeview" in the 40 characters a display's name may have.
        assistant.typed_room = typed.chars().take(30).collect();
        if assistant.room == Some(Room::Other) && !assistant.typed_room.trim().is_empty() {
            self.prefs.device_name = display_name(&assistant.typed_room);
        }
    }

    /// Erase All Content and Settings: every device family signed out, the settings of a new
    /// display, the Wi-Fi network kept so the display stays reachable, and setup from Hello.
    /// In the sample home there is nothing real to erase, so it only opens Hello.
    pub(super) fn erase_all_content(&mut self) {
        self.dismiss_cards();
        self.osk.target = None;
        self.confirm_sign_out = None;
        self.clear_searches();
        self.settings_search.clear();
        self.weather_editing_cities = false;
        if !self.is_demo() {
            sign_everything_out(&mut self.accounts);
            // The hub keeps the keys and IDs; it forgets all of them, whatever this copy knew.
            self.bus.send_command(HomeCommand::ForgetEverything);
            for app in IntegrationApp::ALL {
                self.setup.remove(&app);
            }
            // English first, so the new display's settings (its name among them) are made in
            // the language a new display speaks.
            self.language = None;
            homeview_i18n::set_language("en");
            let fresh = erased(&self.new_display);
            let SystemPreferences {
                lan_ip,
                portal_port,
                ..
            } = std::mem::replace(&mut self.prefs, fresh.system.clone());
            self.prefs.lan_ip = lan_ip;
            self.prefs.portal_port = portal_port;
            self.access.reduce_motion = fresh.reduce_motion;
            self.access.high_contrast = fresh.high_contrast;
            self.access.text_size = fresh.text_size;
            self.sys.automatic = fresh.automatic_updates;
            self.sys.first_seen = fresh.update_first_seen.clone();
            self.sys.asked = fresh.update_asked.clone();
            self.sys.room_sensor = fresh.room_sensor.clone();
            // A new display's cities, before the language change asks for fresh weather, so
            // nothing reported for the old list is shown or saved again.
            self.replace_weather_cities(fresh.weather_cities.clone(), fresh.active_city.clone());
            self.language_changed();
            self.graphics_in_force = crate::graphics::resolve(self.prefs.graphics);
            crate::graphics::apply(self.graphics_in_force);
            self.chime_player.set_enabled(self.prefs.chime_enabled);
            self.chime_player
                .set_volume(f32::from(self.prefs.chime_volume_percent) / 100.0);
            self.backlight
                .set_brightness_percent(self.prefs.brightness_percent);
            self.backlight
                .set_idle_timeout_secs(self.prefs.idle_dim_seconds);
        }
        self.setup_done = Some(false);
        self.active_screen = ActiveScreen::Home;
        self.assistant = Some(SetupAssistant::new(clock::now()));
        self.assistant_leaving = false;
        // At once: a display that loses power straight after erasing must not come back as it
        // was.
        self.save_prefs_if_changed();
    }

    /// Empties the city search, so nothing typed on one screen turns up on another.
    fn clear_searches(&mut self) {
        self.weather_search_query.clear();
        self.weather_search_results.clear();
        self.weather_search_pending = false;
    }

    /// Puts the assistant in the state a screenshot stage photographs.
    pub(super) fn picture_setup(&mut self, name: &str) {
        let step = |step| Page::Step(step);
        let mut assistant = SetupAssistant::new(clock::now());
        let mut wait = 12;
        // Not on any network yet: the networks are listed, none of them joined.
        let offline = |app: &mut Self| {
            for network in &mut app.sys.wifi.networks {
                network.in_use = false;
            }
            app.sys.wifi.address = None;
            app.prefs.lan_ip = "127.0.0.1".to_string();
        };
        // A display with nothing connected yet.
        let nothing_connected = |app: &mut Self| {
            app.accounts = AccountStore::default();
            for family in IntegrationApp::ALL {
                app.snapshot.links.insert(family, LinkStatus::NotSetUp);
            }
        };
        let found = |id: &str, name: &str, address: &str, detail: &str| FoundDevice {
            id: id.into(),
            name: name.into(),
            address: address.into(),
            detail: detail.into(),
        };
        let speakers = || {
            vec![
                found("RINCON_1", "Living Room", "192.168.1.60", "Sonos Arc"),
                found("RINCON_2", "Kitchen", "192.168.1.61", "Sonos One"),
                found("RINCON_3", "Bedroom", "192.168.1.62", "Sonos Era 100"),
            ]
        };
        let bridge = || {
            vec![found(
                "001788fffe2a4b1c",
                "Hue Bridge",
                "192.168.1.50",
                "192.168.1.50",
            )]
        };
        match name {
            "setup_language" => assistant.page = step(SetupStep::Language),
            "setup_appearance" => assistant.page = step(SetupStep::Appearance),
            "setup_appearance_large" => {
                assistant.page = step(SetupStep::Appearance);
                self.access.text_size = TextSize::Large;
            }
            "setup_wifi" => {
                assistant.page = step(SetupStep::Wifi);
                offline(self);
            }
            "setup_wifi_online" => assistant.page = step(SetupStep::Wifi),
            "setup_wifi_without" => {
                assistant.page = step(SetupStep::Wifi);
                offline(self);
                self.open_modal(ActiveModal::SetupSkipWifi);
            }
            "setup_privacy" => assistant.page = step(SetupStep::Privacy),
            "setup_location" => assistant.page = step(SetupStep::Location),
            "setup_location_results" => {
                // As on the panel: the keyboard is up while the city is typed.
                assistant.page = step(SetupStep::Location);
                self.osk_enabled = true;
                self.osk = KeyboardState {
                    target: Some(KeyboardTarget::SetupCity),
                    ..KeyboardState::default()
                };
                self.set_weather_query("Cup".to_string());
                // Leave time for the debounced search to answer.
                wait = 45;
            }
            "setup_location_chosen" => {
                assistant.page = step(SetupStep::Location);
                let city = SavedLocation::default_presets()
                    .into_iter()
                    .find(|city| city.name == "Cupertino")
                    .unwrap_or_else(SavedLocation::default_amsterdam);
                if let Some(code) = city.country_code.as_deref() {
                    let (unit, clock_24h) = units_for(code);
                    self.prefs.temp_unit = unit;
                    self.prefs.use_24h_time = clock_24h;
                }
                assistant.time_zone = city.time_zone.clone().map(TimeZone::Set);
                assistant.city = Some(city);
            }
            "setup_name" => {
                assistant.page = step(SetupStep::Name);
                assistant.room = Some(Room::Kitchen);
                self.prefs.device_name = display_name(Room::Kitchen.name());
            }
            "setup_updates" => assistant.page = step(SetupStep::Updates),
            "setup_devices_searching" => {
                assistant.page = step(SetupStep::Devices);
                nothing_connected(self);
                for family in SEARCHED {
                    self.setup.insert(family, SetupState::Searching);
                }
            }
            "setup_devices_found" => {
                assistant.page = step(SetupStep::Devices);
                nothing_connected(self);
                self.setup
                    .insert(IntegrationApp::PhilipsHue, SetupState::Found(bridge()));
                self.setup
                    .insert(IntegrationApp::Sonos, SetupState::Found(speakers()));
                self.setup
                    .insert(IntegrationApp::Wiz, SetupState::NothingFound);
                self.accounts.set_account(
                    IntegrationApp::Spotify.sample_connected_account_at(self.wall.now()),
                );
                self.snapshot
                    .links
                    .insert(IntegrationApp::Spotify, LinkStatus::Online);
            }
            "setup_device_hue" => {
                assistant.page = Page::Device(IntegrationApp::PhilipsHue);
                nothing_connected(self);
                self.setup
                    .insert(IntegrationApp::PhilipsHue, SetupState::Found(bridge()));
                // The pane asks for its QR code when it opens; give it time to arrive.
                wait = 40;
            }
            "setup_welcome" => {
                assistant.page = step(SetupStep::Welcome);
                assistant.room = Some(Room::Kitchen);
                self.prefs.device_name = display_name(Room::Kitchen.name());
            }
            _ => {}
        }
        assistant.searched = true;
        self.assistant = Some(assistant);
        self.smoke_test.wait_until_frame = self.frame_count + wait;
    }
}

#[cfg(test)]
mod tests {
    use homeview_core::accounts::SavedWizBulb;

    use super::*;

    const ONLINE: bool = true;
    const OFFLINE: bool = false;

    fn at(page: Page) -> SetupAssistant {
        SetupAssistant {
            page,
            ..SetupAssistant::new(0.0)
        }
    }

    fn step(step: SetupStep) -> Page {
        Page::Step(step)
    }

    #[test]
    fn a_new_display_gets_the_assistant_and_one_set_up_before_it_existed_does_not() {
        assert!(
            needs_setup(false, None, false),
            "no settings file: a new display"
        );
        assert!(
            !needs_setup(true, None, false),
            "a settings file without the mark: set up before the assistant existed"
        );
        assert!(
            needs_setup(true, Some(false), false),
            "interrupted half-way, or erased"
        );
        assert!(!needs_setup(true, Some(true), false), "finished");
        assert!(
            needs_setup(true, Some(true), true),
            "--setup shows it anyway"
        );
    }

    #[test]
    fn continue_leads_from_each_step_to_the_one_the_chart_shows() {
        use SetupStep::*;
        let chart = [
            (Appearance, Wifi),
            (Wifi, Privacy),
            (Privacy, Location),
            (Location, Name),
            (Name, Updates),
            (Updates, Devices),
            (Devices, Welcome),
        ];
        for (from, to) in chart {
            let mut setup = at(step(from));
            setup.city = Some(SavedLocation::default_amsterdam());
            setup.room = Some(Room::Kitchen);
            assert_eq!(setup.next(ONLINE), Next::Go(step(to)), "from {from:?}");
            assert!(setup.forward(step(to)));
            assert_eq!(setup.page, step(to));
            assert_eq!(setup.leaving, Some(step(from)));
            assert_eq!(setup.direction, Direction::Forward);
        }
    }

    #[test]
    fn back_leads_to_the_step_before_and_a_device_page_back_to_add_your_devices() {
        let mut previous = None;
        for each in SetupStep::ALL {
            assert_eq!(step(each).back(), previous.map(step), "from {each:?}");
            previous = Some(each);
        }
        for app in IntegrationApp::ALL {
            assert_eq!(Page::Device(app).back(), Some(step(SetupStep::Devices)));
        }

        let mut setup = at(step(SetupStep::Name));
        assert!(setup.back());
        assert_eq!(setup.page, step(SetupStep::Location));
        assert_eq!(setup.direction, Direction::Back);
        setup.settled();
        let mut hello = at(step(SetupStep::Hello));
        assert!(!hello.back(), "Hello has no Back");
    }

    #[test]
    fn nothing_else_moves_until_the_push_under_way_has_settled() {
        let mut setup = at(step(SetupStep::Privacy));
        assert!(setup.forward(step(SetupStep::Location)));
        assert!(setup.moving());
        assert!(!setup.forward(step(SetupStep::Name)));
        assert!(!setup.back());
        assert_eq!(setup.page, step(SetupStep::Location));
        setup.settled();
        assert!(!setup.moving());
        assert!(setup.back());
        assert_eq!(setup.page, step(SetupStep::Privacy));
    }

    #[test]
    fn hello_is_left_with_a_tap_language_with_a_choice_and_welcome_with_get_started() {
        for page in [
            step(SetupStep::Hello),
            step(SetupStep::Language),
            step(SetupStep::Welcome),
            Page::Device(IntegrationApp::PhilipsHue),
        ] {
            assert_eq!(at(page).next(ONLINE), Next::Stay, "{page:?}");
        }
    }

    #[test]
    fn the_first_greeting_waits_until_hello_has_finished_arriving() {
        let setup = SetupAssistant::new(10.0);
        assert_eq!(setup.hello_since, 10.0 + tuning::HELLO_START_DELAY_SECS);
        // Before its start nothing is written.
        let early = crate::views::setup::hello::greeting_at(10.0 - setup.hello_since, false);
        assert_eq!(early.written, 0.0);
    }

    #[test]
    fn continue_without_wifi_asks_first() {
        let setup = at(step(SetupStep::Wifi));
        assert_eq!(setup.next(OFFLINE), Next::AskAboutWifi);
        assert_eq!(setup.next(ONLINE), Next::Go(step(SetupStep::Privacy)));
    }

    #[test]
    fn location_and_name_wait_for_a_choice() {
        let mut location = at(step(SetupStep::Location));
        assert_eq!(location.next(ONLINE), Next::Stay);
        location.city = Some(SavedLocation::default_amsterdam());
        assert_eq!(location.next(ONLINE), Next::Go(step(SetupStep::Name)));

        let mut name = at(step(SetupStep::Name));
        assert_eq!(name.next(ONLINE), Next::Stay);
        name.room = Some(Room::Other);
        assert_eq!(name.next(ONLINE), Next::Stay, "Other… with nothing typed");
        name.typed_room = "  ".into();
        assert_eq!(name.next(ONLINE), Next::Stay, "only spaces typed");
        name.typed_room = "Attic".into();
        assert_eq!(name.next(ONLINE), Next::Go(step(SetupStep::Updates)));
    }

    #[test]
    fn choosing_a_language_moves_on_and_the_next_screen_is_in_that_language() {
        let mut setup = at(step(SetupStep::Language));
        let mut applied = None;
        assert!(setup.choose_language("nl", |code| {
            applied = Some(code.to_string());
            true
        }));
        assert_eq!(applied.as_deref(), Some("nl"));
        assert_eq!(setup.page, step(SetupStep::Appearance));
        // The words of the screen it moved to, looked up as they will be drawn.
        let english = homeview_i18n::with_language("en", || {
            crate::views::setup::panes::title(SetupStep::Appearance)
        });
        let dutch = homeview_i18n::with_language("nl", || {
            crate::views::setup::panes::title(SetupStep::Appearance)
        });
        assert_eq!(english, "Appearance");
        assert_eq!(dutch, "Weergave");

        let mut unknown = at(step(SetupStep::Language));
        assert!(!unknown.choose_language("xx", |_| false));
        assert_eq!(
            unknown.page,
            step(SetupStep::Language),
            "an unknown code stays"
        );
    }

    #[test]
    fn choosing_a_language_fetches_the_weather_and_the_home_again() {
        let refetched = refetch_on_language_change();
        assert!(refetched.contains(&Refetch::Weather));
        assert!(refetched.contains(&Refetch::Home));
    }

    #[test]
    fn the_update_step_leaves_automatic_updates_off_unless_the_switch_is_turned() {
        assert_eq!(
            automatic_after_continue(AutomaticUpdates::NotChosen),
            AutomaticUpdates::Off,
            "untouched, the switch showed off"
        );
        assert_eq!(
            automatic_after_continue(AutomaticUpdates::Off),
            AutomaticUpdates::Off
        );
        assert_eq!(
            automatic_after_continue(AutomaticUpdates::On),
            AutomaticUpdates::On,
            "turned on by hand, it stays on"
        );
    }

    #[test]
    fn a_city_brings_the_units_and_clock_of_its_country() {
        assert_eq!(units_for("NL"), (TempUnit::Celsius, true));
        assert_eq!(units_for("US"), (TempUnit::Fahrenheit, false));
        assert_eq!(units_for("GB"), (TempUnit::Celsius, true));
        assert_eq!(units_for("AU"), (TempUnit::Celsius, false));
    }

    #[test]
    fn the_display_is_named_after_its_room() {
        let name = homeview_i18n::with_language("en", || display_name(Room::Kitchen.name()));
        assert_eq!(name, "Kitchen Homeview");
        let typed = homeview_i18n::with_language("en", || display_name("  Attic "));
        assert_eq!(typed, "Attic Homeview");
    }

    #[test]
    fn a_city_list_just_given_is_what_is_saved_until_the_weather_service_reports_it() {
        let old = vec![
            SavedLocation::default_amsterdam(),
            SavedLocation::default_presets()[2].clone(),
        ];
        let old_active = "Amsterdam".to_string();
        let loaded = (&old, &Some(old_active.clone()));
        // Erasing asks for a new display's list (none, meaning the built-in cities).
        let erased_list = erased(&PersistedPrefs::default());
        let expected = (
            erased_list.weather_cities.clone(),
            erased_list.active_city.clone(),
        );
        let saved = cities_to_save(Some(&expected), Some((&old, &old_active)), loaded);
        assert_eq!(saved, (Vec::new(), None), "the new display's list, at once");
        // A late report with the old list is not the one asked for; the built-in list is.
        assert!(!lists_the_cities(&expected.0, &old));
        assert!(lists_the_cities(
            &expected.0,
            &SavedLocation::default_presets()
        ));
        // Once reported, the report is what is saved.
        let presets = SavedLocation::default_presets();
        let shown = "Amsterdam".to_string();
        let saved = cities_to_save(None, Some((&presets, &shown)), loaded);
        assert_eq!(saved.0.len(), presets.len());
        // Before any report, what was loaded.
        assert_eq!(cities_to_save(None, None, loaded).0.len(), 2);
    }

    #[test]
    fn an_erased_display_is_named_in_the_language_speaking_when_it_is_erased() {
        // The settings a new display starts with, made while the display spoke Dutch.
        let made_in_dutch = homeview_i18n::with_language("nl", PersistedPrefs::default);
        assert_eq!(made_in_dutch.system.device_name, "Woonkamer Homeview");
        // Erasing switches to English first; the name follows.
        let after = homeview_i18n::with_language("en", || erased(&made_in_dutch));
        assert_eq!(after.system.device_name, "Living Room Homeview");
    }

    #[test]
    fn after_a_language_change_a_listed_room_names_the_display_in_the_new_language() {
        let dutch =
            homeview_i18n::with_language("nl", || name_in_new_language(Some(Room::Kitchen)));
        assert_eq!(dutch.as_deref(), Some("Keuken Homeview"));
        assert_eq!(
            name_in_new_language(Some(Room::Other)),
            None,
            "a typed name stays"
        );
        assert_eq!(name_in_new_language(None), None);
    }

    #[test]
    fn an_erased_display_starts_on_a_new_displays_city_not_the_one_showing_before() {
        let presets = SavedLocation::default_presets();
        let showing = "London".to_string();
        let loaded = (&presets, &Some(showing.clone()));
        // Erasing has just asked for a new display's list: no city named, so the first.
        let expected = (Vec::new(), None);
        let (cities, shown) = cities_to_save(Some(&expected), Some((&presets, &showing)), loaded);
        assert!(cities.is_empty());
        assert_eq!(shown, None, "not London, which was showing before");
        // With nothing pending, the city showing now is kept.
        let (_, shown) = cities_to_save(None, Some((&presets, &showing)), loaded);
        assert_eq!(shown.as_deref(), Some("London"));
    }
    #[test]
    fn the_built_in_cities_are_told_apart_from_a_chosen_one() {
        assert!(lists_the_cities(&[], &SavedLocation::default_presets()));
        // Their countries are named in the language speaking when they are made, the cities
        // themselves are not, so the list is still recognised after a language change.
        let dutch = homeview_i18n::with_language("nl", SavedLocation::default_presets);
        assert!(lists_the_cities(&[], &dutch));
        assert!(!lists_the_cities(
            &[],
            &[SavedLocation::default_amsterdam()]
        ));
    }

    #[test]
    fn while_setup_shows_nothing_behind_it_can_be_opened() {
        for message in [
            Message::OpenSettings,
            Message::OpenWeatherApp,
            Message::OpenLightsFromSettings,
            Message::OpenSpotifyFromSettings,
            Message::OpenSonosFromSettings,
            Message::OpenEufyFromSettings,
            Message::AskErase,
            Message::System(SystemMessage::OpenSoftwareUpdate),
        ] {
            assert!(opens_something_else(&message), "{message:?}");
        }
        for message in [
            Message::Setup(SetupMessage::Continue),
            Message::System(SystemMessage::WifiOther),
            Message::StartDiscovery(IntegrationApp::PhilipsHue),
        ] {
            assert!(!opens_something_else(&message), "{message:?}");
        }
    }
    #[test]
    fn erasing_leaves_no_device_connected_and_setup_due_again() {
        let mut accounts = AccountStore::default();
        for app in [
            IntegrationApp::Spotify,
            IntegrationApp::PhilipsHue,
            IntegrationApp::Wiz,
        ] {
            accounts.set_account(app.sample_connected_account());
        }
        accounts.wiz_bulbs.push(SavedWizBulb {
            mac: "a8bb50d4a1b2".into(),
            ip: "192.168.1.71".into(),
            name: "Kitchen Island".into(),
            room: "Kitchen".into(),
            module_name: None,
        });
        let signed_out = sign_everything_out(&mut accounts);
        assert_eq!(signed_out.len(), 3);
        assert_eq!(accounts.connected_count(), 0);
        assert!(accounts.wiz_bulbs.is_empty());

        let new_display = homeview_i18n::with_language("en", PersistedPrefs::default);
        let mut used = new_display.clone();
        used.setup_done = Some(true);
        used.language = Some("nl".into());
        used.system.device_name = "Kitchen Homeview".into();
        used.high_contrast = true;
        let after = homeview_i18n::with_language("en", || erased(&new_display));
        let english = homeview_i18n::with_language("en", PersistedPrefs::default);
        assert_eq!(after.system, english.system);
        assert!(!after.high_contrast);
        assert_eq!(after.language, None);
        assert_eq!(after.setup_done, Some(false));
        assert!(needs_setup(true, after.setup_done, false));
    }
}
