#!/usr/bin/env python3
"""Verify the built HomeOS image layout, boot files, rootfs contents, rules, and size."""

from __future__ import annotations

import argparse
import json
import os
import re
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

# Uncompressed sparse homeos.img ceiling in MiB. Rugix Bakery sizes partition 5
# (system-a) from 1.2x the uncompressed rootfs size even when using SquashFS
# (config 256 + boot-a 128 + boot-b 128 + ~1.3 GiB system-a = ~1840 MiB).
IMAGE_MAX_MIB = 2048
MIB = 1024 * 1024


def run(cmd: list[str], *, check: bool = True) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, check=check, text=True, capture_output=True)


def mtools_target(img: Path, part_start_sector: int) -> str:
    return f"{img}@@{part_start_sector * 512}"


def mdir(target: str) -> set[str]:
    out = run(["mdir", "-b", "-i", target, "::/"]).stdout
    return {line.strip().removeprefix("::/").rstrip("/") for line in out.splitlines() if line.strip()}


def mtype(target: str, path: str) -> bytes:
    return subprocess.run(
        ["mtype", "-i", target, f"::/{path}"], check=True, capture_output=True
    ).stdout


def mcopy_out(target: str, src: str, dst: Path) -> None:
    subprocess.run(["mcopy", "-n", "-i", target, f"::/{src}", str(dst)], check=True)


def check_partitions(img: Path) -> dict[int, dict]:
    info = json.loads(run(["sfdisk", "--json", str(img)]).stdout)["partitiontable"]
    assert info["label"] == "dos", f"Expected MBR (dos) partition table, got {info['label']}"
    parts: dict[int, dict] = {}
    for idx, part in enumerate(info["partitions"], start=1):
        parts[idx] = part

    # Rugix rpi-tryboot MBR layout in the image:
    # 1: config (256 MiB FAT32), 2: boot-a (128 MiB FAT32), 3: boot-b (128 MiB FAT32),
    # 4: extended container, 5: system-a (Linux SquashFS).
    assert set(parts.keys()) == {1, 2, 3, 4, 5}, f"Unexpected partitions: {sorted(parts.keys())}"
    assert parts[1]["type"].lower() == "c", f"Partition 1 type={parts[1]['type']}"
    assert parts[1]["size"] * 512 == 256 * MIB, f"Partition 1 size={parts[1]['size'] * 512}"
    assert parts[2]["type"].lower() == "c", f"Partition 2 type={parts[2]['type']}"
    assert parts[2]["size"] * 512 == 128 * MIB, f"Partition 2 size={parts[2]['size'] * 512}"
    assert parts[3]["type"].lower() == "c", f"Partition 3 type={parts[3]['type']}"
    assert parts[3]["size"] * 512 == 128 * MIB, f"Partition 3 size={parts[3]['size'] * 512}"
    assert parts[4]["type"].lower() == "5", f"Partition 4 type={parts[4]['type']}"
    assert parts[5]["type"].lower() == "83", f"Partition 5 type={parts[5]['type']}"
    return parts


def check_config_partition(img: Path, part1: dict) -> None:
    target = mtools_target(img, part1["start"])
    files = mdir(target)
    for required in ("autoboot.txt", "autoboot.a.txt", "autoboot.b.txt", ".rugix"):
        assert required in files, f"Missing {required} on config partition: {sorted(files)}"
    assert "pieeprom.upd" not in files, "Pi 4-only pieeprom.upd must not be in the shared image"
    assert "recovery.bin" not in files, "Pi 4-only recovery.bin must not be in the shared image"

    autoboot = mtype(target, "autoboot.txt").decode()
    assert "tryboot_a_b=1" in autoboot, f"autoboot.txt missing tryboot_a_b=1:\n{autoboot}"
    assert "boot_partition=2" in autoboot, f"autoboot.txt missing boot_partition=2:\n{autoboot}"
    assert "boot_partition=3" in autoboot, f"autoboot.txt missing boot_partition=3:\n{autoboot}"

    rugix_files = run(["mdir", "-b", "-i", target, "::/.rugix"]).stdout
    assert "bootstrap" in rugix_files, f"Missing .rugix/bootstrap marker:\n{rugix_files}"


