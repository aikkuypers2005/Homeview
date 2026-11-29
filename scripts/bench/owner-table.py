"""Turns `homeview --bench` JSON files into the owner's tables (Markdown).

Usage:
    python scripts/bench/owner-table.py RUN.json [SYNC.json]

RUN.json is a normal run (frame times as they are); SYNC.json, if given, is a run with
`--gpu-sync`, from which each step's chip time for its first frame and for its later
frames is taken (in a normal run a frame's chip time shows up in the frames after it).
"""

import json
import statistics
import sys


def load(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def fmt(value, digits=0):
    if value is None:
        return "-"
    return f"{value:.{digits}f}"


def pct(value):
    return "-" if value is None else f"{value * 100:.0f}%"


def where(mean, skip=("gpu",)):
    items = sorted(
        ((k, v) for k, v in mean.items() if k not in skip and v >= 0.5),
        key=lambda kv: -kv[1],
    )
    return ", ".join(f"{k} {v:.0f}" for k, v in items[:3])


def chip_times(sync):
    """Per step: median chip time of its first frame and of its later moving frames."""
    out = {}
    for sample in sync.get("samples", []):
        frames = sample["frames"]
        if not frames:
            continue
        entry = out.setdefault(sample["name"], {"first": [], "later": []})
        if sample["rest"]:
            # A rest has no first frame: every redraw counts alike.
            entry["first"].extend(f["phases_ms"].get("gpu") for f in frames)
            continue
        first = frames[0]["phases_ms"].get("gpu")
        later = [f["phases_ms"].get("gpu") for f in frames[1:] if f["moving"]]
        if first is not None:
            entry["first"].append(first)
        entry["later"].extend(x for x in later if x is not None)
    return {
        name: (
            statistics.median(v["first"]) if v["first"] else None,
            statistics.median(v["later"]) if v["later"] else None,
        )
        for name, v in out.items()
    }


def main():
    run = load(sys.argv[1])
    sync = chip_times(load(sys.argv[2])) if len(sys.argv) > 2 else {}
    h = run["header"]
    print(
        f"Build {h['commit']}, {h['surface']}, {h['backend']} on {h['adapter']}, "
        f"graphics {h['graphics'].split(' ')[0]}, language {h['language']}, "
        f"{h['rounds']} round(s).\n"
    )
    print(
        "| transition | tap to first movement ms | median frame ms | worst frame ms | late | "
        "over 25 ms | passes/frame | uploads/frame | chip ms, first frame | chip ms, later frames | "
        "where the time went (mean ms per frame) |"
    )
    print("|---|---|---|---|---|---|---|---|---|---|---|")
    for t in run["transitions"]:
        first, later = sync.get(t["name"], (None, None))
        tap = t["first_move_ms"] if t["first_move_ms"] is not None else t["tap_ms"]
        print(
            f"| {t['name']} | {fmt(tap)}{'' if t['first_move_ms'] is not None else ' (no movement)'} "
            f"| {fmt(t['median_ms'])} | {fmt(t['worst_ms'])} | {pct(t['late_share'])} "
            f"| {pct(t['over_budget_share'])} | {fmt(t['passes'], 1)} | {fmt(t['uploads'], 1)} "
            f"| {fmt(first)} | {fmt(later)} | {where(t['mean_ms'])} |"
        )
    print()
    print(
        "| rest screen | redraws/s | passes/redraw | uploads/redraw | median gap ms | worst gap ms | "
        "chip ms per redraw | passes by kind | where (mean ms per redraw) |"
    )
    print("|---|---|---|---|---|---|---|---|---|")
    for r in run["rests"]:
        first, later = sync.get(r["name"], (None, None))
        kinds = ", ".join(f"{k} {v:g}" for k, v in r["pass_kinds"].items())
        print(
            f"| {r['name']} | {fmt(r['redraws_per_sec'], 1)} | {fmt(r['passes_per_redraw'], 1)} "
            f"| {fmt(r['uploads_per_redraw'], 1)} | {fmt(r['median_gap_ms'])} | {fmt(r['worst_gap_ms'])} "
            f"| {fmt(first)} | {kinds} | {where(r['mean_ms'], skip=('gpu', 'other'))} |"
        )


if __name__ == "__main__":
    main()
