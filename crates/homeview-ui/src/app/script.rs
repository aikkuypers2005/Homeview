//! Scripted runs that open and close everything without a pointer.
//!
//! `--filmstrip DIR` steps the animation clock by hand and saves, for every transition, one
//! picture holding sixteen frames of it: exactly what a 60-frames-a-second screen would show.
//! `--bench FILE` runs the same transitions, and more, in real time and writes how evenly
//! their frames arrived and where each frame's time went, plus how much the screen redraws
//! while nothing is touched. Both use the sample home and never touch real devices or saved
//! settings.

mod report;

use std::time::Instant;

use homeview_core::events::HomeEvent;
use homeview_core::models::DoorbellAlert;
use homeview_core::weather::SavedLocation;
use homeview_system::power::PowerAction;
use iced::window::Screenshot;
use iced::{Element, Task};

use super::{HomeviewApp, Message, Page, SetupMessage, SetupStep, SystemMessage};
use crate::motion::probe;
use crate::motion::{clock, source};
use crate::views::keyboard::{KeyPress, KeyboardTarget};
use crate::views::settings_screen::SettingsPane;
use homeview_core::accounts::{GraphicsLevel, IntegrationApp};

/// Which scripted run was asked for, and where its output goes.
#[derive(Debug, Clone)]
pub enum ScriptKind {
    Filmstrip(String),
    Bench(BenchPlan),
}

/// What `--bench` was asked to do.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchPlan {
    /// The text table goes here; the JSON next to it, with `.json` as its extension.
    pub path: String,
    /// `--repeat N`: how many times every transition runs.
    pub repeat: u32,
    /// `--rest SECS`: how long each rest step watches an untouched screen.
    pub rest_secs: u32,
    /// `--gpu-sync`: wait for the graphics chip after every frame, so each frame shows its
    /// own chip time (frames come slower; see `iced_wgpu::bench::enable_gpu_sync`).
    pub gpu_sync: bool,
}

impl BenchPlan {
    pub fn new(path: String) -> Self {
        Self {
            path,
            repeat: 1,
            rest_secs: 10,
            gpu_sync: false,
        }
    }
}

/// Reads a graphics level as `--graphics` takes it (for any scripted run).
pub fn graphics_level(name: &str) -> Option<GraphicsLevel> {
    match name {
        "automatic" => Some(GraphicsLevel::Automatic),
        "full" => Some(GraphicsLevel::Full),
        "balanced" => Some(GraphicsLevel::Balanced),
        "reduced" => Some(GraphicsLevel::Reduced),
        _ => None,
    }
}

/// The frames of each transition that go on its picture, counted from the first frame after
/// the tap. Dense at the start, where a transition is judged.
const FILM_FRAMES: [u32; 16] = [0, 1, 2, 3, 4, 5, 6, 8, 10, 12, 15, 18, 22, 27, 33, 40];
const SHEET_COLUMNS: u32 = 4;
/// Frames to wait after changing something, so the picture taken shows it.
const DRAW_WAIT: u32 = 2;
/// Frames (of a thirtieth of a second on the hand clock) between transitions.
const SETTLE_FRAMES: u32 = 45;
/// Clock beats to wait before the first benchmark transition.
const WARM_UP_BEATS: u32 = 3;

#[derive(Debug, Clone)]
enum Act {
    Send(Message),
    DoorbellIn,
    DoorbellOut,
    /// Turns Reduce Motion on or off, then sends the message.
    Reduced(bool, Message),
    /// Starts Hello's greetings again from the first stroke.
    GreetFromStart,
    /// Turns Reduce Motion off and pushes the Setup Assistant on to a page, whatever the
    /// page showing.
    SetupTo(Page),
    /// Shows the first camera live (`true`) or goes back to all cameras (`false`).
    WatchFirstCamera(bool),
    /// Switches the Weather screen to the sample city with this index.
    WeatherCity(usize),
}

