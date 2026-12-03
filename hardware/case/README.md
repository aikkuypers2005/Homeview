# Homeview 3D-Printable Tabletop Case

A print-ready, Apple-inspired tabletop enclosure for the **Waveshare `10.1EP-CAPLCD`** 10.1" 1920×1200 touchscreen, **Raspberry Pi 4B**, and **Adafruit SHT45** temperature & humidity sensor — designed parametrically in Blender (`hardware/case/build_case.py`) directly against Waveshare's official `10.1EP-CAPLCD` 3D CAD assembly (`10_1EP-CAPLCD_3d.stp`).

## Key Features
- **Single-piece parts** sized cleanly for a **`320 × 320 × 300 mm`** print bed (largest part is `258 × 166 mm`).
- **Support-free FDM geometry:** `Front_Bezel` prints face-down for a smooth PEI front finish; `Rear_Shell` uses a sculpted ≤ 42° Apple-chamfered back printing flat on its rear plateau; `Tabletop_Stand` prints on its side so layer lines follow the bending load (5× stronger, zero supports).
- **Thermally isolated SHT45 chamber:** Places the Adafruit SHT45 in a baffled bottom-right pocket open directly to cool incoming room air (`4× M2.5` bosses at exact `20.32 × 12.70 mm` spacing) and sealed off from the Pi 4B's warm heatsinks.
- **Exact hardware alignment:** Uses Waveshare's exact asymmetric corner M2.5 mounts (`X = -106.27 / +111.83 mm`, `Z = ±66.50 mm`), twin acoustic speaker grilles aligned to both `SPK-2030` rear speakers, passive chimney exhaust/intake vents, and a bottom-center USB-C power cable exit threading straight through the stand's oval cable slot.
- **Ergonomic 18° tilt:** Non-tip `152 × 138 mm` rounded foot baseplate holds the screen tilted back 18° hovering 32 mm above the desk.

## STL Files (Exported 1:1 mm, Already Oriented for the Print Bed)

| File | Bed Footprint (X × Y × Z) | Orientation | Supports | Notes |
|---|---|---|---|---|
| [`stl/Test_Fit_Gauge.stl`](stl/Test_Fit_Gauge.stl) | `258.0 × 42.0 × 20.4 mm` | Face-down | None | **Print this first (~15 min)** to check screen width, asymmetric M2.5 corner holes, and SHT45 bosses. |
| [`stl/Front_Bezel.stl`](stl/Front_Bezel.stl) | `258.0 × 166.0 × 14.6 mm` | Face-down | None | Textured or smooth PEI plate gives a clean front finish. |
| [`stl/Rear_Shell.stl`](stl/Rear_Shell.stl) | `258.0 × 166.0 × 45.7 mm` | Rear plateau down | None | Sculpted 42° taper prints cleanly without supports; generous internal clearance for Pi 4B + GPIO wires. |
| [`stl/Tabletop_Stand.stl`](stl/Tabletop_Stand.stl) | `142.5 × 132.9 × 152.0 mm` | Side-down | None | Side-down orientation puts layers along the neck load for maximum strength. |

## Recommended Slicer Settings
- **Material:** **PETG** (recommended because the Pi 4B heatsinks reach 50–60 °C inside the rear cavity) or matte **PLA+** if running in a cool room.
- **Layer height:** `0.20 mm` (use `0.16 mm` on `Front_Bezel` for the cleanest chamfer).
- **Walls / Perimeters:** `3`–`4` (`1.2`–`1.6 mm` wall shell) for crisp self-tapping screw threads.
- **Infill:** `20%` gyroid (bump `Tabletop_Stand` to `30%`–`40%` for extra weighted stability).
- **Supports:** None required on any part.

## Hardware & Fastener List (BOM)
- `4×` **M2.5 × 8 mm** pan-head or socket-head screws — secure Waveshare's 4 steel-plate corner mounts to `Rear_Shell` (all 4 rear counterbores share a uniform 4.0 mm mounting shelf, Ø 6.2 mm bore fits a standard PH1 / 2 mm Allen driver).
- `4×` **M2.5 × 5 mm** screws — mount the **Adafruit SHT45** breakout onto the 4 standoffs inside the bottom-right sensor chamber.
- `6×` **M3 × 12 mm** socket-head or pan-head screws — join `Rear_Shell` to `Front_Bezel` (all 6 rear counterbores share a uniform 5.0 mm flange and thread 7.0 mm into `Front_Bezel`'s hidden `Ø 2.85 mm` bosses; no heat-set inserts needed).
- `4×` **M4 × 14 mm** socket-head bolts + `4×` **M4 hex nuts** — bolt `Tabletop_Stand` into `Rear_Shell`'s recessed rear pocket (nuts drop straight into the 4 internal hex nut traps inside `Rear_Shell`).
- *(Optional)* `4×` stick-on rubber/silicone feet underneath `Tabletop_Stand` so the display never slides when tapped.

## Assembly Order
1. **Test fit first:** Print `Test_Fit_Gauge.stl` and check glass width clearance, the two bottom Waveshare M2.5 corner mounts, and the 4 Adafruit SHT45 bosses.
2. **Pre-load M4 nuts:** Drop the `4×` M4 hex nuts into the internal hex traps inside `Rear_Shell` (a tiny dab of tape on the inside holds them while bolting the stand).
3. **Mount the SHT45:** Screw the Adafruit SHT45 onto the 4 M2.5 standoffs inside the bottom-right baffled pocket (sensor chip facing the rear louver vents), and route the 4-wire STEMMA QT cable out through the side wire notch toward the Pi's GPIO inner row (**Pin 1 Red 3.3V, Pin 3 Blue SDA, Pin 5 Yellow SCL, skip Pin 7, Pin 9 Black GND** — with power unplugged!).
4. **Route power cable:** Thread your USB-C power cord through the oval slot in `Tabletop_Stand`, through `Rear_Shell`'s bottom-center exit tunnel, around the left channel, and plug it into the Waveshare display board's **5V Type-C** power port.
5. **Close the enclosure:** Lay the Waveshare display face-down into `Front_Bezel`, seat `Rear_Shell` into the light-tight alignment lip, fasten the `4×` M2.5 corner screws and `6×` M3 perimeter screws, then bolt `Tabletop_Stand` onto the rear pocket with `4×` M4 bolts.

## Modifying Dimensions
All dimensions live in the `PARAMS` dictionary at the top of [`build_case.py`](build_case.py). Edit any measurement (e.g. `fit_tol`, `stand_tilt_deg`, or screw diameters) and re-run inside Blender (`homeview_case.blend` + all four STLs regenerate automatically in ~3 seconds).
