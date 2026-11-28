#!/usr/bin/env python3
"""Populate boot-b (partition 3) for copy B and write cmdline-verbose.txt on both boot partitions."""

from __future__ import annotations

import json
import os
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path

SRC_IMG = Path("/run/rugix/bakery/work/inputs/image")
DST_IMG = Path("/run/rugix/bakery/work/outputs/homeos.img")


def make_verbose_cmdline(quiet_cmdline: str) -> str:
    drop = {
        "console=tty3",
        "loglevel=0",
        "vt.global_cursor_default=0",
        "systemd.show_status=false",
        "rd.systemd.show_status=false",
        "udev.log_level=0",
        "rd.udev.log_level=0",
        "rugix.init.quiet",
        "quiet",
    }
    kept = [
        tok
        for tok in quiet_cmdline.split()
        if tok not in drop and not tok.startswith("fullscreen_logo")
    ]
    verbose_prefix = ["console=tty1", "loglevel=7", "systemd.show_status=true", "rd.systemd.show_status=true"]
    return " ".join(verbose_prefix + kept)


def main() -> None:
    subprocess.run(
        ["cp", "--reflink=auto", "--sparse=always", str(SRC_IMG), str(DST_IMG)],
        check=True,
    )

    info = json.loads(
        subprocess.check_output(["sfdisk", "--json", str(DST_IMG)], text=True)
    )["partitiontable"]
    parts = info["partitions"]
    part_a = parts[1]
    part_b = parts[2]

    with DST_IMG.open("rb") as fh:
        (disk_id,) = struct.unpack("<I", fh.read(512)[440:444])
    # util-linux libblkid stores MBR PARTUUIDs in lowercase and initramfs-tools
    # runs `blkid -l -t PARTUUID=... -o device` (case-sensitive), whereas Rugix's
    # prepare-boot writes uppercase hex; normalize both slots to lowercase hex.
    partuuid_a_upper = f"PARTUUID={disk_id:08X}-05"
    partuuid_a = f"PARTUUID={disk_id:08x}-05"
    partuuid_b = f"PARTUUID={disk_id:08x}-06"

    with tempfile.TemporaryDirectory() as tmp:
        tmp_dir = Path(tmp)
        boot_a_img = tmp_dir / "boot-a.img"
        boot_a_tree = tmp_dir / "boot-a"
        boot_b_img = tmp_dir / "boot-b.img"
        boot_a_tree.mkdir()

        a_offset = part_a["start"] * 512
        a_size = part_a["size"] * 512
        b_offset = part_b["start"] * 512
        b_size = part_b["size"] * 512

        with DST_IMG.open("rb") as src, boot_a_img.open("wb") as dst:
            src.seek(a_offset)
            dst.write(src.read(a_size))

        # Extract boot-a contents using mcopy.
        subprocess.run(
            ["mcopy", "-s", "-n", "-i", str(boot_a_img), "::/", str(boot_a_tree)],
            check=True,
        )

        cmdline_a_raw = (boot_a_tree / "cmdline.txt").read_text().strip()
        assert partuuid_a.lower() in cmdline_a_raw.lower(), f"Expected {partuuid_a} in {cmdline_a_raw}"
        cmdline_a = cmdline_a_raw.replace(partuuid_a_upper, partuuid_a)
        verbose_a = make_verbose_cmdline(cmdline_a)

        cmdline_a_file = tmp_dir / "cmdline-a.txt"
        cmdline_a_file.write_text(cmdline_a + "\n")
        subprocess.run(
            ["mcopy", "-o", "-i", str(boot_a_img), str(cmdline_a_file), "::/cmdline.txt"],
            check=True,
        )

        verbose_a_file = tmp_dir / "cmdline-verbose-a.txt"
        verbose_a_file.write_text(verbose_a + "\n")
        subprocess.run(
            ["mcopy", "-o", "-i", str(boot_a_img), str(verbose_a_file), "::/cmdline-verbose.txt"],
            check=True,
        )

        # Build boot-b tree with PARTUUID pointing to copy B (partition 6).
        boot_b_tree = tmp_dir / "boot-b"
        shutil.copytree(boot_a_tree, boot_b_tree)
        cmdline_b = cmdline_a.replace(partuuid_a, partuuid_b)
        (boot_b_tree / "cmdline.txt").write_text(cmdline_b + "\n")
        (boot_b_tree / "cmdline-verbose.txt").write_text(make_verbose_cmdline(cmdline_b) + "\n")

        with boot_b_img.open("wb") as fh:
            fh.truncate(b_size)
        subprocess.run(["mkfs.fat", "-F", "32", "-n", "BOOT-B", str(boot_b_img)], check=True)
        for entry in sorted(boot_b_tree.iterdir()):
            subprocess.run(
                ["mcopy", "-s", "-i", str(boot_b_img), str(entry), f"::/{entry.name}"],
                check=True,
            )

        # Write updated boot-a and populated boot-b into the disk image.
        with DST_IMG.open("r+b") as dst:
            dst.seek(a_offset)
            dst.write(boot_a_img.read_bytes())
            dst.seek(b_offset)
            dst.write(boot_b_img.read_bytes())
            dst.flush()
            os.fsync(dst.fileno())


if __name__ == "__main__":
    main()