/// What a step is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    /// The filmstrip and the benchmark.
    Both,
    /// The benchmark only, so the filmstrip keeps its pictures and their numbers.
    Bench,
    /// The filmstrip only (a change of mind part-way through needs the hand clock).
    Film,
    /// The benchmark only: watch the screen untouched for the rest time.
    Rest,
}

struct Step {
    name: &'static str,
    /// The named thing that is "tapped" to start the transition.
    press: Option<&'static str>,
    act: Act,
    /// Something done part-way through: after this many frames, this.
    then: Option<(u32, Act)>,
    /// How many screen frames each picture frame stands for: 1 for the usual half-second
    /// moves, more for something slower (a greeting takes over a second to write).
    pace: u32,
    used: Use,
}

fn steps() -> Vec<Step> {
    let step = |name, press, message| Step {
        name,
        press,
        act: Act::Send(message),
        then: None,
        pace: 1,
        used: Use::Both,
    };
    let act = |name, act| Step {
        name,
        press: None,
        act,
        then: None,
        pace: 1,
        used: Use::Both,
    };
    let bench = |name, act| Step {
        name,
        press: None,
        act,
        then: None,
        pace: 1,
        used: Use::Bench,
    };
    let send = Act::Send;
    let rest = |name| Step {
        name,
        press: None,
        act: Act::Send(Message::NoOp),
        then: None,
        pace: 1,
        used: Use::Rest,
    };
    let setup = Message::Setup;
    let pane = Message::SelectSettingsPane;
    let mut steps = vec![
        step(
            "open_spotify",
            Some("dock_spotify"),
            Message::OpenSpotifyDrawer,
        ),
        step("close_spotify", None, Message::CloseModal),
        Step {
            press: Some("dock_sonos"),
            ..bench("open_sonos", send(Message::OpenSonosModal))
        },
        bench("close_sonos", send(Message::CloseModal)),
        step(
            "open_lights",
            Some("pill_lights"),
            Message::OpenLightsOverview,
        ),
        step(
            "open_light_detail",
            Some("light_tile"),
            Message::OpenLightModal("hue_living_gradient".into()),
        ),
        step("close_light_detail", None, Message::CloseModal),
        step("close_lights", None, Message::CloseModal),
        step("open_cameras", Some("dock_eufy"), Message::OpenCameras),
        bench("watch_camera", Act::WatchFirstCamera(true)),
        bench("unwatch_camera", Act::WatchFirstCamera(false)),
        step("close_cameras", None, Message::CloseModal),
        rest("rest_home"),
        step(
            "open_weather",
            Some("weather_card"),
            Message::OpenWeatherApp,
        ),
        rest("rest_weather"),
        bench("weather_next_city", Act::WeatherCity(1)),
        bench("weather_first_city", Act::WeatherCity(0)),
        step(
            "keyboard_in",
            None,
            Message::OpenKeyboard(KeyboardTarget::WeatherCity),
        ),
        step("keyboard_out", None, Message::KeyboardKey(KeyPress::Done)),
        step("close_weather", None, Message::CloseWeatherApp),
        step(
            "open_settings",
            Some("dock_settings"),
            Message::OpenSettings,
        ),
        rest("rest_settings"),
    ];
    // Every page of Settings, there and back again from General, where Settings opens.
    for (to, back, target) in [
        (
            "settings_to_wifi",
            "settings_wifi_back",
            SettingsPane::WifiNetwork,
        ),
        (
            "settings_to_display",
            "settings_display_back",
            SettingsPane::DisplayBrightness,
        ),
        (
            "settings_to_sounds",
            "settings_sounds_back",
            SettingsPane::SoundsChime,
        ),
        (
            "settings_to_climate",
            "settings_climate_back",
            SettingsPane::ClimateSensors,
        ),
        (
            "settings_to_update",
            "settings_update_back",
            SettingsPane::SoftwareUpdate,
        ),
        (
            "settings_to_language",
            "settings_language_back",
            SettingsPane::Language,
        ),
        (
            "settings_to_hue",
            "settings_hue_back",
            SettingsPane::App(IntegrationApp::PhilipsHue),
        ),
        (
            "settings_to_spotify",
            "settings_spotify_back",
            SettingsPane::App(IntegrationApp::Spotify),
        ),
        (
            "settings_to_sonos",
            "settings_sonos_back",
            SettingsPane::App(IntegrationApp::Sonos),
        ),
        (
            "settings_to_eufy",
            "settings_eufy_back",
            SettingsPane::App(IntegrationApp::Eufy),
        ),
    ] {
        steps.push(bench(to, send(pane(target))));
        steps.push(bench(back, send(pane(SettingsPane::General))));
    }
    steps.extend([
        bench(
            "wifi_phone_card_in",
            send(Message::System(SystemMessage::WifiPhoneSetup)),
        ),
        bench("wifi_phone_card_out", send(Message::CloseModal)),
        bench(
            "restart_card_in",
            send(Message::System(SystemMessage::AskPower(
                PowerAction::Restart,
            ))),
        ),
        bench("restart_card_out", send(Message::CloseModal)),
        bench("erase_card_in", send(Message::AskErase)),
        bench("erase_card_out", send(Message::CloseModal)),
        step("close_settings", None, Message::CloseSettings),
        // The thermostat's link on the Home Screen, and the shortcut back from Settings to
        // the lights.
        bench(
            "home_to_settings_climate",
            send(Message::OpenSettingsPane(SettingsPane::ClimateSensors)),
        ),
        bench(
            "lights_card_from_settings",
            send(Message::OpenLightsFromSettings),
        ),
        bench("close_lights_card", send(Message::CloseModal)),
        step(
            "banner_in",
            None,
            Message::Home(HomeEvent::Notice {
                title: homeview_i18n::tr("Light did not respond").into(),
                message: homeview_i18n::trf!(
                    "{name} could not be changed. {reason}",
                    name = "Kitchen Island",
                    reason = homeview_i18n::tr("The bulb did not answer.")
                ),
            }),
        ),
        step("banner_out", None, Message::DismissToast),
        act("doorbell_in", Act::DoorbellIn),
        act("doorbell_out", Act::DoorbellOut),
        // Changing one's mind: the card is sent back while it is still growing.
        Step {
            name: "open_sonos_then_close_early",
            press: Some("dock_sonos"),
            act: Act::Send(Message::OpenSonosModal),
            then: Some((6, Act::Send(Message::CloseModal))),
            pace: 1,
            used: Use::Film,
        },
        Step {
            name: "reduce_motion_open_spotify",
            press: Some("dock_spotify"),
            act: Act::Reduced(true, Message::OpenSpotifyDrawer),
            then: None,
            pace: 1,
            used: Use::Both,
        },
        step("reduce_motion_close_spotify", None, Message::CloseModal),
        // The Setup Assistant. Erasing opens it at Hello, as the button in Settings will (in
        // the sample home erasing does nothing else).
        act("setup_open", Act::Reduced(false, Message::EraseAllContent)),
        Step {
            name: "setup_greeting_written",
            press: None,
            act: Act::GreetFromStart,
            then: None,
            pace: 2,
            used: Use::Both,
        },
        step("setup_push_from_hello", None, setup(SetupMessage::Begin)),
        step(
            "setup_push_forward",
            None,
            setup(SetupMessage::ChooseLanguage("en")),
        ),
        step("setup_push_back", None, setup(SetupMessage::Back)),
        act(
            "setup_reduce_motion_push",
            Act::Reduced(true, setup(SetupMessage::ChooseLanguage("en"))),
        ),
        act(
            "setup_push_to_welcome",
            Act::SetupTo(Page::Step(SetupStep::Welcome)),
        ),
        step("setup_get_started", None, setup(SetupMessage::GetStarted)),
    ]);
    steps
}

