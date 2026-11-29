# HomeOS

HomeOS is a single ready-to-flash SD card system image for **Homeview**. Plug the card into a Raspberry Pi 4 or Raspberry Pi 5, turn it on, and the Pi shows the Homeview house logo on black and then opens Homeview full screen — with no desktop, no text messages, and no login screen.

One image file (`HomeOS-<version>-<commit>.img.xz`) supports every 64-bit Raspberry Pi 4 and Pi 5 model: **Pi 4B, Pi 400, CM4, Pi 5, Pi 500, and CM5**.

---

## Do this first on any Raspberry Pi 4

**Pi 5, Pi 500, and CM5** work straight out of the box.

**Pi 4B, Pi 400, and CM4** need their built-in start-up chip (bootloader EEPROM) to be from **2023-05-11 or newer** so the Pi understands HomeOS's safe A/B boot setup (`tryboot`). Pi 4s made before mid-2023 may have an older bootloader. If you are not sure how old your Pi 4B is, update its bootloader **once** before writing HomeOS:

1. Insert a spare SD card into your Windows PC and open **Raspberry Pi Imager**.
2. Click **Choose Device** → **Raspberry Pi 4**.
3. Click **Choose OS** → **Misc utility images** → **Bootloader (Pi 4 family)** → **SD Card Boot**.
4. Click **Choose Storage**, select the spare SD card, and write it.
5. Put that spare SD card in the Pi 4B, plug in power, wait about 10 seconds until the green LED blinks rapidly and steadily (or an attached screen turns solid green), and unplug power.

That updates the Pi's internal chip permanently. You only ever do this once per Pi 4. (CM4 boards without an SD slot update via `usbboot` per Raspberry Pi's CM4 documentation.)

---

## Writing HomeOS to an SD card

1. Download `HomeOS-<version>-<commit>.img.xz` (and `HomeOS-<version>-<commit>.img.xz.sha256` if you want to verify the download).
2. Insert your SD card into your computer and open **Raspberry Pi Imager**.
3. Click **Choose Device** → **No filtering** (or select your Pi 4 / Pi 5).
4. Click **Choose OS** → **Use custom**, and pick the downloaded `HomeOS-<version>-<commit>.img.xz` file directly (Raspberry Pi Imager unpacks `.img.xz` automatically).
5. Click **Choose Storage** and select your SD card.
6. If Imager asks to apply OS customisation settings, choose **No** (HomeOS already sets everything up).
7. Click **Next** / **Yes** to write and verify the card.

> **Windows warning:** After writing, or whenever you insert the card into a Windows PC, Windows assigns a drive letter to every readable FAT32 partition (`config`, `boot-a`, and `boot-b`) and may pop up asking you to **format** the partitions it cannot read (`system-a`, `system-b`, `data`). **Always choose Cancel.** Formatting them will erase HomeOS.
>
> **How to tell the three Windows drives apart:**
> - **`config`**: contains `autoboot.txt` (and `homeos-report.txt` after the Pi has started).
> - **`boot-a`**: contains `kernel8.img`, `kernel_2712.img`, `config.txt`, `cmdline.txt` (with `PARTUUID=...-05`), and `cmdline-verbose.txt`.
> - **`boot-b`**: labelled `BOOT-B` and contains the copy-B boot files (`cmdline.txt` with `PARTUUID=...-06`).

When writing finishes, put the SD card in the Raspberry Pi, connect your HDMI screen, USB touchscreen, and (if used) DS18B20 temperature sensor, and power it on.

**First start:** The very first start takes longer than later starts (roughly 15–30 seconds before Homeview appears) while Rugix Ctrl creates the second system slot (`system-b`) and creates and formats the `data` area to fill the rest of your SD card. The Pi does **not** restart by itself during this first-start setup; it continues straight into Homeview.

---

## What is inside the image

HomeOS is built with **Rugix Bakery** on a stripped **Debian 13 (Trixie)** 64-bit base, containing only what Homeview needs:

