# Homeview

A full-screen smart-home touch interface written in Rust (`iced` + `wgpu`), designed for a
10.1" 1920×1200 touchscreen on a Raspberry Pi 4 and developed on Windows.

## What works today

| Area | Status |
|---|---|
| Weather (current, hourly, 10-day, city search) | **Live** from [Open-Meteo](https://open-meteo.com/), refreshed every 10 minutes. Falls back to a clearly labelled offline sample without a network. |
| Preferences (units, 24-hour clock, brightness, chime, accessibility, saved cities) | **Saved** to `config/preferences.json` and restored at start. |
| Doorbell chime | Plays through the default output device. The generated waveform is unit-tested; the sound itself has not been checked by ear on a Pi. |
| Phone setup portal | **Works**, but only records setup details. It does not sign in to any service. See below. |
| Lights, Sonos, Spotify, camera feeds, indoor sensors, thermostat | **Simulated preview.** The UI is complete and interactive, but it is driven by `homeview-core/src/simulator.rs`. Client code for Hue, WiZ, Sonos and Spotify exists in the workspace and is not yet connected. The Home Screen shows a "Preview data" label while this is the case. |
| Eufy doorbell ring events | Listener for `eufy-security-ws` is wired (enable in config) but **has not been tested against real hardware**. Camera video is not implemented. |
| Raspberry Pi deployment | Service files are in `deploy/`. **Not yet run on a Pi**: touch behaviour, backlight control and performance there are unverified. |

## Run

```powershell
cargo run -p homeview-ui
```

| Flag | Effect |
|---|---|
| `--fullscreen` | Start full screen (kiosk). |
| `--demo` | Start with sample integrations already set up, to preview those screens. |
| `--dev` | Show developer shortcuts (for example "Simulate Phone Setup"). |
| `--osk` / `--no-osk` | Force the on-screen keyboard on or off. It is on by default on Linux, where the panel has no keyboard. |
| `--start-screen weather\|settings` | Open on that screen. |
| `--smoke-test-dir <dir>` | Render every screen once, save a PNG of each to `<dir>`, and exit. |

Copy `config/homeview.example.toml` to `config/homeview.toml` to change the display size and
first-run defaults.

## Phone setup

Opening an integration under **Settings**, or **Settings → Network & Setup**, shows a QR code.
Scanning it with a phone on the same Wi-Fi opens a small page served by Homeview on port 8900
where you can enter which account or device that integration should use.

- The page is only reachable while that Settings screen is open; the port closes when you leave.
- Every request must carry the six-digit code from the QR. Codes last 10 minutes, work once, and
  are discarded after five wrong attempts.
- Details are stored in `config/accounts.json` on the device. **No password is requested or
  stored**, and nothing is sent to any third party.
- The connection is plain HTTP on your local network.

## Files Homeview writes

| File | Contents |
|---|---|
| `config/preferences.json` | Your settings and saved weather cities. |
| `config/accounts.json` | Setup details entered through the phone portal. |

Both are ignored by Git.

## Development

```powershell
cargo fmt --all -- --check
cargo test --workspace
cargo run -p homeview-ui -- --smoke-test-dir target/smoke-shots
```

The smoke run captures all screens, sheets, the doorbell alert, the on-screen keyboard, and the
Larger Text, Increase Contrast and 1080p variants. It uses fixed simulated data and never opens
a network port.

Workspace layout:

| Crate | Purpose |
|---|---|
| `homeview-core` | Models, events, the device simulator, weather model, preferences, pairing portal. |
| `homeview-climate` | Open-Meteo client, DS18B20 sensor reader. |
| `homeview-lighting`, `homeview-audio`, `homeview-cameras` | Device clients (not yet connected to the UI, apart from the chime and the Eufy ring listener). |
| `homeview-ui` | The application. |

The interface uses the [Inter](https://rsms.me/inter/) typeface, bundled under the SIL Open
Font License (`crates/homeview-ui/assets/fonts/Inter-LICENSE.txt`).

## Deploying to a Raspberry Pi 4

These steps are written but have not been exercised on a Pi yet.

1. Cross-compile for 64-bit Raspberry Pi OS:
   ```bash
   cross build --release -p homeview-ui --target aarch64-unknown-linux-gnu
   ```
2. Copy `target/aarch64-unknown-linux-gnu/release/homeview` and `config/` to `/opt/homeview/`.
3. Install the kiosk service and the backlight rule from `deploy/`:
   ```bash
   sudo apt install cage
   sudo cp deploy/99-backlight.rules /etc/udev/rules.d/
   sudo cp deploy/homeview.service /etc/systemd/system/
   sudo systemctl enable --now homeview.service
   ```
