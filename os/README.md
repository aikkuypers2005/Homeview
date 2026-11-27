# HomeOS

HomeOS is a single ready-to-flash SD card system image for **Homeview**. Plug the card into a Raspberry Pi 4 or Raspberry Pi 5, turn it on, and the Pi shows the Homeview house logo on black and then opens Homeview full screen — with no desktop, no text messages, and no login screen.

One image file (`HomeOS-<version>.img.xz`) supports every 64-bit Raspberry Pi 4 and Pi 5 model: **Pi 4B, Pi 400, CM4, Pi 5, Pi 500, and CM5**.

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

1. Download `HomeOS-<version>.img.xz` (and `HomeOS-<version>.img.xz.sha256` if you want to verify the download).
2. Insert your SD card into your computer and open **Raspberry Pi Imager**.
3. Click **Choose Device** → **No filtering** (or select your Pi 4 / Pi 5).
4. Click **Choose OS** → **Use custom**, and pick the downloaded `HomeOS-<version>.img.xz` file directly (Raspberry Pi Imager unpacks `.img.xz` automatically).
5. Click **Choose Storage** and select your SD card.
6. If Imager asks to apply OS customisation settings, choose **No** (HomeOS already sets everything up).
7. Click **Next** / **Yes** to write and verify the card.

When it finishes, put the SD card in the Raspberry Pi, connect your HDMI screen, USB touchscreen, and (if used) DS18B20 temperature sensor, and power it on.

---

## What is inside the image

HomeOS is built with **Rugix Bakery** on a stripped **Debian 13 (Trixie)** 64-bit base, containing only what Homeview needs:

- **Both Raspberry Pi kernels and firmware**: Pi 4 family (`linux-image-rpi-v8`) and Pi 5 family (`linux-image-rpi-2712`), plus `raspi-firmware` and the kernel full-screen boot logo (`homeos-splash.tga`).
- **Graphics and display**: `cage` (Wayland kiosk compositor), `seatd`, and Mesa Vulkan/DRM drivers (`mesa-vulkan-drivers`, `libvulkan1`, `libgl1-mesa-dri`, `libegl-mesa0`) for hardware-accelerated Vulkan on Pi 4 and Pi 5.
- **Homeview**: compiled from `crates/homeview-ui`, started full screen as an unprivileged user (`homeview`) without waiting for Wi-Fi.
- **Networking and Wi-Fi**: `NetworkManager` (`nmcli`), `wpasupplicant`, `dnsmasq-base` and `nftables` (for the temporary *"Homeview Setup"* Wi-Fi hotspot), plus `firmware-brcm80211` and `wireless-regdb`.
- **Permissions, time, media, sound, 1-Wire**: `polkitd` with rules generated at build time from `deploy/`, `systemd-timesyncd` and `tzdata`, `ffmpeg` for cameras, ALSA (`alsa-utils`, `libasound2t64`) for the chime, and kernel 1-Wire support (`dtoverlay=w1-gpio`) for DS18B20 sensors.
- **What is left out or turned off**: no console login prompts (`getty` masked), no passwords on any account, no package installer timers, no manuals/docs/extra locales, no compilers or kernel headers, no Bluetooth, and no printing.

The complete package list with the reason for each package is in [`os/packages.txt`](packages.txt).

---

## How the SD card is laid out

| Partition | Name | Format | Size in image | Purpose |
|---|---|---|---|---|
| 1 | `config` | FAT32 | 256 MiB | **Readable on Windows.** Holds `autoboot.txt` (picks copy A or B), `homeos-report.txt` after each boot, and an optional SSH key file. Kept read-only while running except while updating the report. |
| 2 | `boot-a` | FAT32 | 128 MiB | Kernels, device trees, initramfs with splash logo, `config.txt`, and `cmdline.txt` for copy A. |
| 3 | `boot-b` | FAT32 (reserved) | 128 MiB | Reserved boot partition for future copy B updates. |
| 4 | Extended | — | — | MBR container holding the Linux partitions below. |
| 5 | `system-a` | SquashFS (read-only) | ~350–500 MiB | Read-only HomeOS system (copy A). Never modified while running. |
| 6 *(created on first start)* | `system-b` | — | 2 GiB | Reserved slot for future copy B updates, created silently on first start. |
| 7 *(created on first start)* | `data` | ext4 | Rest of SD card | Persistent data area, created and grown silently on first start. Holds Homeview settings (`config/`), saved Wi-Fi networks, selected time zone, and the machine ID. |

