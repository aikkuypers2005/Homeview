# Homeview

A full-screen smart-home touch interface written in Rust (`iced` + `wgpu`), designed for a
10.1" 1920×1200 touchscreen on a Raspberry Pi 4 and developed on Windows.

## What works today

| Area | Status |
|---|---|
| Weather (current, hourly, 10-day, city search) | **Live** from [Open-Meteo](https://open-meteo.com/), refreshed every 10 minutes. |
| Lights: Philips Hue and WiZ | Found on your network and controlled directly. Written against the makers' published interfaces and tested against local stand-ins. **Not yet tried with real bulbs.** |
| Music: Sonos and Spotify | Sonos speakers are found on your network; Spotify signs in through the phone page. Tested against local stand-ins. **Not yet tried with a real speaker or account.** |
| Cameras and doorbell: Eufy | Through the `eufy-security-ws` helper (see `deploy/docker-compose.eufy.yml`). Live video needs `ffmpeg`. Tested against a local stand-in. **Not yet tried with real cameras.** |
| Indoor temperature | DS18B20 sensors on the Pi. No thermostat is supported yet; the code has a place to plug one in. |
| Preferences (units, clock, brightness, chime, accessibility, graphics level, saved cities) | **Saved** to `config/preferences.json` and restored at start. |
| Home Screen | The forecast and the lights share the left half, one above the other; every light of every make (Hue and WiZ) is on the one lights card. The room's temperature takes the right half. |
| Movement | Cards and apps grow out of the button that was tapped and shrink back into it, on springs that can be interrupted at any moment. Lists carry on when flicked and stretch at their ends. See [How it moves](#how-it-moves). |
| Raspberry Pi | Service files are in `deploy/`. **Not yet run on a Pi**: touch, the backlight, blur and speed there are unverified. |

Until something is set up, its place on the Home Screen says what to do instead of showing
sample data. To look around without any devices, start with `--demo`.

## Run

```powershell
cargo run -p homeview-ui
```

| Flag | Effect |
|---|---|
| `--fullscreen` | Start full screen (kiosk). |
| `--demo` | Show a sample home instead of connecting to real devices. Nothing is saved. |
| `--osk` / `--no-osk` | Force the on-screen keyboard on or off. It is on by default on Linux, where the panel has no keyboard. |
| `--start-screen weather\|settings` | Open on that screen. |
| `--capture <file>` | Save one picture of the real screen after five seconds, and exit. |
| `--smoke-test-dir <dir>` | Draw every screen of the sample home once, save a PNG of each to `<dir>`, and exit. Add `--smoke-only <text>` to keep only the screens whose names contain `<text>`. |
| `--filmstrip <dir>` | Run every transition of the sample home and save sixteen frames of each as one picture, exactly as a 60-frames-a-second screen would show them. |
| `--bench <file>` | Run every transition in real time and write how evenly its frames arrived. |
| `--only <text>` | With `--filmstrip` or `--bench`: keep only the transitions whose names contain `<text>` (for example `spotify`). |

Copy `config/homeview.example.toml` to `config/homeview.toml` to change the display size and
first-run defaults.

## Setting up devices

Open **Settings** and pick the device family.

- **Philips Hue**: Homeview looks for the Bridge, then asks you to press the button on it.
- **Sonos**: Homeview looks for speakers and lists them; pick one.
- **WiZ**: Homeview looks for bulbs. Names and rooms are given on the phone page.
- **Spotify**: scan the QR code and follow the phone page. It asks for the client ID of a
  Spotify developer app (your own), then sends you to Spotify to sign in.
- **Eufy**: start the helper from `deploy/docker-compose.eufy.yml` (it signs in to Eufy with
  your account, on your own machine), then give Homeview its address.

The phone page is served by Homeview on port 8900 and is only reachable while that Settings
screen is open. Every request must carry the code from the QR. Codes last 10 minutes and are
discarded after five wrong attempts. The connection is plain HTTP on your local network.
**No password is ever asked for or stored by Homeview.**

## Files Homeview writes

| File | Contents |
|---|---|
| `config/preferences.json` | Your settings and saved weather cities. |
| `config/accounts.json` | Which devices are set up: names, addresses, rooms. |
| `config/secrets.json` | Keys that let Homeview talk to those devices (the Hue Bridge key, Spotify tokens). Treat it like a password file. |

All three are ignored by Git.

## How it moves

Everything that moves is described by springs in one file,
[`crates/homeview-ui/src/motion/tuning.rs`](crates/homeview-ui/src/motion/tuning.rs): how
long each move takes, how much it bounces, how dark the screen behind a card gets. Change a
number there to change the feel.

- A card or an app is photographed once when it starts to move; the picture is then moved,
  scaled and faded on the graphics chip. Nothing is laid out or redrawn while it moves.
- Reading the screen back (for those pictures, and for the blur behind cards and the Dock)
  needs a small extension to the renderer. It lives in `vendor/iced_wgpu`, a copy of
  `iced_wgpu` 0.13.5 with the changes listed in `vendor/iced_wgpu/PATCH.md`.
- Where the graphics driver cannot read the screen back (Direct3D 12 and OpenGL), cards
  slide in over a dimmed screen instead and surfaces are solid. Setting the environment
  variable `HOMEVIEW_NO_FRAME_READ=1` forces that behaviour.
- Every rounded corner follows Apple's continuous curve rather than a quarter circle: it
  starts further back along each edge and bends in gradually. That is part of the patched
  renderer too, so it applies to every panel and button.
- **Settings → Display & Brightness → Graphics** chooses how much is asked of the graphics
  chip. *Automatic* uses everything on a desktop and leaves blur and edge smoothing out on a
  Raspberry Pi, and turns effects down by itself if transitions keep coming out slow.
- **Settings → General → Reduce Motion** replaces the zooms with cross-fades.

To see how it performs on your machine:

```powershell
cargo run --release -p homeview-ui -- --bench bench.txt
```

It takes about half a minute and keeps its window in front while it runs. For each
transition it reports the time from the tap to the first frame, the usual and the worst
time between frames, and the share of late frames. On a 60 Hz screen the usual time should
be close to 16.7 ms.

## Development

```powershell
cargo fmt --all -- --check
cargo test --workspace
cargo run -p homeview-ui -- --smoke-test-dir target/smoke-shots
cargo run -p homeview-ui -- --filmstrip target/film
```

The smoke run captures all screens, cards, the doorbell, the on-screen keyboard, and the
Larger Text, Increase Contrast and 1080p variants. Like the filmstrip and the benchmark it
uses the sample home with fixed data, opens no network port and leaves saved settings alone.

`cargo run` builds with optimisation (see `[profile.dev]` in `Cargo.toml`), so the app runs
at a realistic speed while developing. The first build takes a few minutes.

Workspace layout:

| Crate | Purpose |
|---|---|
| `homeview-core` | Models, events, the sample home, weather model, preferences, phone setup page. |
| `homeview-hub` | Runs the real devices: discovery, setup, and keeping the screen up to date. |
| `homeview-lighting`, `homeview-audio`, `homeview-cameras`, `homeview-climate` | Clients for Hue and WiZ; Sonos, Spotify and the chime; Eufy and RTSP; Open-Meteo and DS18B20. |
| `homeview-ui` | The application. `src/motion` holds the springs, the stage that runs transitions, and the scrolling list; `src/compositor` holds the pictures and blur. |
| `vendor/iced_wgpu` | The patched renderer (not a workspace member). |

The interface uses the [Inter](https://rsms.me/inter/) typeface, bundled under the SIL Open
Font License (`crates/homeview-ui/assets/fonts/Inter-LICENSE.txt`).

## Deploying to a Raspberry Pi 4

These steps are written but have not been exercised on a Pi yet.

1. Cross-compile for 64-bit Raspberry Pi OS (`.cargo/config.toml` tunes the build for the
   Pi 4's processor):
   ```bash
   cross build --release -p homeview-ui --target aarch64-unknown-linux-gnu
   ```
2. Copy `target/aarch64-unknown-linux-gnu/release/homeview` and `config/` to `/opt/homeview/`.
3. Install the kiosk service and the backlight rule from `deploy/`:
   ```bash
   sudo apt install cage ffmpeg
   sudo cp deploy/99-backlight.rules /etc/udev/rules.d/
   sudo cp deploy/homeview.service /etc/systemd/system/
   sudo systemctl enable --now homeview.service
   ```
4. Check the speed on the Pi itself, over SSH with the service stopped:
   ```bash
   cd /opt/homeview && cage -s -- ./homeview --fullscreen --bench /tmp/bench.txt; cat /tmp/bench.txt
   ```
   If the usual time between frames is well above 16.7 ms, choose **Balanced** or **Reduced**
   under Settings → Display & Brightness → Graphics (Automatic steps down by itself after a
   few slow transitions).

The service asks for the Pi's Vulkan driver, which is the one that can blur what is behind
cards. If the screen stays black, change `WGPU_BACKEND=vulkan` to `gl` in
`/etc/systemd/system/homeview.service`.