enum Phase {
    /// Letting the last transition come to rest.
    Settle(u32),
    /// Waiting for a frame that shows the current moment.
    Draw(u32),
    /// A picture of the current frame has been asked for.
    AwaitShot,
}

/// Where the benchmark is between two beats.
enum Beat {
    /// Nothing under way: the next step starts at the next beat.
    Idle,
    /// A transition was started at this moment.
    Tapped(Instant),
    /// A rest step's screen is settling; watching starts at the next beat.
    Settling,
    /// A rest step is watching since this moment.
    Resting(Instant),
}

pub struct ScriptRun {
    kind: ScriptKind,
    steps: Vec<Step>,
    step: usize,
    phase: Phase,
    /// Which of `FILM_FRAMES` is being captured.
    shot: usize,
    shots: Vec<Screenshot>,
    /// Benchmark: what is under way, the beats left to wait first, and which round of
    /// `--repeat` this is (from 0).
    beat: Beat,
    warm_up: u32,
    round: u32,
    samples: Vec<report::Sample>,
}

impl ScriptRun {
    /// `only` keeps just the transitions whose names contain that text.
    pub fn new(kind: ScriptKind, only: Option<&str>) -> Self {
        source::enable_script();
        let mut steps = steps();
        steps.retain(|step| match (&kind, step.used) {
            (ScriptKind::Filmstrip(_), use_) => matches!(use_, Use::Both | Use::Film),
            (ScriptKind::Bench(_), use_) => use_ != Use::Film,
        });
        if let Some(only) = only {
            steps.retain(|step| step.name.contains(only));
        }
        match kind {
            ScriptKind::Filmstrip(_) => clock::use_manual_from(clock::SCRIPT_START),
            ScriptKind::Bench(ref plan) => {
                probe::enable();
                if plan.gpu_sync {
                    iced_wgpu::bench::enable_gpu_sync();
                }
            }
        }
        Self {
            kind,
            steps,
            step: 0,
            phase: Phase::Settle(SETTLE_FRAMES),
            shot: 0,
            shots: Vec::new(),
            beat: Beat::Idle,
            warm_up: WARM_UP_BEATS,
            round: 0,
            samples: Vec::new(),
        }
    }

