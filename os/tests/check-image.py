#!/usr/bin/env python3
"""Verify the built HomeOS image layout, boot files, rootfs contents, rules, and size."""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

# Uncompressed sparse system.img ceiling in MiB. Rugix Bakery sizes partition 5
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
    # 1: config (256 MiB FAT32), 2: boot-a (128 MiB FAT32), 3: boot-b (128 MiB placeholder),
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

    # .rugix/bootstrap triggers Rugix Ctrl to create system-b + data filling the card on first boot.
    rugix_files = run(["mdir", "-b", "-i", target, "::/.rugix"]).stdout
    assert "bootstrap" in rugix_files, f"Missing .rugix/bootstrap marker:\n{rugix_files}"


def check_boot_partition(img: Path, part2: dict, tmp_dir: Path) -> None:
    target = mtools_target(img, part2["start"])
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
        "overlays",
    )
    for name in required_boot:
        assert name in files, f"Missing {name} on boot-a partition"
    assert any(f.startswith("bcm2712-rpi-cm5") and f.endswith(".dtb") for f in files), (
        "Missing Pi CM5 DTB on boot-a partition"
    )

    overlays = run(["mdir", "-b", "-i", target, "::/overlays"]).stdout
    assert "w1-gpio.dtbo" in overlays, "Missing overlays/w1-gpio.dtbo on boot-a"

    config_txt = mtype(target, "config.txt").decode()
    for line in (
        "arm_64bit=1",
        "auto_initramfs=1",
        "disable_splash=1",
        "dtoverlay=vc4-kms-v3d",
        "dtparam=audio=on",
        "dtoverlay=w1-gpio",
        "enable_uart=0",
    ):
        assert line in config_txt, f"config.txt missing '{line}':\n{config_txt}"

    with img.open("rb") as fh:
        (disk_id,) = struct.unpack("<I", fh.read(512)[440:444])
    expected_root = f"root=PARTUUID={disk_id:08X}-05"

    cmdline = mtype(target, "cmdline.txt").decode().strip()
    tokens = cmdline.split()
    for token in (
        "console=tty3",
        "loglevel=0",
        "logo.nologo",
        "vt.global_cursor_default=0",
        "fullscreen_logo=1",
        "fullscreen_logo_name=homeos-splash.tga",
        "rugix.init.quiet",
        "rootfstype=squashfs",
        "init=/usr/bin/rugix-ctrl",
    ):
        assert token in tokens, f"cmdline.txt missing '{token}': {cmdline}"
    assert any(t.lower() == expected_root.lower() for t in tokens), (
        f"cmdline.txt missing {expected_root}: {cmdline}"
    )
    assert "console=serial0" not in cmdline and "console=tty1" not in tokens, (
        f"cmdline.txt must not enable tty1/serial console: {cmdline}"
    )

    for initrd in ("initramfs8", "initramfs_2712"):
        local_initrd = tmp_dir / initrd
        mcopy_out(target, initrd, local_initrd)
        contents = run(["lsinitramfs", str(local_initrd)]).stdout
        assert "lib/firmware/homeos-splash.tga" in contents, (
            f"{initrd} does not bundle lib/firmware/homeos-splash.tga"
        )
        assert "squashfs" in contents, f"{initrd} missing squashfs module/support"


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

    assert (rootfs / "etc/homeos-version").read_text().strip() == expected_version

    hv_bin = rootfs / "usr/local/bin/homeview"
    assert hv_bin.is_file() and os.access(hv_bin, os.X_OK), "Missing executable /usr/local/bin/homeview"
    file_out = run(["file", str(hv_bin)]).stdout
    assert "ARM aarch64" in file_out, f"Unexpected binary architecture: {file_out}"

    # Verify Homeview systemd unit and enabled symlink.
    svc_file = rootfs / "etc/systemd/system/homeview.service"
    svc = svc_file.read_text()
    for expected in (
        "User=homeview",
        "WorkingDirectory=/var/lib/homeview",
        "Environment=WGPU_BACKEND=vulkan",
        "ExecStart=/usr/bin/cage -s -- /usr/local/bin/homeview --fullscreen",
        "Restart=always",
    ):
        assert expected in svc, f"homeview.service missing '{expected}'"
    assert "network-online.target" not in svc, "homeview.service must not wait for network-online"
    wants = rootfs / "etc/systemd/system/multi-user.target.wants/homeview.service"
    assert wants.is_symlink(), "homeview.service is not enabled in multi-user.target.wants"

    # Verify deploy/*.rules match the installed HomeOS rules (with pi -> homeview).
    for rule in ("50-homeview-network.rules", "50-homeview-power.rules", "50-homeview-time.rules"):
        expected_rule = (repo_root / "deploy" / rule).read_text().replace(
            'subject.user === "pi"', 'subject.user === "homeview"'
        )
        installed_rule = (rootfs / "etc/polkit-1/rules.d" / rule).read_text()
        assert installed_rule == expected_rule, f"Installed {rule} drifted from deploy/{rule}"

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
    ):
        assert persist_dir in state_homeos, f"Missing persisted directory {persist_dir}"

    assert "Storage=volatile" in (rootfs / "etc/systemd/journald.conf.d/homeos.conf").read_text()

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

    forbidden = {"gcc", "g++", "make", "bluez", "bluez-firmware", "cups", "cups-daemon", "man-db", "locales", "xwayland"}
    present_forbidden = sorted(forbidden & installed_names)
    assert not present_forbidden, f"Forbidden packages present: {present_forbidden}"
    assert not any(n.startswith("linux-headers-") for n in installed_names), (
        "Kernel headers should have been purged"
    )

    total_kb = sum(r[0] for r in rows)
    total_mib = total_kb / 1024.0
    summary_lines = [
        f"HomeOS version: {expected_version}",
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

    parts = check_partitions(img)
    check_config_partition(img, parts[1])

    with tempfile.TemporaryDirectory() as tmp:
        tmp_dir = Path(tmp)
        check_boot_partition(img, parts[2], tmp_dir)
        rootfs = extract_system_a(img, parts[5], tmp_dir)
        check_rootfs(rootfs, args.repo_root.resolve(), args.artifacts.resolve())

    print("check-image: ALL CHECKS PASSED")
    return 0


if __name__ == "__main__":
    sys.exit(main())
