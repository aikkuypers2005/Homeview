mod app;
mod backlight;
mod compositor;
mod motion;
mod theme;
mod views;
mod widgets;

use homeview_core::config::HomeviewConfig;
use iced::{window, Size};
use tracing_subscriber::EnvFilter;

use crate::app::{ActiveScreen, HomeviewApp, RunFlags, SmokeTestPlan};

fn main() -> iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| {
            EnvFilter::new("info,wgpu_hal=off,wgpu_core=warn,iced_wgpu=warn,homeview=debug")
        }))
        .init();

    let mut cfg = HomeviewConfig::load_or_default();
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--fullscreen") {
        cfg.display.fullscreen = true;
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

    let flags = RunFlags {
        start_screen,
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

    let win_size = Size::new(cfg.display.width as f32, cfg.display.height as f32);
    let decorations = !cfg.display.fullscreen;

    iced::application(HomeviewApp::title, HomeviewApp::update, HomeviewApp::view)
        .subscription(HomeviewApp::subscription)
        .theme(HomeviewApp::theme)
        .font(include_bytes!("../assets/fonts/Inter-Light.ttf").as_slice())
        .font(include_bytes!("../assets/fonts/Inter-Regular.ttf").as_slice())
        .font(include_bytes!("../assets/fonts/Inter-SemiBold.ttf").as_slice())
        .font(include_bytes!("../assets/fonts/Inter-Bold.ttf").as_slice())
        .default_font(theme::FONT_REGULAR)
        .antialiasing(true)
        .window(window::Settings {
            size: win_size,
            min_size: Some(Size::new(1024.0, 600.0)),
            decorations,
            resizable: true,
            ..window::Settings::default()
        })
        .run_with(move || HomeviewApp::boot(cfg, smoke_test, flags))
}