    pub fn is_filmstrip(&self) -> bool {
        matches!(self.kind, ScriptKind::Filmstrip(_))
    }

    fn plan(&self) -> Option<&BenchPlan> {
        match &self.kind {
            ScriptKind::Bench(plan) => Some(plan),
            ScriptKind::Filmstrip(_) => None,
        }
    }
}

fn screenshot() -> Task<Message> {
    iced::window::get_latest().and_then(|id| iced::window::screenshot(id).map(Message::ScriptShot))
}

impl HomeviewApp {
    /// What the program runs for every message: `update`, timed when benchmarking.
    pub fn measured_update(&mut self, message: Message) -> Task<Message> {
        let started = probe::start();
        if started.is_some() {
            probe::message(&message);
        }
        let task = self.update(message);
        probe::finish(probe::Phase::Update, started);
        task
    }

    /// What the program runs to build the screen: `view`, timed when benchmarking. Without
    /// `--bench` the screen is handed over exactly as `view` built it.
    pub fn measured_view(&self) -> Element<'_, Message> {
        let started = probe::start();
        let view = self.view();
        probe::finish(probe::Phase::View, started);
        probe::measured(view)
    }

    fn script_act(&mut self, act: Act) -> Task<Message> {
        match act {
            Act::Send(message) => self.update(message),
            Act::Reduced(reduce, message) => {
                self.access.reduce_motion = reduce;
                self.update(message)
            }
            Act::DoorbellIn => {
                if let Some(camera) = self.snapshot.cameras.first() {
                    self.active_doorbell = Some(DoorbellAlert {
                        camera_id: camera.id.clone(),
                        camera_name: camera.name.clone(),
                        triggered_at: "14:10:07".into(),
                        chime_muted: true,
                        remaining_secs: 41,
                    });
                }
                self.update(Message::NoOp)
            }
            Act::DoorbellOut => {
                self.active_doorbell = None;
                self.update(Message::NoOp)
            }
            Act::GreetFromStart => {
                if let Some(assistant) = self.assistant.as_mut() {
                    assistant.hello_since = clock::now();
                }
                self.update(Message::NoOp)
            }
            Act::SetupTo(page) => {
                self.access.reduce_motion = false;
                if let Some(assistant) = self.assistant.as_mut() {
                    assistant.forward(page);
                }
                self.update(Message::NoOp)
            }
            Act::WatchFirstCamera(watch) => {
                let camera = self
                    .snapshot
                    .cameras
                    .first()
                    .map(|camera| camera.id.clone())
                    .filter(|_| watch);
                self.update(Message::WatchCamera(camera))
            }
            Act::WeatherCity(index) => {
                let presets = SavedLocation::default_presets();
                match presets.get(index).or(presets.first()) {
                    Some(city) => self.update(Message::SelectWeatherCity(city.clone())),
                    None => Task::none(),
                }
            }
        }
    }

    /// Starts the current step: "taps" its source and does what the tap would do.
    fn script_start(&mut self, run: &mut ScriptRun) -> Task<Message> {
        let step = &run.steps[run.step];
        if !source::script_press(step.press) {
            tracing::warn!("{}: nothing named {:?} is on screen", step.name, step.press);
        }
        let act = step.act.clone();
        run.beat = if step.used == Use::Rest {
            Beat::Settling
        } else {
            Beat::Tapped(Instant::now())
        };
        self.script_act(act)
    }

    /// Filmstrip: a frame has been drawn.
    pub(super) fn script_frame(&mut self) -> Task<Message> {
        let Some(mut run) = self.script.take() else {
            return Task::none();
        };
        let task = match run.phase {
            Phase::Settle(0) if run.step >= run.steps.len() => {
                tracing::info!("Filmstrip finished");
                iced::exit()
            }
            Phase::Settle(0) => {
                run.shot = 0;
                run.shots.clear();
                run.phase = Phase::Draw(DRAW_WAIT);
                self.script_start(&mut run)
            }
            Phase::Settle(left) => {
                clock::advance(1.0 / 30.0);
                run.phase = Phase::Settle(left - 1);
                Task::none()
            }
            Phase::Draw(0) => {
                run.phase = Phase::AwaitShot;
                screenshot()
            }
            Phase::Draw(left) => {
                run.phase = Phase::Draw(left - 1);
                Task::none()
            }
            Phase::AwaitShot => Task::none(),
        };
        self.script = Some(run);
        task
    }

    /// Filmstrip: the picture of the current frame has arrived.
    pub(super) fn script_shot(&mut self, shot: Screenshot) -> Task<Message> {
        let Some(mut run) = self.script.take() else {
            return Task::none();
        };
        let mut task = Task::none();
        if matches!(run.phase, Phase::AwaitShot) {
            run.shots.push(shot);
            let frame = FILM_FRAMES[run.shot];
            if let Some((_, act)) = run.steps[run.step]
                .then
                .clone()
                .filter(|(after, _)| *after == frame)
            {
                task = self.script_act(act);
            }
            run.shot += 1;
            match FILM_FRAMES.get(run.shot) {
                Some(next) => {
                    let pace = run.steps[run.step].pace.max(1);
                    clock::advance(f64::from((next - frame) * pace) / 60.0);
                    run.phase = Phase::Draw(DRAW_WAIT);
                }
                None => {
                    let name = run.steps[run.step].name;
                    if let ScriptKind::Filmstrip(dir) = &run.kind {
                        let path = format!("{dir}/{:02}_{name}.png", run.step + 1);
                        match save_contact_sheet(&path, &run.shots) {
                            Ok(()) => tracing::info!("Saved filmstrip {path}"),
                            Err(err) => tracing::warn!("Could not save {path}: {err:#}"),
                        }
                    }
                    run.shots.clear();
                    run.step += 1;
                    run.phase = Phase::Settle(SETTLE_FRAMES);
                }
            }
        }
        self.script = Some(run);
        task
    }

    /// Benchmark: a beat of the slow clock that paces the steps.
    pub(super) fn script_beat(&mut self) -> Task<Message> {
        let Some(mut run) = self.script.take() else {
            return Task::none();
        };
        let task = self.bench_beat(&mut run);
        self.script = Some(run);
        task
    }

    fn bench_beat(&mut self, run: &mut ScriptRun) -> Task<Message> {
        if run.warm_up > 0 {
            run.warm_up -= 1;
            probe::take();
            return Task::none();
        }
        let now = Instant::now();
        match std::mem::replace(&mut run.beat, Beat::Idle) {
            Beat::Idle => {}
            Beat::Tapped(tapped) => {
                // What the transition that has just finished looked like.
                let costs = probe::costs(tapped, &probe::take());
                let secs = now.duration_since(tapped).as_secs_f32();
                run.samples.push(report::Sample {
                    name: run.steps[run.step].name,
                    round: run.round,
                    rest: false,
                    secs,
                    uptime_s: report::uptime_before(secs),
                    costs,
                });
                run.step += 1;
            }
            Beat::Settling => {
                probe::take();
                run.beat = Beat::Resting(now);
                return Task::none();
            }
            Beat::Resting(since) => {
                let rest_secs = run.plan().map_or(10, |plan| plan.rest_secs);
                if now.duration_since(since).as_secs_f32() < rest_secs as f32 {
                    run.beat = Beat::Resting(since);
                    return Task::none();
                }
                let costs = probe::costs(since, &probe::take());
                let secs = now.duration_since(since).as_secs_f32();
                run.samples.push(report::Sample {
                    name: run.steps[run.step].name,
                    round: run.round,
                    rest: true,
                    secs,
                    uptime_s: report::uptime_before(secs),
                    costs,
                });
                run.step += 1;
            }
        }
        if run.step >= run.steps.len() {
            let repeat = run.plan().map_or(1, |plan| plan.repeat.max(1));
            run.round += 1;
            if run.round < repeat {
                run.step = 0;
            } else {
                if let Some(plan) = run.plan() {
                    self.write_bench(plan, &run.samples);
                }
                return iced::exit();
            }
        }
        self.script_start(run)
    }

    fn write_bench(&self, plan: &BenchPlan, samples: &[report::Sample]) {
        let effects = crate::graphics::effects(self.graphics_in_force);
        let (adapter, backend) = iced_wgpu::bench::adapter().unwrap_or_default();
        let header = report::Header {
            commit: option_env!("HOMEVIEW_BUILD_COMMIT").unwrap_or("unknown"),
            version: env!("CARGO_PKG_VERSION"),
            optimised: !cfg!(debug_assertions),
            surface: iced_wgpu::bench::surface().unwrap_or_default(),
            viewport: format!("{}x{}", self.viewport.width, self.viewport.height),
            backend,
            adapter,
            graphics: format!("{:?} ({effects:?})", self.graphics_in_force),
            language: homeview_i18n::current().code.to_string(),
            repeat: plan.repeat.max(1),
            rest_secs: plan.rest_secs,
            gpu_sync: plan.gpu_sync,
            budget_ms: probe::BUDGET_MS,
        };
        let table_path = std::path::Path::new(&plan.path);
        let mut json_path = table_path.with_extension("json");
        let table_path = if json_path == table_path {
            json_path = table_path.to_path_buf();
            table_path.with_extension("txt")
        } else {
            table_path.to_path_buf()
        };
        let summary = report::summarise(samples);
        for (path, text) in [
            (&table_path, report::table(&header, &summary)),
            (&json_path, report::json(&header, &summary, samples)),
        ] {
            match std::fs::write(path, text) {
                Ok(()) => tracing::info!("Saved benchmark to {}", path.display()),
                Err(err) => tracing::warn!("Could not save {}: {err:#}", path.display()),
            }
        }
    }
}

