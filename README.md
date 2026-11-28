# Homeview

<img src="assets/logo/homeview-180.png" width="96" alt="The Homeview logo: a white house with a chimney and three sliders on a glowing tile">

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
| Wi-Fi | Chosen on the display: pick a network and type its password, or scan a QR code and do it on your phone. Written for NetworkManager, which Raspberry Pi OS uses. Its answers are read by code tested on written-out examples. **Not yet tried on a Pi.** On Windows the pane shows the connection and changes nothing. See [Wi-Fi](#wi-fi). |
| Software Update | New versions come from this project's GitHub releases, in a Stable and an Experimental channel, and are only installed if they are signed with your key. A version that will not start is replaced by the one before it. Tested against a local stand-in for GitHub. **Not yet installed on a Pi, and the release workflow has not run on GitHub yet.** See [Software Update](#software-update). |
| The display's name, Restart, Shut Down | Under Settings → General. Restart and Shut Down ask first. **Not yet tried on a Pi.** |
| Raspberry Pi | Service and permission files are in `deploy/`. **Not yet run on a Pi**: touch, the backlight, blur, speed, Wi-Fi, updates and restarting there are unverified. |

Until something is set up, its place on the Home Screen says what to do instead of showing
sample data. To look around without any devices, start with `--demo`.

## Run

```powershell
cargo run -p homeview-ui
```

| Flag | Effect |
|---|---|
| `--fullscreen` | Start full screen (kiosk). |
| `--demo` | Show a sample home instead of connecting to real devices. Wi-Fi and Software Update show sample networks and versions and change nothing. Nothing is saved. |
| `--setup` | Open the first-start Setup Assistant even if this display has already been set up. Add `--demo` to try it without saving anything. |
| `--language <code>` | Use that language for this run without saving the choice (for example `--language nl`). Exits with an error if the code is unknown. |
| `--osk` / `--no-osk` | Force the on-screen keyboard on or off. It is on by default on Linux, where the panel has no keyboard. |
| `--start-screen weather\|settings` | Open on that screen. |
| `--capture <file>` | Save one picture of the real screen after five seconds, and exit. |
| `--smoke-test-dir <dir>` | Draw every screen of the sample home once, save a PNG of each to `<dir>`, and exit. Add `--smoke-only <text>` to keep only the screens whose names contain `<text>`. |
| `--filmstrip <dir>` | Run every transition of the sample home and save sixteen frames of each as one picture, exactly as a 60-frames-a-second screen would show them. |
| `--bench <file>` | Run every transition in real time and write how evenly its frames arrived. |
| `--only <text>` | With `--filmstrip` or `--bench`: keep only the transitions whose names contain `<text>` (for example `spotify`). |

Copy `config/homeview.example.toml` to `config/homeview.toml` to change the display size and
first-run defaults.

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

Each choice is saved as it is made. If setup is interrupted before **Get Started**, the next
start opens at **Hello** again with the choices made so far kept. Displays that were already
set up before this version existed (an existing `config/preferences.json` without a saved setup
flag) skip the assistant; pass `--setup` to open it anyway, or `--demo --setup` to try it
without saving anything.

**Settings → General → Erase All Content and Settings** signs every device family out (and tells
the hub to forget their keys and IDs), returns all settings to a new display's defaults,
switches back to English, and starts setup again from **Hello**. The Wi-Fi network is kept so
the display stays reachable.

## Languages

Homeview includes **English** (`en`) and **Dutch** (`nl`). Switch anytime under **Settings →
General → Language**, or start one run in another language with `--language <code>`.

To add a new language without changing any Rust code:

```powershell
cargo run -p homeview-i18n --example new_language -- de Deutsch
```

Fill in the generated `lang/de.toml` file, then check for missing or unused texts with:

```powershell
cargo run -p homeview-i18n --example check
```

Languages written left-to-right in Latin, Greek, or Cyrillic letters work by adding a file in
`lang/`. Other scripts need a matching typeface added to the app because the interface uses
Inter, and right-to-left languages are not supported yet. See [`lang/README.md`](lang/README.md)
for the file format and [`lang/GLOSSARY.md`](lang/GLOSSARY.md) for the shared Dutch terms.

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

## Wi-Fi

**Settings → Wi-Fi** lists the networks in range. There are two ways to join one:

- **On the display.** Tap the network, type its password on the on-screen keyboard and tap
  Join. (Shift twice keeps capitals on; `123` and then `#+=` reach the symbols.)
- **From your phone.** Tap **Set Up from Your Phone** and point the phone's camera at the QR
  code. It opens a page, served by the display on port 8901, where you choose the network and
  type the password on the phone.

A display with no network at all cannot be reached by a phone. In that case it opens a small
network of its own, called *Homeview Setup*, with a random password, and shows two codes: the
first makes the phone join that network, the second opens the page. The setup network closes
as soon as the display has joined yours, when the card is closed, or after ten minutes.

Tap the connected network to see its details or to forget it. "Other…" joins a network that
does not announce its name.

The password is handed straight to NetworkManager, which keeps it. Homeview does not store
it, write it to a log or put it on a command line. The phone page answers only requests that
carry the six-digit code inside the QR code, and closes after five wrong codes. Like the
device pages it is plain HTTP, on your own network or on the setup network.

## Software Update

**Settings → General → Software Update** has two tabs.

- **Stable.** When a new Stable version is published the display asks once, *Update Now* or
  *Later*, and a red badge stays on Settings until it is installed. With **Automatic
  Updates** switched on, a version that has waited a day installs itself at 02:00 by the
  display's own clock, provided nobody has touched the display for ten minutes. Automatic
  Updates is off unless you switch it on.
- **Experimental.** Versions for trying things out. They appear only on this tab: no
  question, no badge, and they are never installed by themselves. A display running one is
  offered **Go Back to Stable**.

An update is downloaded, compared with its checksum and checked against the signing key that
is built into Homeview. Only then does it replace the running program, and the display
restarts into it a few seconds later. If the new version has not stayed up for a minute by
its third start, the previous version is put back and Settings says so.

### Publishing an update

Once:

1. Put the project on GitHub as a **public** repository and push it. Then write its address
   on the `repository` line of `Cargo.toml` (`https://github.com/<you>/<name>`), so that a
   version you build yourself also knows where its updates are.
2. Make the signing key:
   ```powershell
   cargo run -p homeview-system --example signing_key
   ```
   This writes two things. `homeview-signing.key` is the private half: keep a copy somewhere
   safe and never share it (Git ignores it). `deploy/update-key.pub` gets the public half:
   commit it. **Displays only accept updates signed with this key. If the private half is
   lost, displays already in use can no longer be updated from GitHub.**
3. Give GitHub the private half, so that it can sign releases:
   ```powershell
   gh secret set HOMEVIEW_SIGNING_KEY < homeview-signing.key
   ```
   (or on github.com: Settings → Secrets and variables → Actions → New repository secret).

For each update, with everything committed:

```powershell
.\scripts\release.ps1 0.2.0 -Notes "Wi-Fi can be set up on the display.", "Software Update."
```

A plain number such as `0.2.0` is a Stable version; one with a suffix, such as
`0.3.0-beta.1`, is an Experimental version. The notes are what the display shows next to the
update. The script sets the version number, commits, tags and pushes. GitHub then builds
Homeview for the Raspberry Pi, signs it and publishes the release
(`.github/workflows/release.yml`); the display finds it the next time it checks, which is
once a day and whenever Software Update is opened. Add `-DryRun` to see what the script would
do without pushing.

## Files Homeview writes

| File | Contents |
|---|---|
| `config/preferences.json` | Your settings and saved weather cities. |
| `config/accounts.json` | Which devices are set up: names, addresses, rooms. |
| `config/secrets.json` | Keys that let Homeview talk to those devices (the Hue Bridge key, Spotify tokens). Treat it like a password file. |

All three are ignored by Git.

On the Raspberry Pi an update also leaves `homeview.previous` (the version before, kept as a
spare) and short `update-…` notes beside the program in `/opt/homeview`.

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
.\scripts\make-logo.ps1
```

The smoke run captures all screens, cards, the doorbell, the on-screen keyboard, the
Large text size, Increase Contrast and 1080p variants, and every step of the Setup Assistant.
Like the filmstrip and the benchmark it uses the sample home with fixed data, opens no network
port and leaves saved settings alone.

`cargo run` builds with optimisation (see `[profile.dev]` in `Cargo.toml`), so the app runs
at a realistic speed while developing. The first build takes a few minutes.

The logo is drawn by the display from the numbers in
[`crates/homeview-ui/src/widgets/logo.rs`](crates/homeview-ui/src/widgets/logo.rs);
`scripts/make-logo.ps1` draws the same numbers into `assets/logo/homeview.svg`,
`homeview-1024.png`, `-256.png`, `-180.png`, and `-32.png` (used by the phone pages, the
window, and this page), and into the boot splash `os/boot/homeos-splash.tga` (and `.png`).
`assets/logo/source.png` is the picture the shape was traced from, `.\scripts\make-logo.ps1
-Compare` checks the drawing against it, and `.\scripts\make-logo.ps1 -Check` verifies the
boot splash against Raspberry Pi's kernel rules. To look at the Wi-Fi phone page in a browser,
run `cargo test -p homeview-system -- --ignored written_out` and open the files it writes to
`target/phone_pages`.

Workspace layout:

| Crate | Purpose |
|---|---|
| `homeview-core` | Models, events, the sample home, weather model, preferences, phone setup page. |
| `homeview-i18n` | Language tables (`lang/*.toml`), plural and date formatting, and translation checks. |
| `homeview-hub` | Runs the real devices: discovery, setup, and keeping the screen up to date. |
| `homeview-system` | What reaches the computer itself: Wi-Fi, software updates, restarting, the Wi-Fi phone page. Its `examples/` hold the two tools for signing releases. |
| `homeview-lighting`, `homeview-audio`, `homeview-cameras`, `homeview-climate` | Clients for Hue and WiZ; Sonos, Spotify and the chime; Eufy and RTSP; Open-Meteo and DS18B20. |
| `homeview-ui` | The application. `src/motion` holds the springs, the stage that runs transitions, and the scrolling list; `src/compositor` holds the pictures and blur. |
| `vendor/iced_wgpu` | The patched renderer (not a workspace member). |

The interface uses the [Inter](https://rsms.me/inter/) typeface (`crates/homeview-ui/assets/fonts/Inter-LICENSE.txt`),
and the **Hello** greeting uses [Borel](https://github.com/RosaWagner/Borel) (`crates/homeview-ui/assets/fonts/Borel-LICENSE.txt`),
both bundled under the SIL Open Font License.

## Deploying to a Raspberry Pi 4

These steps are written but have not been exercised on a Pi yet. They assume 64-bit
Raspberry Pi OS 12 (Bookworm), which manages its network with NetworkManager, and the user
`pi`. Run them on the Pi, in a copy of this project (for the files in `deploy/`).

1. Get the program. The easiest is the newest release, which already knows where its updates
   come from:
   ```bash
   curl -L -o homeview.gz https://github.com/<you>/<name>/releases/latest/download/homeview-aarch64.gz
   gunzip homeview.gz
   ```
   Or build it on your computer (`.cargo/config.toml` builds for plain 64-bit ARM so
   one binary runs on both Raspberry Pi 4 and Pi 5, since Pi 4 lacks the optional
   crypto instructions) and copy `target/aarch64-unknown-linux-gnu/release/homeview` over:
   ```bash
   cross build --release -p homeview-ui --target aarch64-unknown-linux-gnu
   ```
2. Put it in `/opt/homeview`, together with the script that guards updates. The folder
   belongs to the user Homeview runs as, because Homeview replaces its own program when it
   updates:
   ```bash
   sudo mkdir -p /opt/homeview/config
   sudo install -m 755 homeview /opt/homeview/homeview
   sudo install -m 755 deploy/homeview-guard.sh /opt/homeview/homeview-guard.sh
   sudo chown -R pi:pi /opt/homeview
   ```
3. Install the kiosk service, the backlight rule, and the three rules that let Homeview choose
   the Wi-Fi network, restart or shut down the display, and set the time zone during setup:
   ```bash
   sudo apt install cage ffmpeg
   sudo cp deploy/99-backlight.rules /etc/udev/rules.d/
   sudo cp deploy/50-homeview-network.rules deploy/50-homeview-power.rules deploy/50-homeview-time.rules /etc/polkit-1/rules.d/
   sudo systemctl restart polkit
   sudo cp deploy/homeview.service /etc/systemd/system/
   sudo systemctl enable --now homeview.service
   ```
   `deploy/50-homeview-time.rules` allows Homeview to set the display's time zone when a city
   is chosen during setup. Software Update replaces only the program and does not copy rules
   files, so a display installed before this version needs `deploy/50-homeview-time.rules`
   copied once by hand (without it, the time zone stays as it is and setup says so):
   ```bash
   sudo cp deploy/50-homeview-time.rules /etc/polkit-1/rules.d/
   sudo systemctl restart polkit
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

Things to try first on a real Pi, because they could only be tested against stand-ins here:

- Join a network by typing, forget it, and join again from a phone with the QR codes
  (including the *Homeview Setup* network, with the display on no network at all).
- Publish a Stable release, see the question and the badge, and tap *Update Now*.
- Publish an Experimental release, install it from its tab, then *Go Back to Stable*.
- Restart and Shut Down from Settings → General.
