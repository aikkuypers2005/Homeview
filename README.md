<p align="center">
  <img src="docs/cover.jpg" alt="Homeview running on a silver aluminum tabletop smart-home display showing Amsterdam weather, lights, room temperature, and the app dock" width="100%">
</p>

<h1 align="center">Homeview</h1>

<p align="center">
  <b>Your smart home, on one calm touch screen.</b><br>
  A full-screen smart-home display written in Rust, built for a Raspberry Pi 4 or 5 with a 10.1" touchscreen.
</p>

<p align="center">
  <a href="#install-homeos"><b>Install HomeOS</b></a>
  &nbsp;·&nbsp;
  <a href="https://github.com/aikkuypers2005/Homeview/releases"><b>Releases</b></a>
  &nbsp;·&nbsp;
  <a href="#run-on-your-computer"><b>Run on your computer</b></a>
</p>

Homeview is a native smart-home interface written in Rust (`iced` + `wgpu`), designed for a 10.1" 1920×1200 touchscreen on a Raspberry Pi and developed on Windows. Everything runs locally on the display with smooth spring transitions, continuous rounded corners, and no mouse pointer.

You can flash **HomeOS** onto an SD card to turn a Raspberry Pi into a dedicated appliance that boots straight from the Homeview logo into the full-screen interface — with no desktop, no console text, and no login prompt — or run Homeview on Raspberry Pi OS or Windows. The interface is available in **English** and **Dutch**.

## Screenshots

| | |
|:---:|:---:|
| ![Homeview Home Screen with Amsterdam forecast, lights, indoor temperature graph, and app dock](docs/shot-home.png)<br>Home Screen: live forecast, lights, room temperature, and app dock | ![Weather app with hourly and 10-day forecast, UV index, wind compass, and pressure gauge](docs/shot-weather.png)<br>Weather: hourly and 10-day forecast, wind compass, pressure, and UV gauges |
| ![Light detail card with brightness pill slider, white temperature presets, and color swatches over a blurred backdrop](docs/shot-lights.png)<br>Lights: brightness slider, white temperature, and color presets | ![Sonos now-playing sheet with glowing album art, playback buttons, and volume slider](docs/shot-sonos.png)<br>Music: Sonos playback controls with animated cover glow and volume slider |
| ![Spotify sheet showing playlists, recently played tracks, and search bar](docs/shot-spotify.png)<br>Spotify: playlists, recently played tracks, and search | ![Front Doorbell live camera alert with Dismiss, Keep Open, and Mute Chime buttons](docs/shot-doorbell.png)<br>Doorbell alert: live camera feed with chime controls |
| ![Settings screen showing General options, Wi-Fi, Display and Brightness, and device integrations](docs/shot-settings.png)<br>Settings: General, Wi-Fi, Display & Brightness, Updates, and integrations | ![Setup Assistant welcome screen displaying hello over a glowing pink and blue gradient](docs/shot-setup.png)<br>First start: the ten-step Setup Assistant opens with "hello" |

The screenshots show the built-in `--demo` sample home at 1920×1200; the cover picture is a product-style render.

## What works today

