// Guard against compiling with CPU features absent on the Raspberry Pi 4 (whose
// Cortex-A72 lacks the optional ARMv8 Crypto extensions enabled by -C target-cpu=cortex-a72).
#[cfg(all(
    target_arch = "aarch64",
    target_os = "linux",
    any(
        target_feature = "aes",
        target_feature = "sha2",
        target_feature = "sha3",
        target_feature = "lse",
        target_feature = "dotprod",
        target_feature = "sve"
    )
))]
compile_error!(
    "Refusing to build aarch64 Linux binary with optional CPU features (aes, sha2, sha3, lse, dotprod, or sve): the Raspberry Pi 4 lacks these instructions and will crash with SIGILL (exit 132). Build for plain 64-bit ARM without target-cpu."
);

mod app;
mod backlight;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod blank_cursor;
mod compositor;
mod graphics;
mod motion;
mod theme;
mod views;
mod widgets;

use homeview_core::config::HomeviewConfig;
use homeview_core::prefs_store::PersistedPrefs;
use iced::{window, Size};
use tracing_subscriber::EnvFilter;

use crate::app::{ActiveScreen, BenchPlan, HomeviewApp, RunFlags, ScriptKind, SmokeTestPlan};

fn build_log_filter(rust_log: Option<&str>) -> EnvFilter {
    let mut filter = match rust_log {
        Some(spec) => EnvFilter::new(spec),
        None => EnvFilter::new(
            "info,wgpu_hal=off,wgpu_core=warn,iced_wgpu=warn,iced_winit::program=warn,homeview=debug",
        ),
    };
    // `iced_winit::program` logs `WindowAttributes` with `{:#?}` at INFO when opening the
    // window, which prints all 262,144 RGBA bytes of our 256x256 icon one number per line
    // (~245k dropped lines in journald on the Pi under `RUST_LOG=info,homeview=debug`).
    // Silence that target unless the caller explicitly asked for `iced_winit` logs.
    if !rust_log.is_some_and(|spec| spec.contains("iced_winit")) {
        if let Ok(directive) = "iced_winit::program=warn".parse() {
            filter = filter.add_directive(directive);
        }
    }
    filter
}

