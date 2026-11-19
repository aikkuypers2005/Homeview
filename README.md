# Homeview — Apple HomePod / HomePad Smart Home UI in Rust

A 100% native Rust fullscreen smart-home touch interface built for a **10.1" (`1920x1200` / `1920x1080`) touchscreen** running on a **Raspberry Pi 4 (4GB RAM)**, with first-class desktop simulation on **Windows**.

## Features

1. **Philips Hue & WiZ Lighting (`homeview-lighting`)** — Unified room & bulb tiles with Apple Home vertical pill dimmers, Kelvin color temperature presets, and Hue/WiZ RGB scenes (`CLIP v2 HTTPS` + `UDP :38899`).
2. **Sonos Soundbar (`homeview-audio`)** — Tactile horizontal pill volume control, mute toggle, and playback transport via local UPnP SOAP (`port 1400`).
3. **Spotify on Sonos (`homeview-audio`)** — Curated playlist & track browser with live search, targeting your Sonos Soundbar and dynamically shifting the background **WGSL HomePod Plasma Aura** to match album colors.
4. **Anker / Eufy Cameras & Doorbell (`homeview-cameras`)** — Dual live camera tiles, tap-to-expand fullscreen view, and automatic **Fullscreen Doorbell Takeover** with a synthesized harmonic chime played over the Raspberry Pi's attached speaker (`rodio`).
5. **Thermostat Setpoint & Dual Temperature Sensors (`homeview-climate`)** — Interactive `270°` circular thermostat dial (`+`/`-` + arc drag + `Heat`/`Auto`/`Eco`/`Off` modes), combining a local **Raspberry Pi sensor** (`DS18B20` 1-Wire / sysfs) with an **External Climate API**.
6. **Fullscreen Apple iPadOS Settings & QR Account Login (`homeview-core::qr_portal`)** — Fullscreen two-column Dark Mode Settings screen with System Settings (`General`, `Wi-Fi & Pairing`, `Display & Brightness`, `Sounds & Chime`, `Climate & Sensors`) and App panes (`Spotify`, `Sonos`, `Eufy Security`, `Philips Hue`, `WiZ`). Disconnected apps generate scannable local Wi-Fi QR codes (`http://<lan-ip>:8900/pair/<app>`) so users can log in from their phone, inspect signed-in accounts, and sign out (`config/accounts.json`).

## Quick Start (Windows Development)

```powershell
cargo run -p homeview-ui
```

To launch directly in fullscreen kiosk mode:

```powershell
cargo run -p homeview-ui -- --fullscreen
```

Copy `config/homeview.example.toml` to `config/homeview.toml` to customize display size, speaker settings, and live device IPs.

## Deploying to Raspberry Pi 4 (4GB RAM)

1. Cross-compile for 64-bit Raspberry Pi OS (`aarch64-unknown-linux-gnu`):
   ```bash
   cross build --release -p homeview-ui --target aarch64-unknown-linux-gnu
   ```
2. Copy `target/aarch64-unknown-linux-gnu/release/homeview` and `config/homeview.toml` to `/opt/homeview/` on the Pi.
3. Install the Wayland kiosk service and touchscreen backlight rule from `deploy/`:
   ```bash
   sudo apt install cage
   sudo cp deploy/99-backlight.rules /etc/udev/rules.d/
   sudo cp deploy/homeview.service /etc/systemd/system/
   sudo systemctl enable --now homeview.service
   ```