def check_one_boot_partition(
    img: Path,
    part: dict,
    slot_name: str,
    root_part_num: int,
    tmp_dir: Path,
    artifact_dir: Path,
    check_initramfs: bool,
) -> None:
    target = mtools_target(img, part["start"])
    files = mdir(target)

    required_boot = (
        "kernel8.img",
        "kernel_2712.img",
        "initramfs8",
        "initramfs_2712",
        "bcm2711-rpi-4-b.dtb",
        "bcm2711-rpi-400.dtb",
        "bcm2711-rpi-cm4.dtb",
        "bcm2712-rpi-5-b.dtb",
        "bcm2712-rpi-500.dtb",
        "config.txt",
        "cmdline.txt",
        "cmdline-verbose.txt",
        "overlays",
    )
    for name in required_boot:
        assert name in files, f"Missing {name} on {slot_name} partition"
    assert any(f.startswith("bcm2712-rpi-cm5") and f.endswith(".dtb") for f in files), (
        f"Missing Pi CM5 DTB on {slot_name} partition"
    )

    overlays = run(["mdir", "-b", "-i", target, "::/overlays"]).stdout
    for dtbo in ("w1-gpio.dtbo", "i2c-sensor.dtbo", "disable-bt.dtbo", "disable-bt-pi5.dtbo"):
        assert dtbo in overlays, f"Missing overlays/{dtbo} on {slot_name}"

    config_txt = mtype(target, "config.txt").decode()
    for line in (
        "arm_64bit=1",
        "auto_initramfs=1",
        "boot_delay=0",
        "disable_splash=1",
        "dtoverlay=vc4-kms-v3d",
        "dtparam=audio=on",
        "dtoverlay=w1-gpio",
        "dtparam=i2c_arm=on",
        "dtoverlay=i2c-sensor,sht4x",
        "dtoverlay=disable-bt",
        "enable_uart=0",
    ):
        assert line in config_txt, f"{slot_name}/config.txt missing '{line}':\n{config_txt}"

    with img.open("rb") as fh:
        (disk_id,) = struct.unpack("<I", fh.read(512)[440:444])
    # initramfs-tools calls `blkid -l -t PARTUUID=<value> -o device`, and libblkid
    # stores MBR DOS PARTUUIDs in lowercase and matches case-sensitively.
    expected_root = f"root=PARTUUID={disk_id:08x}-{root_part_num:02d}"

    cmdline = mtype(target, "cmdline.txt").decode().strip()
    tokens = cmdline.split()
    for token in (
        "console=tty3",
        "loglevel=0",
        "vt.global_cursor_default=0",
        "fullscreen_logo=1",
        "fullscreen_logo_name=homeos-splash.tga",
        "rugix.init.quiet",
        "rootfstype=squashfs",
        "init=/usr/bin/rugix-ctrl",
    ):
        assert token in tokens, f"{slot_name}/cmdline.txt missing '{token}': {cmdline}"
    assert "logo.nologo" not in tokens, (
        f"{slot_name}/cmdline.txt must NOT contain logo.nologo (it disables fb_find_logo): {cmdline}"
    )
    assert expected_root in tokens, (
        f"{slot_name}/cmdline.txt must contain exact lowercase {expected_root} (initramfs blkid is case-sensitive): {cmdline}"
    )
    assert "console=serial0" not in cmdline and "console=tty1" not in tokens, (
        f"{slot_name}/cmdline.txt must not enable tty1/serial console: {cmdline}"
    )

    cmdline_verbose = mtype(target, "cmdline-verbose.txt").decode().strip()
    vtokens = cmdline_verbose.split()
    for token in (
        "console=tty1",
        "loglevel=7",
        "systemd.show_status=true",
        "rootfstype=squashfs",
        "init=/usr/bin/rugix-ctrl",
    ):
        assert token in vtokens, f"{slot_name}/cmdline-verbose.txt missing '{token}': {cmdline_verbose}"
    assert expected_root in vtokens, (
        f"{slot_name}/cmdline-verbose.txt must contain exact lowercase {expected_root}: {cmdline_verbose}"
    )
    assert not any(t.startswith("fullscreen_logo") for t in vtokens), (
        f"{slot_name}/cmdline-verbose.txt must not set fullscreen_logo (keep boot text visible): {cmdline_verbose}"
    )

    # Export actual config.txt, cmdline.txt, and cmdline-verbose.txt into the checks artifact.
    slot_out = artifact_dir / slot_name
    slot_out.mkdir(parents=True, exist_ok=True)
    (slot_out / "config.txt").write_text(config_txt)
    (slot_out / "cmdline.txt").write_text(cmdline + "\n")
    (slot_out / "cmdline-verbose.txt").write_text(cmdline_verbose + "\n")

    if check_initramfs:
        for initrd in ("initramfs8", "initramfs_2712"):
            local_initrd = tmp_dir / f"{slot_name}-{initrd}"
            mcopy_out(target, initrd, local_initrd)
            contents = run(["lsinitramfs", str(local_initrd)]).stdout
            lines = contents.splitlines()

            splash_matches = [l for l in lines if l.endswith("lib/firmware/homeos-splash.tga")]
            squashfs_matches = [l for l in lines if "squashfs" in l]
            overlay_matches = [l for l in lines if "overlay" in l]
            drm_matches = [
                l
                for l in lines
                if any(k in l for k in ("/vc4.", "/v3d.", "/drm.", "drivers/gpu/drm"))
            ]

            assert splash_matches, f"{slot_name}/{initrd} missing splash TGA under lib/firmware/"
            assert squashfs_matches, f"{slot_name}/{initrd} missing squashfs module"
            assert overlay_matches, f"{slot_name}/{initrd} missing overlay module"
            print(
                f"{slot_name}/{initrd}: splash={splash_matches[0]}, "
                f"squashfs={len(squashfs_matches)} entries, overlay={len(overlay_matches)} entries, "
                f"drm/vc4/v3d={len(drm_matches)} entries"
            )
            if drm_matches:
                print("  DRM/GPU entries in initramfs:", ", ".join(drm_matches[:8]))
            else:
                print("  DRM/GPU modules (vc4/v3d) are NOT in initramfs (loaded from rootfs after pivot_root)")