| Area | Status |
|---|---|
| HomeOS & Raspberry Pi 4B | **Verified on a real Raspberry Pi 4B** at 1920×1200: boots straight from the Homeview splash logo into Vulkan (`V3DV`), runs main transitions at 60 fps, hides the mouse pointer completely, and reconnects Wi-Fi automatically after a reboot. *Pi 5 is included in the same SD card image and checked in CI, not yet tried on physical Pi 5 hardware.* |
| Weather (current, hourly, 10-day, city search) | **Live** from [Open-Meteo](https://open-meteo.com/), refreshed every 10 minutes. |
| Lights: Philips Hue and WiZ | Found on your network and controlled directly. Written against the makers' published interfaces and tested against local stand-ins. **Not yet tried with real bulbs.** |
| Music: Sonos and Spotify | Sonos speakers are found on your network; Spotify signs in through the phone page. Tested against local stand-ins. **Not yet tried with a real speaker or account.** |
| Cameras and doorbell: Eufy | Through the `eufy-security-ws` helper (see [`deploy/docker-compose.eufy.yml`](deploy/docker-compose.eufy.yml)). Live video uses `ffmpeg`. Tested against a local stand-in. **Not yet tried with real cameras.** |
| Indoor temperature | DS18B20 1-Wire sensors on the Pi. No thermostat driver is wired up yet; the code has a place to plug one in. |
| Home Screen | Forecast and lights share the left half, one above the other; every light of every make (Hue and WiZ) lives on the single lights card. Indoor temperature takes the right half. |
| Movement | Cards and apps grow out of the button that was tapped and shrink back into it on interruptible springs. Lists carry on when flicked and stretch at their ends. See [How it moves](#how-it-moves). |
| Wi-Fi | Join on the display or from your phone via QR code (including a temporary *Homeview Setup* hotspot when offline). Tested on a real Raspberry Pi 4B with automatic reconnect after reboot. On Windows the pane shows the connection without changing it. See [Wi-Fi](#wi-fi). |
| Software Update | Signed GitHub releases in a Stable and an Experimental channel, with automatic rollback if a new version does not stay up. Tested against a local stand-in for GitHub. **Not yet run end-to-end on a Pi against a Stable release.** See [Software Update](#software-update). |
| Preferences, name, Restart, Shut Down | Saved to `config/preferences.json` and restored at start. Restart and Shut Down ask first under **Settings → General**. |

Until a device family is set up, its place on the Home Screen explains what to do instead of showing sample data. To explore without connecting any devices, start with `--demo`.

## Install HomeOS

The easiest way to run Homeview on a Raspberry Pi is **HomeOS**, a single ready-to-flash SD card image built on a minimal read-only Debian 13 base with safe A/B partitions and zero desktop clutter. One `HomeOS-*.img.xz` image supports **Pi 4B, Pi 400, CM4, Pi 5, Pi 500, and CM5**.

1. **Pi 4 only (once per board):** Make sure your Pi 4's bootloader EEPROM is from `2023-05-11` or newer so it supports A/B `tryboot`. If you are unsure, flash Raspberry Pi Imager's *Misc utility images → Bootloader (Pi 4 family) → SD Card Boot* onto a spare card and boot it once for ~10 seconds. *(Pi 5 works out of the box.)*
2. Download the latest `HomeOS-*.img.xz` from the [Releases page](https://github.com/aikkuypers2005/Homeview/releases).
3. Open **Raspberry Pi Imager**, choose **Use custom** as the OS, select the `.img.xz` file directly, pick your SD card, choose **No** to OS customisation, and write the card.
   *(When Windows later sees the card, ignore any prompt to format the Linux partitions — always click **Cancel**.)*
4. Insert the SD card into your Pi, connect your HDMI touchscreen and power, and turn it on. The first boot takes ~15–30 seconds while HomeOS prepares persistent storage, then opens the Setup Assistant automatically.

See [`os/README.md`](os/README.md) for the full HomeOS guide: SD card partition layout, reading `homeos-report.txt` on Windows, switching graphics mode via `homeos-settings.txt`, turning on temporary key-only SSH, and building the image yourself.

## First start

A new display starts in the **Setup Assistant**, which walks through ten steps:

1. **Hello** — greetings written in several languages over a slow glow; tap anywhere to begin.
2. **Language** — choose a language under its own name (`English`, `Nederlands`, …); tapping one switches straight away.
3. **Appearance** — choose a Text Size (**Default**, **Medium**, or **Large**) with live tile previews.
4. **Choose a Wi-Fi Network** — join a network on the display or from a phone, or choose **Continue Without Wi-Fi** (which asks first).
5. **Data & Privacy** — explains that everything stays on the display and which services it talks to (your devices, Open-Meteo, GitHub).
6. **Where Is This Display?** — search for your city; sets the weather city, °C or °F, 12- or 24-hour clock, and (on the Pi) the time zone.
7. **Name This Display** — pick a room (*Living Room*, *Kitchen*, *Hallway*, *Bedroom*, *Office*, or type another) so the display gets a name such as *Kitchen Homeview*.
8. **Keep Your Display Up to Date** — choose whether **Automatic Updates** should install new versions at night (off unless switched on).
9. **Add Your Devices** — searches for Philips Hue, WiZ, and Sonos, lets you set up any device family right away, or tap **Set Up Later in Settings**.
10. **Welcome to Homeview** — confirms the display is ready; tap **Get Started** to open the Home Screen.

Each choice is saved as it is made. If setup is interrupted before **Get Started**, the next start opens at **Hello** again with the choices made so far kept. Pass `--setup` to open the assistant again, or `--demo --setup` to try it without saving anything.

**Settings → General → Erase All Content and Settings** signs every device family out (and tells the hub to forget their keys and IDs), returns all settings to a new display's defaults, switches back to English, and starts setup again from **Hello**. The Wi-Fi network is kept so the display stays reachable.

## Setting up devices

Open **Settings** and pick the device family:

- **Philips Hue**: Homeview looks for the Bridge, then asks you to press the button on it.
- **Sonos**: Homeview looks for speakers and lists them; pick one.
- **WiZ**: Homeview looks for bulbs. Names and rooms are given on the phone page.
- **Spotify**: scan the QR code and follow the phone page. It asks for the client ID of your own Spotify developer app, then sends you to Spotify to sign in.
- **Eufy**: start the helper from [`deploy/docker-compose.eufy.yml`](deploy/docker-compose.eufy.yml) (it signs in to Eufy with your account on your own machine), then give Homeview its address.

The phone page is served by Homeview on port 8900 and is only reachable while that Settings screen is open. Every request must carry the code from the QR; codes last 10 minutes and are discarded after five wrong attempts. The connection is plain HTTP on your local network. **No password is ever asked for or stored by Homeview.**

## Wi-Fi

**Settings → Wi-Fi** lists the networks in range. There are two ways to join one:

- **On the display.** Tap the network, type its password on the on-screen keyboard and tap Join. (Shift twice keeps capitals on; `123` and then `#+=` reach the symbols.)
- **From your phone.** Tap **Set Up from Your Phone** and point your phone's camera at the QR code. It opens a page served by the display on port 8901 where you choose the network and type the password on your phone.

A display with no network at all opens a temporary setup network of its own called *Homeview Setup* (with a random password) and shows two QR codes: the first joins that network, the second opens the setup page. The setup network closes as soon as the display joins yours, when the card is closed, or after ten minutes.

Tap the connected network to see its details or forget it; **Other…** joins a hidden network. Passwords are handed straight to NetworkManager — Homeview never stores them, logs them, or places them on a command line.

## Software Update

**Settings → General → Software Update** has two tabs:

- **Stable.** When a new Stable version is published, the display asks once (*Update Now* or *Later*) and keeps a red badge on Settings until it is installed. With **Automatic Updates** enabled, a version that has waited a day installs itself at 02:00 if nobody has touched the screen for ten minutes.
- **Experimental.** Versions for trying things out. They appear only on this tab — no prompt, no badge, and never installed automatically. A display running one is offered **Go Back to Stable**.

Every update is checked against its SHA-256 hash and the Ed25519 signing key built into Homeview before replacing the binary. If a new version fails to stay up for a minute within three starts, the previous version is automatically restored and Settings reports it.

### Publishing an update

Once:

1. Ensure the `repository` line in [`Cargo.toml`](Cargo.toml) points to your public GitHub repository (`https://github.com/aikkuypers2005/Homeview`).
2. Generate the signing key pair:
   ```powershell
   cargo run -p homeview-system --example signing_key
   ```
   `homeview-signing.key` is the private half (ignored by Git — keep a safe backup and never share it). `deploy/update-key.pub` is the public half (commit it). **Displays only accept updates signed with this key.**
3. Store the private key as a GitHub Actions secret:
   ```powershell
   gh secret set HOMEVIEW_SIGNING_KEY < homeview-signing.key
   ```

For each release, with everything committed:

```powershell
.\scripts\release.ps1 0.2.0 -Notes "HomeOS SD card image.", "60 fps Pi 4 performance."
```

A plain version like `0.2.0` publishes to Stable; a prerelease suffix like `0.3.0-beta.1` publishes to Experimental. Add `-DryRun` to preview without pushing.

## Languages

Homeview includes **English** (`en`) and **Dutch** (`nl`). Switch anytime under **Settings → General → Language**, or start one run in another language with `--language <code>`.

To add a new language without touching Rust code:

```powershell
cargo run -p homeview-i18n --example new_language -- de Deutsch
```

Fill in the generated `lang/de.toml` file, then check for missing or unused entries with:

```powershell
cargo run -p homeview-i18n --example check
```

Left-to-right languages in Latin, Greek, or Cyrillic letters work by adding a file in `lang/`. See [`lang/README.md`](lang/README.md) for the format and [`lang/GLOSSARY.md`](lang/GLOSSARY.md) for the shared Dutch terms.

## How it moves

Everything that moves is driven by springs tuned in [`crates/homeview-ui/src/motion/tuning.rs`](crates/homeview-ui/src/motion/tuning.rs).

- Cards and apps are captured once when a transition begins and moved, scaled, and faded on the GPU without re-laying out widgets mid-flight.
- Frame readback (for card transitions and frosted glass blur behind sheets and the Dock) lives in a patched copy of `iced_wgpu` 0.13.5 under [`vendor/iced_wgpu`](vendor/iced_wgpu/PATCH.md).
- Where the graphics driver cannot read frames back (Direct3D 12 or OpenGL, or when `HOMEVIEW_NO_FRAME_READ=1` is set), cards slide cleanly over a dimmed backdrop instead.
- Every rounded corner uses Apple's continuous squircle curve in the patched renderer so it applies uniformly across every card, tile, and button.
- **Settings → Display & Brightness → Graphics** lets you choose *Automatic*, *Full*, *Balanced*, or *Reduced*. *Automatic* enables full effects on desktop and optimizes for the Pi's GPU automatically.
- **Settings → General → Reduce Motion** replaces zooms with cross-fades.

Benchmark transitions on your own machine:

```powershell
cargo run --release -p homeview-ui -- --bench bench.txt
```

## Run on your computer

Try the full interactive sample home on Windows or Linux without connecting any smart-home hardware:

```powershell
cargo run -p homeview-ui -- --demo
```

Or launch with your own local settings:

```powershell
cargo run -p homeview-ui
```

| Flag | Effect |
|---|---|
| `--fullscreen` | Start full screen (kiosk). On Linux/Wayland this also hides the mouse pointer automatically. |
| `--demo` | Show a sample home instead of connecting to real devices. Nothing is saved. |
| `--setup` | Open the first-start Setup Assistant even if this display is already set up. Combine with `--demo` to try it without saving. |
| `--language <code>` | Use that language for this run without saving (for example `--language nl`). |
| `--osk` / `--no-osk` | Force the on-screen keyboard on or off (automatic on Linux). |
| `--start-screen weather\|settings` | Open directly on that screen. |
| `--capture <file>` | Save one picture of the real screen after five seconds and exit. |
| `--smoke-test-dir <dir>` | Render every screen of the sample home to PNGs in `<dir>` and exit. Filter with `--smoke-only <text>`. |
| `--filmstrip <dir>` | Render every transition as a 16-frame strip at exact 60 fps steps. |
| `--bench <file>` | Measure live transition frame pacing and tap latency. |
| `--only <text>` | With `--filmstrip` or `--bench`, run only transitions whose names contain `<text>`. |
| `--graphics full\|balanced\|reduced` | Override the graphics tier for screenshot, filmstrip, or benchmark runs. |

Copy [`config/homeview.example.toml`](config/homeview.example.toml) to `config/homeview.toml` to change the window size or first-run defaults.

## Files Homeview writes

| File | Contents |
|---|---|
| `config/preferences.json` | Your settings and saved weather cities. |
| `config/accounts.json` | Which devices are set up: names, addresses, rooms. |
| `config/secrets.json` | Device tokens and keys (Hue Bridge key, Spotify tokens). Treat it like a password file. |

All three are ignored by Git.

## Development

```powershell
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo test --workspace
cargo run -p homeview-ui -- --smoke-test-dir target/smoke-shots
cargo run -p homeview-ui -- --filmstrip target/film
.\scripts\make-logo.ps1
```

`cargo run` optimizes dependencies in `[profile.dev]` so local runs stay responsive while keeping incremental builds fast.

The logo is drawn from [`crates/homeview-ui/src/widgets/logo.rs`](crates/homeview-ui/src/widgets/logo.rs); `scripts/make-logo.ps1` regenerates `assets/logo/homeview.svg`, the PNG icon sizes, and the HomeOS boot splash (`os/boot/homeos-splash.tga`). To test a freshly built branch live on a Raspberry Pi running HomeOS over SSH, use `scripts/pi.ps1` (`status`, `try`, `untry`, `bench`).

| Crate | Purpose |
|---|---|
| `homeview-core` | Models, events, the sample home, weather model, preferences, phone setup page. |
| `homeview-i18n` | Language tables (`lang/*.toml`), plural and date formatting, and translation checks. |
| `homeview-hub` | Runs the real devices: discovery, setup, and keeping the screen up to date. |
| `homeview-system` | Wi-Fi, software updates, power actions, and the Wi-Fi phone page. |
| `homeview-lighting`, `homeview-audio`, `homeview-cameras`, `homeview-climate` | Clients for Hue and WiZ; Sonos, Spotify and the chime; Eufy and RTSP; Open-Meteo and DS18B20. |
| `homeview-ui` | The application (`src/motion` for springs, transitions, and scroll physics; `src/compositor` for readback and blur). |
| `vendor/iced_wgpu` | Patched renderer with frame readback and continuous rounded corners (not a workspace member). |

The interface uses [Inter](https://rsms.me/inter/) (`crates/homeview-ui/assets/fonts/Inter-LICENSE.txt`) and the **Hello** greeting uses [Borel](https://github.com/RosaWagner/Borel) (`crates/homeview-ui/assets/fonts/Borel-LICENSE.txt`), both bundled under the SIL Open Font License.

## Manual install on Raspberry Pi OS

If you prefer installing Homeview on an existing 64-bit Raspberry Pi OS (Bookworm or newer, user `pi`) instead of flashing [HomeOS](#install-homeos), the systemd unit and polkit/udev rules live in `deploy/`:

1. Download the `aarch64` binary from the [Releases page](https://github.com/aikkuypers2005/Homeview/releases) (or cross-compile for plain `aarch64-unknown-linux-gnu` without `-C target-cpu=cortex-a72`, because Pi 4 lacks the optional ARMv8 Crypto instructions).
2. Install the binary and rollback guard in `/opt/homeview`:
   ```bash
   sudo mkdir -p /opt/homeview/config
   sudo install -m 755 homeview /opt/homeview/homeview
   sudo install -m 755 deploy/homeview-guard.sh /opt/homeview/homeview-guard.sh
   sudo chown -R pi:pi /opt/homeview
   ```
3. Install `cage`, `ffmpeg`, the backlight rule, the polkit rules, and the kiosk service:
   ```bash
   sudo apt install cage ffmpeg
   sudo cp deploy/99-backlight.rules /etc/udev/rules.d/
   sudo cp deploy/50-homeview-network.rules deploy/50-homeview-power.rules deploy/50-homeview-time.rules /etc/polkit-1/rules.d/
   sudo systemctl restart polkit
   sudo cp deploy/homeview.service /etc/systemd/system/
   sudo systemctl enable --now homeview.service
   ```
   The service defaults to `WGPU_BACKEND=vulkan`. If your screen stays black on a given Pi OS kernel/driver, switch `WGPU_BACKEND=vulkan` to `gl` in `/etc/systemd/system/homeview.service`.