- **Both Raspberry Pi kernels and firmware**: Pi 4 family (`linux-image-rpi-v8`) and Pi 5 family (`linux-image-rpi-2712`), plus `raspi-firmware` and the kernel full-screen boot logo (`homeos-splash.tga`).
- **Graphics and display**: `cage` (Wayland kiosk compositor), `seatd`, and Mesa Vulkan/DRM drivers (`mesa-vulkan-drivers`, `libvulkan1`, `libgl1-mesa-dri`, `libegl-mesa0`) for hardware-accelerated Vulkan on Pi 4 and Pi 5, with automatic fallback to OpenGL (`gl`) if Vulkan exits quickly twice in a row.
- **Homeview**: compiled from `crates/homeview-ui`, started full screen as an unprivileged user (`homeview`) without waiting for Wi-Fi.
- **Networking and Wi-Fi**: `NetworkManager` (`nmcli`), `wpasupplicant`, `dnsmasq-base` and `nftables` (for the temporary *"Homeview Setup"* Wi-Fi hotspot), plus `firmware-brcm80211`, `wireless-regdb`, `iw`, and `rfkill`.
- **Permissions, time, media, sound, 1-Wire**: `polkitd` with rules generated at build time from `deploy/`, `systemd-timesyncd` (with clock timestamp persisted across reboots) and `tzdata`, `ffmpeg` for cameras, ALSA (`alsa-utils`, `libasound2t64`) for the chime, and kernel 1-Wire support (`dtoverlay=w1-gpio`) for DS18B20 sensors.
- **What is left out or turned off**: no console login prompts (`getty` masked), no passwords on any account, no package installer timers, no manuals/docs/extra locales, no compilers or kernel headers, no Bluetooth, and no printing.

The complete package list with the reason for each package is in [`os/packages.txt`](packages.txt).

---

## How the SD card is laid out

| Partition | Name | Format | Size in image | Purpose |
|---|---|---|---|---|
| 1 | `config` | FAT32 | 256 MiB | **Readable on Windows.** Holds `autoboot.txt` (picks copy A or B), `homeos-report.txt` (and `homeos-report-previous.txt`), optional `homeos-settings.txt`, and an optional SSH key file. Kept read-only while running except while updating the report. |
| 2 | `boot-a` | FAT32 | 128 MiB | Kernels, device trees, initramfs with splash logo, `config.txt`, `cmdline.txt`, and `cmdline-verbose.txt` for copy A (`PARTUUID=...-05`). |
| 3 | `boot-b` | FAT32 | 128 MiB | Boot files, `config.txt`, `cmdline.txt`, and `cmdline-verbose.txt` for copy B (`PARTUUID=...-06`). |
| 4 | Extended | — | — | MBR container holding the Linux partitions below. |
| 5 | `system-a` | SquashFS (read-only) | ~391 MiB | Read-only HomeOS system (copy A). Never modified while running. |
| 6 *(created on first start)* | `system-b` | — | 2 GiB | Reserved slot for future copy B updates, created silently on first start. |
| 7 *(created on first start)* | `data` | ext4 | Rest of SD card | Persistent data area, created and grown silently on first start. Holds Homeview settings (`config/`), saved Wi-Fi networks, selected time zone, saved clock timestamp (`/var/lib/systemd/timesync`), SSH host keys (if SSH is used), and the machine ID. |

System logs stay in memory (`journald` `Storage=volatile`, capped at 16 MiB) so the SD card is not worn by logging.

---

## How to read `homeos-report.txt`

HomeOS writes **`homeos-report.txt`** to the Windows-readable **`config`** partition about **30 seconds** after each start (an early snapshot) and updates it again at about **2 minutes** (to catch slow Wi-Fi or early restart loops), without slowing down Homeview. The previous start's report is saved as **`homeos-report-previous.txt`**. The `config` partition is briefly mounted writable for an atomic write + `sync`, then locked read-only again.

To read it:
1. Shut down or unplug the Pi and put the SD card into a Windows PC.
2. Windows opens the readable FAT32 drives (`config`, `boot-a`, `boot-b`) — **always choose Cancel** if Windows offers to format the Linux partitions. Open the **`config`** drive (the one containing `autoboot.txt`).
3. Open **`homeos-report.txt`** (or **`homeos-report-previous.txt`**) in Notepad.