System logs stay in memory (`journald` `Storage=volatile`, capped at 16 MiB) so the SD card is not worn by logging.

---

## How to read `homeos-report.txt`

About 12 seconds after each start (without slowing down Homeview), HomeOS writes a plain-text report named **`homeos-report.txt`** to the first partition of the SD card (`config`), then locks that partition read-only again.

To read it:
1. Shut down or unplug the Pi and put the SD card into a Windows PC.
2. Windows opens the **`config`** drive automatically (ignore any Windows popup asking to format other drives — those are the Linux partitions, click **Cancel**).
3. Open **`homeos-report.txt`** in Notepad.

It shows, under numbered headings:
1. **Raspberry Pi & Bootloader**: board model, serial, and bootloader version & date.
2. **HomeOS Version, Active Copy & Kernel**: HomeOS version, whether copy A or B started, kernel version, and free space in the data area.
3. **Screens & Display Modes**: connected HDMI displays, supported resolutions, and the mode in use.
4. **Touch & Other Input Devices**: detected USB touchscreens and input devices.
5. **Sound Devices**: detected audio outputs.
6. **Wi-Fi Device & Country**: Wi-Fi interface state and regulatory country code.
7. **Backlight Control & 1-Wire Temperature Sensor**: whether a backlight device and any DS18B20 (`28-...`) 1-Wire sensor were found.
8. **Start-up Time**: total boot time, the 15 slowest services, and the chain leading to Homeview.
9. **Failed Units**: any service that failed to start.
10. **Last 100 Lines from Homeview & Cage**: recent application and display compositor logs.

---

## Remote access (SSH)

There are **no passwords** anywhere on HomeOS, and the SSH server is **off** by default.

To turn SSH on temporarily for troubleshooting:
1. Put the SD card into your PC and open the Windows-readable **`config`** partition.
2. Create a plain text file named `authorized_keys` (or `authorized_keys.txt`) containing your OpenSSH public key (for example `ssh-ed25519 AAAA...`).
3. Put the SD card back into the Pi and start it. On boot, HomeOS detects the key file and starts SSH (public-key login only as `root`).
4. Remove `authorized_keys` / `authorized_keys.txt` from the `config` partition when done to turn SSH back off on the next boot.

---

## Building locally and what the CI checks prove

To build on an ARM64 Linux machine with Docker and Rust:
```bash
HOMEVIEW_UPDATE_REPOSITORY=aikkuypers2005/Homeview cargo build --release --locked -p homeview-ui
./os/stage-inputs.sh
(cd os && ./run-bakery bake image homeos)
```

The GitHub workflow (`.github/workflows/homeos.yml`) runs two automated checks under `os/tests/`:

1. **`os/tests/check-image.py`** verifies the partition layout, `autoboot.txt`, both kernels and device trees, `config.txt` and `cmdline.txt`, the splash logo inside both `initramfs` images, the Homeview binary and systemd unit, the build-time adapted rules from `deploy/`, masked login prompts and apt timers, disabled SSH, and the image size limits.
2. **`os/tests/test-container.sh`** boots the image's `system-a` root filesystem inside a `systemd-nspawn` container on the GitHub runner, starts `cage` on a headless virtual screen with software Vulkan (`lavapipe`), runs `homeview --fullscreen --capture` with no saved settings (showing the Setup Assistant's *"hello"* screen), and captures `homeview-capture.png` plus a sample `homeos-report.txt`.

**What these checks prove:**
- The built image has the right partitions, kernels, firmware, boot logo, rules, and stripped Debian Trixie package set.
- All software inside the image fits together, `systemd` boots cleanly, and `cage` + `homeview` start and render the Setup Assistant's *"hello"* screen.

**What these checks do NOT prove:**
- That a real Raspberry Pi 4 or Pi 5 boots from the SD card (including `tryboot`, `initramfs` loading, and first-boot partition expansion by `rugix-ctrl`).
- Hardware Broadcom V3DV Vulkan rendering, physical HDMI display output, USB touch input, Wi-Fi / hotspot (`nmcli`), audio chime playback, backlight control, or a live DS18B20 1-Wire sensor.