fn main() -> iced::Result {
    let rust_log = std::env::var("RUST_LOG").ok();
    tracing_subscriber::fmt()
        .with_env_filter(build_log_filter(rust_log.as_deref()))
        .init();

    let mut cfg = HomeviewConfig::load_or_default();
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--language") {
        let known: Vec<&str> = homeview_i18n::languages().iter().map(|l| l.code).collect();
        match args.get(pos + 1) {
            Some(code) if homeview_i18n::set_language(code) => {}
            Some(code) => {
                eprintln!(
                    "Unknown language \"{code}\". Available languages: {}",
                    known.join(", ")
                );
                std::process::exit(1);
            }
            None => {
                eprintln!(
                    "Missing language code after --language. Available languages: {}",
                    known.join(", ")
                );
                std::process::exit(1);
            }
        }
    }
    if args.iter().any(|a| a == "--fullscreen") {
        cfg.display.fullscreen = true;
    }
    // Keep the mouse pointer invisible on fullscreen touch displays (Pi kiosk)
    // while leaving normal windowed desktop runs untouched.
    if cfg.display.fullscreen {
        blank_cursor::hide_cursor_for_fullscreen();
    }

    let mut smoke_test = SmokeTestPlan::default();
    if let Some(pos) = args.iter().position(|a| a == "--smoke-test-dir") {
        if let Some(dir) = args.get(pos + 1) {
            smoke_test.enabled = true;
            smoke_test.output_dir = dir.clone();
        }
    }
    smoke_test.only = args
        .iter()
        .position(|a| a == "--smoke-only")
        .and_then(|pos| args.get(pos + 1))
        .cloned();

    let start_screen = args
        .iter()
        .position(|a| a == "--start-screen")
        .and_then(|pos| args.get(pos + 1))
        .and_then(|name| match name.as_str() {
            "weather" => Some(ActiveScreen::Weather),
            "settings" => Some(ActiveScreen::Settings),
            "home" => Some(ActiveScreen::Home),
            _ => None,
        });

    let value_of = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|pos| args.get(pos + 1))
            .cloned()
    };
    let script = value_of("--filmstrip")
        .map(ScriptKind::Filmstrip)
        .or_else(|| {
            value_of("--bench").map(|path| {
                let mut plan = BenchPlan::new(path);
                // `--repeat N` and `--rest SECS` shape the benchmark; nothing else reads them.
                if let Some(repeat) = value_of("--repeat").and_then(|n| n.parse().ok()) {
                    plan.repeat = repeat;
                }
                if let Some(secs) = value_of("--rest").and_then(|n| n.parse().ok()) {
                    plan.rest_secs = secs;
                }
                plan.gpu_sync = args.iter().any(|a| a == "--gpu-sync");
                ScriptKind::Bench(plan)
            })
        });

    let flags = RunFlags {
        graphics: value_of("--graphics").and_then(|name| app::graphics_level(&name)),
        start_screen,
        script,
        script_only: value_of("--only"),
        setup: args.iter().any(|a| a == "--setup"),
        language_given: args.iter().any(|a| a == "--language"),
        demo: args.iter().any(|a| a == "--demo"),
        capture: args
            .iter()
            .position(|a| a == "--capture")
            .and_then(|pos| args.get(pos + 1))
            .cloned(),
        osk: if args.iter().any(|a| a == "--osk") {
            Some(true)
        } else if args.iter().any(|a| a == "--no-osk") {
            Some(false)
        } else {
            None
        },
    };

    // Whether drawn edges are smoothed is fixed when the window is made, so it follows the
    // graphics level that was saved the last time. Screenshot and scripted runs use defaults.
    // A scripted run asked to run at a given level sets it here too.
    let scripted = smoke_test.enabled || flags.script.is_some();
    let saved_level = if let Some(level) = flags.graphics.filter(|_| scripted) {
        level
    } else if smoke_test.enabled || flags.script.is_some() {
        Default::default()
    } else {
        PersistedPrefs::load(std::path::Path::new(PersistedPrefs::DEFAULT_PATH))
            .system
            .graphics
    };
    let smooth_edges = graphics::effects(saved_level).smooth_edges;

    let win_size = Size::new(cfg.display.width as f32, cfg.display.height as f32);
    let decorations = !cfg.display.fullscreen;

    // The measured forms time update and view for `--bench`, and are the plain ones otherwise.
    iced::application(
        HomeviewApp::title,
        HomeviewApp::measured_update,
        HomeviewApp::measured_view,
    )
    .subscription(HomeviewApp::subscription)
    .theme(HomeviewApp::theme)
    .font(include_bytes!("../assets/fonts/Inter-Light.ttf").as_slice())
    .font(include_bytes!("../assets/fonts/Inter-Regular.ttf").as_slice())
    .font(include_bytes!("../assets/fonts/Inter-SemiBold.ttf").as_slice())
    .font(include_bytes!("../assets/fonts/Inter-Bold.ttf").as_slice())
    // Handwriting, for the greetings on Hello only.
    .font(include_bytes!("../assets/fonts/Borel-Regular.ttf").as_slice())
    .default_font(theme::FONT_REGULAR)
    .antialiasing(smooth_edges)
    .window(window::Settings {
        size: win_size,
        // The logo, for the title bar and the taskbar on a desktop.
        icon: window::icon::from_file_data(
            include_bytes!("../../../assets/logo/homeview-256.png"),
            None,
        )
        .ok(),
        min_size: Some(Size::new(1024.0, 600.0)),
        decorations,
        resizable: true,
        ..window::Settings::default()
    })
    .run_with(move || HomeviewApp::boot(cfg, smoke_test, flags))
}

#[cfg(test)]
mod tests {
    use super::build_log_filter;

    #[test]
    fn startup_log_filter_silences_window_icon_dump_while_keeping_homeview_debug() {
        let from_pi_env = build_log_filter(Some("info,homeview=debug")).to_string();
        assert!(from_pi_env.contains("iced_winit::program=warn"));
        assert!(from_pi_env.contains("homeview=debug"));

        let default = build_log_filter(None).to_string();
        assert!(default.contains("iced_winit::program=warn"));
        assert!(default.contains("homeview=debug"));

        let explicit = build_log_filter(Some("info,iced_winit=debug")).to_string();
        assert!(!explicit.contains("iced_winit::program=warn"));
    }
}