It shows, under numbered headings:
1. **Raspberry Pi, Bootloader, Power & Temperature**: board model, serial, bootloader version & date, `vcgencmd get_throttled` (power-supply warnings), and chip temperature.
2. **HomeOS Version, Active Copy, Storage & Memory**: exact build (`0.1.0+<commit>` and build time), whether copy A or B started, kernel version, memory (`free -h`), and partitions/free space (`lsblk` and `df`).
3. **Homeview Graphics Choice, Restarts & Data Folder**: whether Vulkan, GL, or `no-frame-read` was used, `NRestarts` count, and the contents and owner of `/var/lib/homeview` and `config/`.
4. **Screens & Display Modes**: connected HDMI displays, supported resolutions, and the mode in use.
5. **Touch & Other Input Devices**: detected USB touchscreens and input devices.
6. **Sound Devices**: detected audio outputs.
7. **Wi-Fi Device, Country & rfkill**: Wi-Fi interface state, `rfkill` status, and regulatory country code.
8. **Backlight Control & 1-Wire Temperature Sensor**: whether a backlight device and any DS18B20 (`28-...`) 1-Wire sensor were found.
9. **Start-up Time**: total boot time, the 15 slowest services, and the chain leading to Homeview.
10. **Failed Units**: any service that failed to start.
11. **Kernel Warnings & Errors**: last 80 warning/error lines from the kernel.
12. **System Error Logs**: last 80 error-level log lines from this boot.
13. **Last 100 Lines from Homeview & Cage**: recent application and display compositor logs.

---

## Changing graphics mode (`homeos-settings.txt`)

By default HomeOS tries Vulkan (`WGPU_BACKEND=vulkan`). If Homeview exits within 20 seconds twice in a row, it automatically falls back to OpenGL (`WGPU_BACKEND=gl`); if that also exits within 20 seconds twice, it adds `HOMEVIEW_NO_FRAME_READ=1`.

To force a setting yourself, create a plain text file named **`homeos-settings.txt`** on the Windows-readable **`config`** partition with one setting per line:

```ini
graphics=gl
frame-read=off
```

Valid values:
- `graphics=vulkan`, `graphics=gl`, or `graphics=auto`
- `frame-read=on` or `frame-read=off`
- `wifi-country=NL` (any two-letter country code): the Wi-Fi regulatory country, set before Wi-Fi starts. Without it HomeOS uses the country the router announced the last time it connected.

---

## Seeing start-up text if a card shows nothing at all

Both `boot-a` (partition 2) and `boot-b` (partition 3) contain a second command-line file **`cmdline-verbose.txt`** beside `cmdline.txt`. It boots the same copy of HomeOS with kernel and systemd messages shown on the HDMI screen instead of the splash logo.

To switch to text mode when troubleshooting a completely blank screen:
- Open the **`boot-a`** drive on your PC (the drive containing `kernel8.img`, `config.txt`, `cmdline.txt`, and `cmdline-verbose.txt`).
- Rename `cmdline.txt` to `cmdline-quiet.txt`, and rename `cmdline-verbose.txt` to `cmdline.txt`.
- If an older Windows version only assigns a letter to `config`, assign a drive letter to partition 2 in Disk Management (`diskpart`), or swap the two filenames on macOS/Linux.

Swap the filenames back when done to return to silent boot.

---

## Remote access (SSH)

There are **no passwords** anywhere on HomeOS, and the SSH server is **off** by default.

To turn SSH on temporarily for troubleshooting:
1. Put the SD card into your PC and open the Windows-readable **`config`** partition.
2. Create a plain text file named `authorized_keys` (or `authorized_keys.txt`) containing your OpenSSH public key (for example `ssh-ed25519 AAAA...`).
3. Put the SD card back into the Pi and start it. On boot, HomeOS detects the key file, keeps SSH host keys on the persistent `data` partition, and starts SSH (public-key login only as `root`).
4. Remove `authorized_keys` / `authorized_keys.txt` from the `config` partition when done to turn SSH back off on the next boot.

---

## Building locally and what the CI checks prove

To build on an ARM64 Linux machine with Docker and Rust:
```bash
HOMEVIEW_UPDATE_REPOSITORY=aikkuypers2005/Homeview cargo build --release --locked -p homeview-ui
./os/stage-inputs.sh
(cd os && ./run-bakery bake system homeos --artifact homeos.img)
```

The GitHub workflow (`.github/workflows/homeos.yml`) runs a compile-time CPU feature guard check (`cargo rustc ... -C target-cpu=cortex-a72` must fail) plus three automated checks under `os/tests/`:

1. **`os/tests/check-image.py`** verifies the partition layout, `autoboot.txt`, both `boot-a` and `boot-b` (`config.txt`, `cmdline.txt` with exact lowercase `PARTUUID` pointing to `-05` and `-06` respectively, `cmdline-verbose.txt` without logo options, both kernels and device trees), the splash logo plus `squashfs` and `overlay` modules inside both `initramfs` images, the Homeview binary, launcher wrapper, and systemd unit, the build-time adapted rules from `deploy/`, masked login prompts and apt timers, purged `cron`/`cron-daemon-common`, disabled SSH, `debug.exception-trace = 1`, and the image size limits.
2. **`os/tests/test-container.sh`** boots the image's `system-a` root filesystem inside a `systemd-nspawn` container on the GitHub runner, runs `homeos-launch.sh` + `cage` on a headless virtual screen with software Vulkan (`lavapipe`) and `--capture` with no saved settings (showing the Setup Assistant's *"hello"* screen) for both default limits and `HOMEVIEW_LIMITS=pi4` (4096px texture cap), and captures `homeview-capture.png`, `homeview-capture-pi4-limits.png`, and a sample `homeos-report.txt`.
3. **`os/tests/test-qemu.sh`** boots the SD card image twice in QEMU `raspi4b` using `boot-a`'s kernel, initramfs, and Pi 4B DTB (with `disable-bt.dtbo` applied to QEMU's copy for serial output), verifying that `initramfs` resolves `root=PARTUUID=...`, Rugix Ctrl creates `system-b` and `data`, and `systemd` reaches `homeview.service` on both boots.

**What these checks prove:**
- The built image has the right partitions, kernels, firmware, boot logo, rules, and stripped Debian Trixie package set.
- `homeview-ui` refuses at compile time to build for `aarch64` Linux with `-C target-cpu=cortex-a72` / ARMv8 Crypto/LSE/dotprod/SVE extensions enabled.
- All software inside the image fits together, `systemd` boots cleanly, `initramfs` + `rugix-ctrl` mount the SquashFS root and lay out `system-b` + `data` in QEMU `raspi4b`, and `homeos-launch.sh` + `cage` + `homeview` start and render the Setup Assistant's *"hello"* screen (including under 4096px Pi 4 limits).

**What these checks do NOT prove:**
- **CPU instruction compatibility on a real Raspberry Pi 4:** QEMU 10 enables ARMv8 Crypto extensions (`AES`/`PMULL`/`SHA1`/`SHA2`) on every AArch64 CPU model (`cortex-a53`, `cortex-a72`, `max`, etc.) and cannot disable them independently of NEON. No emulator can stand in for the Pi 4's processor (NEON enabled, ARMv8 Crypto absent), so the build-time `compile_error!` guard and binary disassembly are the automated proof and the owner's Pi 4B is the test.
- That real Raspberry Pi 4 or Pi 5 bootloader/firmware (`start4.elf` / `autoboot.txt` / `tryboot`) boots the SD card.
- Hardware Broadcom V3DV Vulkan rendering (or automatic GL fallback on hardware), physical HDMI display output, USB touch input, Wi-Fi / hotspot (`nmcli`), audio chime playback, backlight control, or a live DS18B20 1-Wire sensor.

---

## For stage 2

Timings and observations captured from the first real Raspberry Pi 4B test (`kernel 12.3 s`, userspace `8.5 s`) to address in stage 2:

- `ldconfig.service` spends `2.9 s` rebuilding the linker cache on every boot despite the read-only system partition.
- `NetworkManager` (`3.1 s`) sits in the critical chain before `homeview.service` through `systemd-user-sessions.service` and `network.target`.
- `networking.service` (`ifupdown`) adds `0.4 s` even though NetworkManager manages all interfaces.
- `systemd-binfmt` adds `0.7 s`.
- Debugfs (`sys-kernel-debug.mount`) and tracefs (`sys-kernel-tracing.mount`) are mounted at boot.
- The Wi-Fi regulatory country is unset (`00`) on the very first start, until a router has announced one (it is then remembered) or `wifi-country=` is set in `homeos-settings.txt`.
- If NetworkManager gives up on the saved Wi-Fi network at start (it then waits for someone to pick it by hand), `homeos-wifi-retry.timer` asks for it again every minute from two minutes after start.

---

## For stage 3

- Rugix Ctrl (`rugix-ctrl` `boot_flows/mod.rs:592`) writes uppercase `PARTUUID` into `cmdline.txt` when installing an update to the inactive copy, so build-time lowercasing alone will not hold once A/B updates are enabled. Add an `initramfs` hook/script in stage 3 that lowercases `ROOT` into `/conf/param.conf` before `initramfs-tools` resolves the root device.