def extract_system_a(img: Path, part5: dict, out_dir: Path) -> Path:
    sqfs = out_dir / "system-a.squashfs"
    offset = part5["start"] * 512
    size = part5["size"] * 512
    with img.open("rb") as src, sqfs.open("wb") as dst:
        src.seek(offset)
        remaining = size
        buf_size = 4 * MIB
        while remaining > 0:
            chunk = src.read(min(buf_size, remaining))
            if not chunk:
                break
            dst.write(chunk)
            remaining -= len(chunk)

    rootfs = out_dir / "rootfs"
    run(["unsquashfs", "-no-xattrs", "-d", str(rootfs), str(sqfs)])
    return rootfs


def check_rootfs(rootfs: Path, repo_root: Path, artifact_dir: Path) -> None:
    cargo_toml = (repo_root / "Cargo.toml").read_text()
    m = re.search(
        r'^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"',
        cargo_toml,
        re.MULTILINE | re.DOTALL,
    )
    assert m, "Could not parse version from Cargo.toml"
    expected_version = m.group(1)

    homeos_ver = (rootfs / "etc/homeos-version").read_text().strip()
    assert homeos_ver.startswith(f"{expected_version}+"), (
        f"Expected /etc/homeos-version to start with '{expected_version}+', got '{homeos_ver}'"
    )

    hv_bin = rootfs / "usr/local/bin/homeview"
    assert hv_bin.is_file() and os.access(hv_bin, os.X_OK), "Missing executable /usr/local/bin/homeview"
    file_out = run(["file", str(hv_bin)]).stdout
    assert "ARM aarch64" in file_out, f"Unexpected binary architecture: {file_out}"

    launch_script = rootfs / "usr/local/bin/homeos-launch.sh"
    assert launch_script.is_file() and os.access(launch_script, os.X_OK), "Missing homeos-launch.sh"
    launch_text = launch_script.read_text()
    assert "/usr/bin/cage -s -- /usr/local/bin/homeview --fullscreen" in launch_text
    assert "homeos-settings.txt" in launch_text
    assert "HOMEVIEW_NO_FRAME_READ=1" in launch_text
    assert 'XCURSOR_THEME="homeos-blank"' in launch_text

    # Verify the blank Xcursor theme is installed as the default cursor so cage
    # and Homeview never show a mouse pointer on the touch display.
    default_cursor_theme = (rootfs / "usr/share/icons/default/index.theme").read_text()
    assert "Inherits=homeos-blank" in default_cursor_theme, (
        f"default cursor theme must inherit homeos-blank:\n{default_cursor_theme}"
    )
    blank_cursors = rootfs / "usr/share/icons/homeos-blank/cursors"
    left_ptr = blank_cursors / "left_ptr"
    xcur_bytes = left_ptr.read_bytes()
    assert len(xcur_bytes) == 68 and xcur_bytes[:4] == b"Xcur", (
        f"Invalid blank Xcursor file at {left_ptr} ({len(xcur_bytes)} bytes)"
    )
    w, h, xhot, yhot = struct.unpack("<IIII", xcur_bytes[44:60])
    assert (w, h, xhot, yhot) == (1, 1, 0, 0), f"Unexpected blank cursor geometry: {(w, h, xhot, yhot)}"
    assert xcur_bytes[64:68] == b"\x00\x00\x00\x00", "Blank cursor pixel must be fully transparent"
    for cursor_name in ("default", "pointer", "grab", "grabbing", "text"):
        entry = blank_cursors / cursor_name
        assert entry.is_symlink() and os.readlink(entry) == "left_ptr", (
            f"Missing blank cursor symlink {entry} -> left_ptr"
        )

    # Verify Homeview systemd unit and enabled symlink.
    svc_file = rootfs / "etc/systemd/system/homeview.service"
    svc = svc_file.read_text()
    for expected in (
        "User=homeview",
        "WorkingDirectory=/var/lib/homeview",
        "ExecStartPre=+/usr/bin/install -d -m 0755 -o homeview -g homeview /var/lib/homeview /var/lib/homeview/config",
        "ExecStart=/usr/local/bin/homeos-launch.sh",
        "Restart=always",
    ):
        assert expected in svc, f"homeview.service missing '{expected}'"
    assert "network-online.target" not in svc, "homeview.service must not wait for network-online"
    wants = rootfs / "etc/systemd/system/multi-user.target.wants/homeview.service"
    assert wants.is_symlink(), "homeview.service is not enabled in multi-user.target.wants"

    # Verify report timer triggers at 30s and 120s.
    timer_text = (rootfs / "etc/systemd/system/homeos-report.timer").read_text()
    assert "OnStartupSec=30s" in timer_text and "OnStartupSec=120s" in timer_text

    # Wi-Fi after a restart: country set before NetworkManager, remembered by the dispatcher
    # hook, and a retry timer for when NetworkManager gives up on the saved network.
    for script in ("usr/local/bin/homeos-wifi-country.sh", "usr/local/bin/homeos-wifi-retry.sh",
                   "etc/NetworkManager/dispatcher.d/50-homeos-wifi-country"):
        path = rootfs / script
        assert path.is_file() and os.access(path, os.X_OK), f"Missing or not executable: /{script}"
    country_unit = (rootfs / "etc/systemd/system/homeos-wifi-country.service").read_text()
    assert "Before=NetworkManager.service" in country_unit
    assert (rootfs / "etc/udev/rules.d/99-homeos-wifi-country.rules").is_file(), \
        "Missing /etc/udev/rules.d/99-homeos-wifi-country.rules"
    assert (rootfs / "etc/systemd/system/multi-user.target.wants/homeos-wifi-country.service").is_symlink(), \
        "homeos-wifi-country.service is not enabled"
    assert (rootfs / "etc/systemd/system/timers.target.wants/homeos-wifi-retry.timer").is_symlink(), \
        "homeos-wifi-retry.timer is not enabled"

    # Verify deploy/*.rules match the installed HomeOS rules (with pi -> homeview).
    for rule in ("50-homeview-network.rules", "50-homeview-power.rules", "50-homeview-time.rules"):
        expected_rule = (repo_root / "deploy" / rule).read_text().replace(
            'subject.user === "pi"', 'subject.user === "homeview"'
        )
        installed_rule = (rootfs / "etc/polkit-1/rules.d" / rule).read_text()
        assert installed_rule == expected_rule, f"Installed {rule} drifted from deploy/{rule}"
        assert 'subject.user === "homeview"' in installed_rule

    assert (rootfs / "etc/udev/rules.d/99-backlight.rules").read_bytes() == (
        repo_root / "deploy/99-backlight.rules"
    ).read_bytes(), "Installed 99-backlight.rules drifted from deploy/"

    # Verify boot splash TGA matches os/boot/homeos-splash.tga.
    assert (rootfs / "lib/firmware/homeos-splash.tga").read_bytes() == (
        repo_root / "os/boot/homeos-splash.tga"
    ).read_bytes(), "Splash TGA in rootfs does not match os/boot/homeos-splash.tga"

    # Verify Rugix bootstrapping and state config.
    assert "system-size" in (rootfs / "etc/rugix/bootstrapping.toml").read_text()
    assert 'overlay = "in-memory"' in (rootfs / "etc/rugix/state.toml").read_text()
    state_homeos = (rootfs / "etc/rugix/state/homeos.toml").read_text()
    for persist_dir in (
        "/var/lib/homeview",
        "/etc/NetworkManager/system-connections",
        "/var/lib/NetworkManager",
        "/var/lib/systemd/timesync",
    ):
        assert persist_dir in state_homeos, f"Missing persisted directory {persist_dir}"

    assert "Storage=volatile" in (rootfs / "etc/systemd/journald.conf.d/homeos.conf").read_text()
    assert "debug.exception-trace = 1" in (rootfs / "etc/sysctl.d/90-homeos.conf").read_text()

    # Verify login prompts and package installer timers are masked, and SSH is disabled.
    for masked in (
        "getty@.service",
        "serial-getty@.service",
        "console-getty.service",
        "container-getty@.service",
        "autovt@.service",
        "apt-daily.timer",
        "apt-daily-upgrade.timer",
        "NetworkManager-wait-online.service",
    ):
        link = rootfs / "etc/systemd/system" / masked
        assert link.is_symlink() and os.readlink(link) == "/dev/null", (
            f"{masked} is not masked to /dev/null"
        )

    for ssh_unit in (
        "etc/systemd/system/multi-user.target.wants/ssh.service",
        "etc/systemd/system/sockets.target.wants/ssh.socket",
        "etc/systemd/system/sshd.service",
    ):
        assert not (rootfs / ssh_unit).exists(), f"SSH must not be enabled by default ({ssh_unit})"

    # Verify user 'homeview' has no password and belongs to video, render, input, audio.
    passwd = (rootfs / "etc/passwd").read_text()
    assert re.search(r"^homeview:x:1000:1000:.*:/var/lib/homeview:/usr/sbin/nologin$", passwd, re.M), (
        "User homeview missing or misconfigured in /etc/passwd"
    )
    shadow = (rootfs / "etc/shadow").read_text()
    for account in ("root", "homeview"):
        m_pw = re.search(rf"^{account}:([^:]*):", shadow, re.M)
        assert m_pw and m_pw.group(1).startswith("!"), f"Account {account} is not locked in /etc/shadow"

    groups = (rootfs / "etc/group").read_text()
    for grp in ("video", "render", "input", "audio"):
        assert re.search(rf"^{grp}:[^:]*:[^:]*:.*\bhomeview\b", groups, re.M), (
            f"User homeview missing from group {grp}"
        )

    # Verify seatd.service is enabled and its ExecStart group matches a group 'homeview' belongs to.
    seatd_wants = rootfs / "etc/systemd/system/multi-user.target.wants/seatd.service"
    assert seatd_wants.is_symlink(), "seatd.service is not enabled in multi-user.target.wants"
    seatd_unit = None
    for candidate in (
        rootfs / "etc/systemd/system/seatd.service",
        rootfs / "usr/lib/systemd/system/seatd.service",
        rootfs / "lib/systemd/system/seatd.service",
    ):
        if candidate.is_file():
            seatd_unit = candidate
            break
    assert seatd_unit is not None, "seatd.service unit file not found in rootfs"
    seatd_text = seatd_unit.read_text()
    m_exec = re.search(r"^ExecStart=(.+)$", seatd_text, re.M)
    assert m_exec, f"seatd.service missing ExecStart:\n{seatd_text}"
    seatd_exec = m_exec.group(1).strip()
    m_grp = re.search(r"(?:^|\s)-g\s+(\S+)", seatd_exec)
    assert m_grp, f"seatd.service ExecStart must specify -g <group>: {seatd_exec}"
    seatd_group = m_grp.group(1)
    assert re.search(rf"^{re.escape(seatd_group)}:[^:]*:[^:]*:.*\bhomeview\b", groups, re.M), (
        f"seatd.service allows group '{seatd_group}', but homeview is not in it"
    )
    print(f"seatd.service ({seatd_unit.relative_to(rootfs)}): ExecStart={seatd_exec} (group '{seatd_group}' includes 'homeview')")

    # Verify real-screen libraries (EGL/GLES/GBM/V3DV/DRM) and vc4/v3d kernel drivers exist in system-a.
    lib_dir = rootfs / "usr/lib/aarch64-linux-gnu"
    real_screen_libs = {}
    for label, pattern in (
        ("EGL", "libEGL.so*"),
        ("GLESv2", "libGLESv2.so*"),
        ("GBM", "libgbm.so*"),
        ("Broadcom Vulkan ICD", "libvulkan_broadcom.so*"),
        ("Mesa DRI vc4", "dri/vc4_dri.so"),
        ("Mesa DRI v3d", "dri/v3d_dri.so"),
    ):
        matches = sorted(str(p.relative_to(rootfs)) for p in lib_dir.glob(pattern))
        assert matches, f"Missing real-screen library/driver ({label}: {pattern}) under {lib_dir}"
        real_screen_libs[label] = matches
    gallium = sorted(str(p.relative_to(rootfs)) for p in lib_dir.glob("libgallium*.so*"))
    if gallium:
        real_screen_libs["Mesa Gallium"] = gallium
    dri_gallium = sorted(str(p.relative_to(rootfs)) for p in lib_dir.glob("dri/libgallium*.so*"))
    if dri_gallium:
        real_screen_libs["Mesa DRI Gallium"] = dri_gallium

    modules_dir = rootfs / "usr/lib/modules"
    for kern in ("rpi-v8", "rpi-2712"):
        kdirs = sorted(modules_dir.glob(f"*-{kern}"))
        assert kdirs, f"Missing kernel modules directory for {kern} under {modules_dir}"
        vc4_mods = sorted(str(p.relative_to(rootfs)) for p in kdirs[0].rglob("vc4.ko*"))
        v3d_mods = sorted(str(p.relative_to(rootfs)) for p in kdirs[0].rglob("v3d.ko*"))
        assert vc4_mods, f"Missing vc4 kernel module for {kern}"
        assert v3d_mods, f"Missing v3d kernel module for {kern}"
        real_screen_libs[f"{kern} vc4"] = vc4_mods
        real_screen_libs[f"{kern} v3d"] = v3d_mods

    for label, paths in real_screen_libs.items():
        print(f"Real-screen driver [{label}]: {', '.join(paths)}")

    # Verify package list, forbidden packages, and export package summary artifact.
    pkg_tsv = rootfs / "etc/homeos-packages.tsv"
    assert pkg_tsv.is_file(), "Missing /etc/homeos-packages.tsv"
    rows = []
    installed_names = set()
    for line in pkg_tsv.read_text().splitlines():
        if not line.strip():
            continue
        kb_str, name, ver = line.split("\t", 2)
        rows.append((int(kb_str), name, ver))
        installed_names.add(name)

    assert "rfkill" in installed_names, "Missing rfkill package"
    assert "vulkan-tools" in installed_names, "Missing vulkan-tools package"
    forbidden = {
        "gcc",
        "g++",
        "make",
        "bluez",
        "bluez-firmware",
        "cups",
        "cups-daemon",
        "man-db",
        "locales",
        "xwayland",
        "cron",
        "cron-daemon-common",
    }
    present_forbidden = sorted(forbidden & installed_names)
    assert not present_forbidden, f"Forbidden packages present: {present_forbidden}"
    assert not any(n.startswith("linux-headers-") for n in installed_names), (
        "Kernel headers should have been purged"
    )
    for cron_unit in (
        "etc/systemd/system/multi-user.target.wants/cron.service",
        "etc/systemd/system/cron.service",
        "usr/lib/systemd/system/cron.service",
        "lib/systemd/system/cron.service",
    ):
        assert not (rootfs / cron_unit).exists(), f"cron.service must not exist ({cron_unit})"

    total_kb = sum(r[0] for r in rows)
    total_mib = total_kb / 1024.0
    summary_lines = [
        f"HomeOS build: {homeos_ver}",
        f"Installed Debian packages: {len(rows)}",
        f"Total installed package size: {total_kb} KiB ({total_mib:.1f} MiB)",
        "",
        "Ten biggest packages (Installed-Size):",
    ]
    for kb, name, ver in rows[:10]:
        summary_lines.append(f"  {kb / 1024.0:7.1f} MiB  {name} ({ver})")
    summary_lines.append("")
    summary_lines.append("Full package list (KiB\tPackage\tVersion):")
    summary_lines.extend(f"  {kb}\t{name}\t{ver}" for kb, name, ver in rows)

    artifact_dir.mkdir(parents=True, exist_ok=True)
    (artifact_dir / "packages.txt").write_text("\n".join(summary_lines) + "\n")
    print("\n".join(summary_lines[:16]))


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--image", required=True, type=Path)
    parser.add_argument("--repo-root", required=True, type=Path)
    parser.add_argument("--artifacts", required=True, type=Path)
    args = parser.parse_args()

    img = args.image.resolve()
    assert img.is_file(), f"Image not found: {img}"
    img_mib = img.stat().st_size / MIB
    print(f"Image file: {img} ({img_mib:.1f} MiB, limit {IMAGE_MAX_MIB} MiB)")
    assert img_mib <= IMAGE_MAX_MIB, (
        f"Image size {img_mib:.1f} MiB exceeds limit {IMAGE_MAX_MIB} MiB"
    )

    artifact_dir = args.artifacts.resolve()
    artifact_dir.mkdir(parents=True, exist_ok=True)

    parts = check_partitions(img)
    check_config_partition(img, parts[1])

    with tempfile.TemporaryDirectory() as tmp:
        tmp_dir = Path(tmp)
        check_one_boot_partition(img, parts[2], "boot-a", 5, tmp_dir, artifact_dir, check_initramfs=True)
        check_one_boot_partition(img, parts[3], "boot-b", 6, tmp_dir, artifact_dir, check_initramfs=True)
        rootfs = extract_system_a(img, parts[5], tmp_dir)
        check_rootfs(rootfs, args.repo_root.resolve(), artifact_dir)

    print("check-image: ALL CHECKS PASSED")
    return 0


if __name__ == "__main__":
    sys.exit(main())
