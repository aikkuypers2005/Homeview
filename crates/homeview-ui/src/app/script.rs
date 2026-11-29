//! Scripted runs that open and close everything without a pointer.
//!
//! `--filmstrip DIR` steps the animation clock by hand and saves, for every transition, one
//! picture holding sixteen frames of it: exactly what a 60-frames-a-second screen would show.
//! `--bench FILE` runs the same transitions in real time and writes how evenly their frames
//! arrived. Both use the sample home and never touch real devices or saved settings.

use std::time::Instant;

use homeview_core::events::HomeEvent;
use homeview_core::models::DoorbellAlert;
use iced::window::Screenshot;
use iced::Task;

use super::{HomeviewApp, Message, Page, SetupMessage, SetupStep};
use crate::motion::probe::{self, Pacing};
use crate::motion::{clock, source};
use crate::views::keyboard::{KeyPress, KeyboardTarget};

/// Which scripted run was asked for, and where its output goes.
#[derive(Debug, Clone)]
pub enum ScriptKind {
    Filmstrip(String),
    Bench(String),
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
}

fn steps() -> Vec<Step> {
    let step = |name, press, message| Step {
        name,
        press,
        act: Act::Send(message),
        then: None,
        pace: 1,
    };
    let act = |name, act| Step {
        name,
        press: None,
        act,
        then: None,
        pace: 1,
    };
    let setup = Message::Setup;
    vec![
        step(
            "open_spotify",
            Some("dock_spotify"),
            Message::OpenSpotifyDrawer,
        ),
        step("close_spotify", None, Message::CloseModal),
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
        step("close_cameras", None, Message::CloseModal),
        step(
            "open_weather",
            Some("weather_card"),
            Message::OpenWeatherApp,
        ),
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
        step("close_settings", None, Message::CloseSettings),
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
        },
        Step {
            name: "reduce_motion_open_spotify",
            press: Some("dock_spotify"),
            act: Act::Reduced(true, Message::OpenSpotifyDrawer),
            then: None,
            pace: 1,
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
    ]
}

enum Phase {
    /// Letting the last transition come to rest.
    Settle(u32),
    /// Waiting for a frame that shows the current moment.
    Draw(u32),
    /// A picture of the current frame has been asked for.
    AwaitShot,
}

pub struct ScriptRun {
    kind: ScriptKind,
    steps: Vec<Step>,
    step: usize,
    phase: Phase,
    /// Which of `FILM_FRAMES` is being captured.
    shot: usize,
    shots: Vec<Screenshot>,
    /// Benchmark: when the running transition was started, and the beats left to wait first.
    tapped: Option<Instant>,
    warm_up: u32,
    rows: Vec<(&'static str, Option<Pacing>)>,
}

impl ScriptRun {
    /// `only` keeps just the transitions whose names contain that text.
    pub fn new(kind: ScriptKind, only: Option<&str>) -> Self {
        source::enable_script();
        let mut steps = steps();
        if let Some(only) = only {
            steps.retain(|step| step.name.contains(only));
        }
        match kind {
            ScriptKind::Filmstrip(_) => clock::use_manual_from(clock::SCRIPT_START),
            ScriptKind::Bench(_) => probe::enable(),
        }
        Self {
            kind,
            steps,
            step: 0,
            phase: Phase::Settle(SETTLE_FRAMES),
            shot: 0,
            shots: Vec::new(),
            tapped: None,
            warm_up: WARM_UP_BEATS,
            rows: Vec::new(),
        }
    }

    pub fn is_filmstrip(&self) -> bool {
        matches!(self.kind, ScriptKind::Filmstrip(_))
    }
}

fn screenshot() -> Task<Message> {
    iced::window::get_latest().and_then(|id| iced::window::screenshot(id).map(Message::ScriptShot))
}

impl HomeviewApp {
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
        }
    }

    /// Starts the current step: "taps" its source and does what the tap would do.
    fn script_start(&mut self, run: &mut ScriptRun) -> Task<Message> {
        let step = &run.steps[run.step];
        if !source::script_press(step.press) {
            tracing::warn!("{}: nothing named {:?} is on screen", step.name, step.press);
        }
        let act = step.act.clone();
        run.tapped = Some(Instant::now());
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

    /// Benchmark: time for the next transition.
    pub(super) fn script_beat(&mut self) -> Task<Message> {
        let Some(mut run) = self.script.take() else {
            return Task::none();
        };
        if run.warm_up > 0 {
            run.warm_up -= 1;
            probe::take();
            self.script = Some(run);
            return Task::none();
        }
        // What the transition that has just finished looked like.
        if let Some(tapped) = run.tapped.take() {
            let name = run.steps[run.step].name;
            run.rows.push((name, probe::pacing(tapped, &probe::take())));
            run.step += 1;
        }
        // Steps that change their mind part-way are for the filmstrip only.
        while run
            .steps
            .get(run.step)
            .is_some_and(|step| step.then.is_some())
        {
            run.step += 1;
        }
        let task = if run.step >= run.steps.len() {
            if let ScriptKind::Bench(path) = &run.kind {
                match std::fs::write(path, bench_report(&run.rows)) {
                    Ok(()) => tracing::info!("Saved benchmark to {path}"),
                    Err(err) => tracing::warn!("Could not save {path}: {err:#}"),
                }
            }
            iced::exit()
        } else {
            self.script_start(&mut run)
        };
        self.script = Some(run);
        task
    }
}

/// The benchmark's results as a table.
fn bench_report(rows: &[(&'static str, Option<Pacing>)]) -> String {
    let mut out = String::from(
        "transition                      first frame   frames   median    worst    late\n",
    );
    let mut all_late = 0.0;
    let mut measured = 0;
    for (name, pacing) in rows {
        match pacing {
            Some(p) => {
                out.push_str(&format!(
                    "{name:<30} {:>9.1} ms {:>8} {:>6.1} ms {:>6.1} ms {:>6.1}%\n",
                    p.first_frame_ms,
                    p.frames,
                    p.median_ms,
                    p.worst_ms,
                    p.late_share * 100.0
                ));
                all_late += p.late_share;
                measured += 1;
            }
            None => out.push_str(&format!("{name:<30} (no moving frames)\n")),
        }
    }
    if measured > 0 {
        out.push_str(&format!(
            "\nlate frames over all transitions: {:.1}%\n",
            all_late / measured as f32 * 100.0
        ));
    }
    out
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
    fn the_report_has_a_line_for_every_transition() {
        let pacing = Pacing {
            first_frame_ms: 4.2,
            frames: 31,
            median_ms: 16.7,
            worst_ms: 17.9,
            late_share: 0.0,
        };
        let report = bench_report(&[("open_spotify", Some(pacing)), ("banner_out", None)]);
        assert!(report.contains("open_spotify"));
        assert!(report.contains("16.7 ms"));
        assert!(report.contains("banner_out"));
        assert!(report.contains("late frames over all transitions: 0.0%"));
    }
}