/// Lays the frames of one transition out in a grid, each at a quarter of its size, and saves
/// the result as one PNG.
fn save_contact_sheet(path: &str, shots: &[Screenshot]) -> anyhow::Result<()> {
    let Some(first) = shots.first() else {
        anyhow::bail!("no frames");
    };
    let (width, height) = (first.size.width, first.size.height);
    let (tile_w, tile_h) = (width / SHEET_COLUMNS, height / SHEET_COLUMNS);
    let rows = (shots.len() as u32).div_ceil(SHEET_COLUMNS);
    let (sheet_w, sheet_h) = (tile_w * SHEET_COLUMNS, tile_h * rows);
    let mut sheet = vec![0_u8; (sheet_w * sheet_h * 4) as usize];

    for (index, shot) in shots.iter().enumerate() {
        if shot.size.width != width || shot.size.height != height {
            continue;
        }
        let (column, row) = (index as u32 % SHEET_COLUMNS, index as u32 / SHEET_COLUMNS);
        for y in 0..tile_h {
            for x in 0..tile_w {
                // Each tile pixel is the average of a block of the frame.
                let mut sum = [0_u32; 4];
                for dy in 0..SHEET_COLUMNS {
                    for dx in 0..SHEET_COLUMNS {
                        let at = (((y * SHEET_COLUMNS + dy) * width + x * SHEET_COLUMNS + dx) * 4)
                            as usize;
                        for channel in 0..4 {
                            sum[channel] += u32::from(shot.bytes[at + channel]);
                        }
                    }
                }
                let to = (((row * tile_h + y) * sheet_w + column * tile_w + x) * 4) as usize;
                for channel in 0..4 {
                    sheet[to + channel] = (sum[channel] / (SHEET_COLUMNS * SHEET_COLUMNS)) as u8;
                }
            }
        }
    }

    if let Some(parent) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, sheet_w, sheet_h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&sheet)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_has_its_own_name_and_the_frames_run_forwards() {
        let steps = steps();
        for (index, step) in steps.iter().enumerate() {
            assert!(
                steps[index + 1..]
                    .iter()
                    .all(|other| other.name != step.name),
                "{} appears twice",
                step.name
            );
        }
        assert!(FILM_FRAMES.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(FILM_FRAMES.len() as u32 % SHEET_COLUMNS, 0);
    }

    #[test]
    fn the_filmstrip_keeps_exactly_its_old_steps_in_their_old_order() {
        let film: Vec<&str> = steps()
            .iter()
            .filter(|step| matches!(step.used, Use::Both | Use::Film))
            .map(|step| step.name)
            .collect();
        assert_eq!(
            film,
            [
                "open_spotify",
                "close_spotify",
                "open_lights",
                "open_light_detail",
                "close_light_detail",
                "close_lights",
                "open_cameras",
                "close_cameras",
                "open_weather",
                "keyboard_in",
                "keyboard_out",
                "close_weather",
                "open_settings",
                "close_settings",
                "banner_in",
                "banner_out",
                "doorbell_in",
                "doorbell_out",
                "open_sonos_then_close_early",
                "reduce_motion_open_spotify",
                "reduce_motion_close_spotify",
                "setup_open",
                "setup_greeting_written",
                "setup_push_from_hello",
                "setup_push_forward",
                "setup_push_back",
                "setup_reduce_motion_push",
                "setup_push_to_welcome",
                "setup_get_started",
            ]
        );
    }

    #[test]
    fn the_benchmark_rests_on_home_weather_and_settings_and_moves_every_settings_page_both_ways() {
        let steps = steps();
        let bench: Vec<&str> = steps
            .iter()
            .filter(|step| step.used != Use::Film)
            .map(|step| step.name)
            .collect();
        for name in ["rest_home", "rest_weather", "rest_settings", "open_sonos"] {
            assert!(bench.contains(&name), "{name} is missing");
        }
        let to = bench
            .iter()
            .filter(|name| name.starts_with("settings_to_"))
            .count();
        let back = bench
            .iter()
            .filter(|name| name.starts_with("settings_") && name.ends_with("_back"))
            .count();
        assert_eq!(to, back, "every page has a way back");
    }
}
