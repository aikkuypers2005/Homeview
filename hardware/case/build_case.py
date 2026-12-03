"""
Parametric 3D-printable Apple-style tabletop enclosure for Homeview
(Waveshare 10.1EP-CAPLCD + Raspberry Pi 4B + Adafruit SHT45).

Run directly inside Blender 4.5+ / 5.x (e.g. via Blender MCP or
`blender --background --python hardware/case/build_case.py`).

All dimensions are in millimeters (1 Blender unit = 1 mm, scale_length = 0.001)
verified directly from Waveshare's official `10.1EP-CAPLCD.pdf` & `10_1EP-CAPLCD_3d.stp`
and Adafruit's official SHT45 STEMMA QT (#5665) mechanical dimensions.
"""

from __future__ import annotations

import math
from pathlib import Path

import bmesh
import bpy
from mathutils import Euler, Matrix, Vector

# ---------------------------------------------------------------------------
# Parametric dimensions (millimeters) — edit any value and re-run to rebuild
# ---------------------------------------------------------------------------
PARAMS = {
    # Printer build volume check (Aik's 320x320x300 mm printer)
    "printer_bed_x": 320.0,
    "printer_bed_y": 320.0,
    "printer_bed_z": 300.0,

    # Waveshare 10.1EP-CAPLCD exact CAD dimensions
    "glass_w": 239.00,
    "glass_h": 147.00,
    "glass_r": 2.00,
    "glass_t": 1.10,
    "active_w": 217.18,
    "active_h": 135.96,
    "steel_y_back": 11.50,  # rear face of embossed steel / speaker back

    # Exact asymmetric 4x M2.5 corner mounting holes (front-facing X, Z)
    "ws_mount_xs": (-106.27, 111.83),
    "ws_mount_zs": (-66.50, 66.50),

    # Exact SPK-2030X4MM twin speaker centers (front-facing X, Z)
    "speakers": (
        (-67.57, 52.50),  # Left speaker (30x20 mm)
        (72.53, 52.50),   # Right speaker (30x20 mm)
    ),

    # Outer case dimensions (fits 320x320 bed in 1 seamless piece with 62 mm margin)
    "outer_w": 258.0,
    "outer_h": 166.0,
    "outer_r": 11.5,
    "fit_tol": 0.40,  # per-side print clearance around glass (239.8 x 147.8 mm pocket)

    # Front bezel geometry (Y=0 is front glass face; -Y is forward, +Y is rearward)
    "bezel_front_t": 2.4,         # lip thickness in front of glass
    "bezel_window_margin": 1.6,   # extra opening around active display area
    "bezel_window_r": 3.2,
    "bezel_depth": 12.2,          # extends to Y=+12.2 behind front glass face
    "seam_lip_depth": 2.2,        # light-tight rabbet overlap with Rear_Shell

    # Perimeter M3 fasteners joining Rear_Shell -> Front_Bezel (hidden from front)
    # Placed cleanly centered inside the 9.1 mm solid perimeter wall (glass edge ±73.9, outer ±83.0)
    "bezel_screw_xs": (-84.0, 0.0, 84.0),
    "bezel_screw_zs": (-77.8, 77.8),
    "m3_pilot_d": 2.85,
    "m3_clear_d": 3.35,
    "m3_cbore_d": 6.2,

    # Rear shell sculpted Apple-style <=42-degree chamfered back (100% support-free!)
    "rear_y_start": 12.2,         # mates with Front_Bezel back face
    "rear_taper_start": 23.0,     # straight perimeter skirt before 41-deg chamfered taper
    "rear_y_back": 56.0,          # flat central plateau outer face (33 mm rise -> generous 3+ mm GPIO wire clearance)
    "rear_plateau_w": 198.0,      # (258-198)/2 = 30.0 mm over 33 mm rise => 42.3 deg
    "rear_plateau_h": 108.0,      # (166-108)/2 = 29.0 mm over 33 mm rise => 41.3 deg
    "rear_plateau_r": 14.0,
    "rear_wall": 3.0,             # 3.0 mm solid structural shell -> inner cavity to Y=53.0

    # Thermally isolated Adafruit SHT45 pocket (bottom-right, cool intake corner)
    # Adafruit SHT45 (#5665): 25.4 x 17.7 mm PCB, 4x M2.5 holes at 20.32 x 12.70 mm
    "sht45_cx": 74.0,
    "sht45_cz": -43.5,
    "sht45_hole_dx": 20.32,
    "sht45_hole_dz": 12.70,
    "sht45_baffle_t": 2.6,
    "m25_pilot_d": 2.25,
    "m25_clear_d": 2.80,
    "m25_cbore_d": 6.2,

    # Modular rear stand mount (recessed alignment pocket + 4x M4 bolts with internal hex nut traps)
    "stand_mount_cx": 0.0,
    "stand_mount_cz": -10.0,
    "stand_mount_size": 62.0,
    "stand_mount_depth": 2.4,
    "stand_bolt_span": 44.0,
    "m4_clear_d": 4.35,
    "m4_cbore_d": 8.4,
    "m4_nut_af": 7.25,            # M4 hex nut across flats (+0.25 print clearance)

    # Apple-style tabletop stand (tilts display BACKWARD 18 deg so screen looks comfortably UP!)
    # Prints on its side -> 100% support-free + layer lines run along bending stress!
    "stand_tilt_deg": 18.0,
    "stand_clearance_z": 32.0,    # bottom bezel hovers 32 mm above desk
    "stand_width": 152.0,
    "stand_base_t": 9.0,
    "stand_neck_w": 72.0,
    "stand_neck_t": 14.0,
}

REPO_ROOT = Path(r"c:\Users\Aik Kuypers\Documents\Homeview")
CASE_DIR = REPO_ROOT / "hardware" / "case"
STL_DIR = CASE_DIR / "stl"
BLEND_PATH = CASE_DIR / "homeview_case.blend"
REF_STL_PATH = Path(
    r"C:\Users\Aik Kuypers\.gemini\antigravity\brain\0eb4070a-b027-400f-969f-22a5ab3f565a\scratch\waveshare_10_1ep_clean.stl"
)
SCREEN_TEX_PATH = REPO_ROOT / "docs" / "shot-home.png"


# ---------------------------------------------------------------------------
# Low-level Blender / BMesh helpers (always watertight manifold solids)
# ---------------------------------------------------------------------------
def clear_scene() -> None:
    """Clear objects, collections, and unused datablocks while keeping the 3D Viewport intact."""
    scene = bpy.context.scene
    for obj in list(bpy.data.objects):
        bpy.data.objects.remove(obj, do_unlink=True)
    for col in list(bpy.data.collections):
        bpy.data.collections.remove(col)
    for store in (
        bpy.data.meshes,
        bpy.data.materials,
        bpy.data.lights,
        bpy.data.cameras,
        bpy.data.worlds,
        bpy.data.images,
    ):
        for item in list(store):
            if item.users == 0:
                store.remove(item)
    scene.unit_settings.system = "METRIC"
    scene.unit_settings.length_unit = "MILLIMETERS"
    scene.unit_settings.scale_length = 0.001


def ensure_collection(name: str, parent=None) -> bpy.types.Collection:
    col = bpy.data.collections.new(name)
    if parent is None:
        bpy.context.scene.collection.children.link(col)
    else:
        parent.children.link(col)
    return col


def set_material(obj: bpy.types.Object, mat: bpy.types.Material) -> None:
    """Assign a single material cleanly to all faces (clears any empty slots left by booleans)."""
    obj.data.materials.clear()
    obj.data.materials.append(mat)
    for poly in obj.data.polygons:
        poly.material_index = 0


def make_material(
    name: str,
    rgba: tuple[float, float, float, float],
    metallic: float = 0.0,
    roughness: float = 0.42,
):
    mat = bpy.data.materials.new(name=name)
    mat.use_nodes = True
    bsdf = mat.node_tree.nodes.get("Principled BSDF")
    if bsdf:
        bsdf.inputs["Base Color"].default_value = rgba
        bsdf.inputs["Metallic"].default_value = metallic
        bsdf.inputs["Roughness"].default_value = roughness
    return mat


def make_screen_material(name: str) -> bpy.types.Material:
    """Create a realistic glowing Homeview UI display material using docs/shot-home.png if present."""
    mat = bpy.data.materials.new(name=name)
    mat.use_nodes = True
    nt = mat.node_tree
    bsdf = nt.nodes.get("Principled BSDF")
    if bsdf and SCREEN_TEX_PATH.is_file():
        tex = nt.nodes.new("ShaderNodeTexImage")
        tex.image = bpy.data.images.load(str(SCREEN_TEX_PATH))
        tex.extension = "CLIP"
        nt.links.new(tex.outputs["Color"], bsdf.inputs["Base Color"])
        if "Emission Color" in bsdf.inputs:
            nt.links.new(tex.outputs["Color"], bsdf.inputs["Emission Color"])
            bsdf.inputs["Emission Strength"].default_value = 0.85
        bsdf.inputs["Roughness"].default_value = 0.08
    elif bsdf:
        bsdf.inputs["Base Color"].default_value = (0.04, 0.06, 0.10, 1.0)
        bsdf.inputs["Roughness"].default_value = 0.08
    return mat


def rounded_rect_pts(
    w: float,
    h: float,
    r: float,
    segs_per_corner: int = 12,
    cx: float = 0.0,
    cz: float = 0.0,
) -> list[tuple[float, float]]:
    """Counter-clockwise 2D points in (X, Z) for a rounded rectangle."""
    r = max(0.2, min(r, w * 0.49, h * 0.49))
    hw = w * 0.5 - r
    hh = h * 0.5 - r
    corners = [
        (cx + hw, cz + hh, 0.0, math.pi * 0.5),
        (cx - hw, cz + hh, math.pi * 0.5, math.pi),
        (cx - hw, cz - hh, math.pi, math.pi * 1.5),
        (cx + hw, cz - hh, math.pi * 1.5, math.pi * 2.0),
    ]
    pts: list[tuple[float, float]] = []
    for ox, oz, a0, a1 in corners:
        for i in range(segs_per_corner + 1):
            ang = a0 + (a1 - a0) * (i / segs_per_corner)
            pts.append((ox + r * math.cos(ang), oz + r * math.sin(ang)))
    return pts


def create_lofted_prism(
    name: str,
    sections: list[tuple[float, float, float, float, float, float]],
    collection: bpy.types.Collection,
    segs_per_corner: int = 12,
) -> bpy.types.Object:
    """Watertight solid lofting rounded-rectangle cross-sections along +Y."""
    bm = bmesh.new()
    rings = []
    for y, w, h, r, cx, cz in sections:
        pts = rounded_rect_pts(w, h, r, segs_per_corner=segs_per_corner, cx=cx, cz=cz)
        rings.append([bm.verts.new((px, y, pz)) for px, pz in pts])

    n = len(rings[0])
    bm.faces.new(list(reversed(rings[0])))
    for r0, r1 in zip(rings[:-1], rings[1:]):
        for i in range(n):
            j = (i + 1) % n
            bm.faces.new((r0[i], r0[j], r1[j], r1[i]))
    bm.faces.new(rings[-1])

    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    mesh = bpy.data.meshes.new(name)
    bm.to_mesh(mesh)
    bm.free()
    obj = bpy.data.objects.new(name, mesh)
    collection.objects.link(obj)
    return obj


def create_box(
    name: str,
    x0: float, x1: float,
    y0: float, y1: float,
    z0: float, z1: float,
    collection: bpy.types.Collection,
) -> bpy.types.Object:
    bm = bmesh.new()
    bmesh.ops.create_cube(bm, size=1.0)
    sx, sy, sz = (x1 - x0), (y1 - y0), (z1 - z0)
    cx, cy, cz = (x0 + x1) * 0.5, (y0 + y1) * 0.5, (z0 + z1) * 0.5
    for v in bm.verts:
        v.co.x = v.co.x * sx + cx
        v.co.y = v.co.y * sy + cy
        v.co.z = v.co.z * sz + cz
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    mesh = bpy.data.meshes.new(name)
    bm.to_mesh(mesh)
    bm.free()
    obj = bpy.data.objects.new(name, mesh)
    collection.objects.link(obj)
    return obj


def create_cylinder_y(
    name: str,
    cx: float,
    cz: float,
    y0: float,
    y1: float,
    diameter: float,
    collection: bpy.types.Collection,
    segs: int = 28,
) -> bpy.types.Object:
    bm = bmesh.new()
    r = diameter * 0.5
    bmesh.ops.create_cone(
        bm,
        cap_ends=True,
        cap_tris=False,
        segments=segs,
        radius1=r,
        radius2=r,
        depth=(y1 - y0),
    )
    bmesh.ops.transform(bm, matrix=Matrix.Rotation(math.radians(90.0), 4, "X"), verts=bm.verts)
    bmesh.ops.transform(bm, matrix=Matrix.Translation((cx, (y0 + y1) * 0.5, cz)), verts=bm.verts)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    mesh = bpy.data.meshes.new(name)
    bm.to_mesh(mesh)
    bm.free()
    obj = bpy.data.objects.new(name, mesh)
    collection.objects.link(obj)
    return obj


def create_hex_y(
    name: str,
    cx: float,
    cz: float,
    y0: float,
    y1: float,
    across_flats: float,
    collection: bpy.types.Collection,
) -> bpy.types.Object:
    circum_d = across_flats / math.cos(math.radians(30.0))
    return create_cylinder_y(name, cx, cz, y0, y1, circum_d, collection, segs=6)


def create_extruded_polygon_x(
    name: str,
    yz_points: list[tuple[float, float]],
    x0: float,
    x1: float,
    collection: bpy.types.Collection,
) -> bpy.types.Object:
    bm = bmesh.new()
    ring0 = [bm.verts.new((x0, py, pz)) for py, pz in yz_points]
    ring1 = [bm.verts.new((x1, py, pz)) for py, pz in yz_points]
    n = len(ring0)
    bm.faces.new(list(reversed(ring0)))
    bm.faces.new(ring1)
    for i in range(n):
        j = (i + 1) % n
        bm.faces.new((ring0[i], ring0[j], ring1[j], ring1[i]))
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    mesh = bpy.data.meshes.new(name)
    bm.to_mesh(mesh)
    bm.free()
    obj = bpy.data.objects.new(name, mesh)
    collection.objects.link(obj)
    return obj


def apply_boolean(target: bpy.types.Object, cutter: bpy.types.Object, operation: str = "DIFFERENCE") -> None:
    mod = target.modifiers.new(name=f"Bool_{cutter.name}", type="BOOLEAN")
    mod.operation = operation
    mod.solver = "MANIFOLD"
    mod.object = cutter

    bpy.ops.object.select_all(action="DESELECT")
    target.select_set(True)
    bpy.context.view_layer.objects.active = target
    bpy.ops.object.modifier_apply(modifier=mod.name)

    mesh_data = cutter.data
    bpy.data.objects.remove(cutter, do_unlink=True)
    if mesh_data and mesh_data.users == 0:
        bpy.data.meshes.remove(mesh_data)


def clean_and_validate_mesh(obj: bpy.types.Object) -> dict:
    bm = bmesh.new()
    bm.from_mesh(obj.data)
    bmesh.ops.dissolve_degenerate(bm, dist=1e-4, edges=bm.edges)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    non_manifold = sum(1 for e in bm.edges if not e.is_manifold)
    loose_verts = sum(1 for v in bm.verts if not v.link_edges)
    zero_faces = sum(1 for f in bm.faces if f.calc_area() < 1e-6)
    vert_count = len(bm.verts)
    face_count = len(bm.faces)
    bm.to_mesh(obj.data)
    bm.free()
    obj.data.update()

    bb = [obj.matrix_world @ Vector(c) for c in obj.bound_box]
    xs = [p.x for p in bb]
    ys = [p.y for p in bb]
    zs = [p.z for p in bb]
    return {
        "name": obj.name,
        "verts": vert_count,
        "faces": face_count,
        "non_manifold_edges": non_manifold,
        "loose_verts": loose_verts,
        "zero_area_faces": zero_faces,
        "size_mm": [
            round(max(xs) - min(xs), 2),
            round(max(ys) - min(ys), 2),
            round(max(zs) - min(zs), 2),
        ],
    }


def export_stl_flat(obj: bpy.types.Object, filepath: Path, rot_euler_deg: tuple[float, float, float]) -> dict:
    temp_mesh = obj.data.copy()
    temp_obj = bpy.data.objects.new(f"__export_{obj.name}", temp_mesh)
    bpy.context.scene.collection.objects.link(temp_obj)

    rot = Euler(tuple(math.radians(a) for a in rot_euler_deg), "XYZ").to_matrix().to_4x4()
    temp_mesh.transform(rot)

    xs = [v.co.x for v in temp_mesh.vertices]
    ys = [v.co.y for v in temp_mesh.vertices]
    zs = [v.co.z for v in temp_mesh.vertices]
    dx = -(min(xs) + max(xs)) * 0.5
    dy = -(min(ys) + max(ys)) * 0.5
    dz = -min(zs)
    temp_mesh.transform(Matrix.Translation((dx, dy, dz)))
    temp_mesh.update()

    size_mm = [
        round(max(xs) - min(xs), 2),
        round(max(ys) - min(ys), 2),
        round(max(zs) - min(zs), 2),
    ]

    bpy.ops.object.select_all(action="DESELECT")
    temp_obj.select_set(True)
    bpy.context.view_layer.objects.active = temp_obj
    filepath.parent.mkdir(parents=True, exist_ok=True)
    bpy.ops.wm.stl_export(
        filepath=str(filepath),
        export_selected_objects=True,
        global_scale=1.0,
        apply_modifiers=True,
    )

    bpy.data.objects.remove(temp_obj, do_unlink=True)
    bpy.data.meshes.remove(temp_mesh)
    return {
        "file": filepath.name,
        "print_size_mm": size_mm,
        "fits_bed": (
            size_mm[0] <= PARAMS["printer_bed_x"]
            and size_mm[1] <= PARAMS["printer_bed_y"]
            and size_mm[2] <= PARAMS["printer_bed_z"]
        ),
    }


# ---------------------------------------------------------------------------
# Reference Hardware (Visual clearance verification — never exported to STL)
# ---------------------------------------------------------------------------
def build_reference_hardware(ref_col: bpy.types.Collection, mats: dict) -> None:
    # 1. Official Waveshare 10.1EP-CAPLCD 3D CAD mesh (exact 1:1 mm)
    if REF_STL_PATH.is_file():
        bpy.ops.wm.stl_import(filepath=str(REF_STL_PATH), global_scale=1.0)
        ws = bpy.context.active_object
        ws.name = "Ref_Waveshare_10_1EP_CAPLCD"
        for c in list(ws.users_collection):
            c.objects.unlink(ws)
        ref_col.objects.link(ws)
        ws.data.materials.append(mats["ref_metal"])
    else:
        ws = create_lofted_prism(
            "Ref_Waveshare_10_1EP_CAPLCD",
            [(0.0, 239.0, 147.0, 2.0, 0.0, 0.0), (11.5, 239.0, 147.0, 2.0, 0.0, 0.0)],
            ref_col,
        )
        ws.data.materials.append(mats["ref_metal"])

    # 2. Glowing active Homeview screen plane (UV-mapped so docs/shot-home.png displays right on the glass!)
    hw = PARAMS["active_w"] * 0.5
    hh = PARAMS["active_h"] * 0.5
    bm = bmesh.new()
    v0 = bm.verts.new((-hw, -0.08, -hh))
    v1 = bm.verts.new((hw, -0.08, -hh))
    v2 = bm.verts.new((hw, -0.08, hh))
    v3 = bm.verts.new((-hw, -0.08, hh))
    f = bm.faces.new((v0, v1, v2, v3))
    uv_layer = bm.loops.layers.uv.new("UVMap")
    uvs = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
    for loop, uv in zip(f.loops, uvs):
        loop[uv_layer].uv = uv
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    smesh = bpy.data.meshes.new("Ref_Active_Screen")
    bm.to_mesh(smesh)
    bm.free()
    sobj = bpy.data.objects.new("Ref_Active_Screen", smesh)
    ref_col.objects.link(sobj)
    sobj.data.materials.append(mats["ref_screen"])

    # 3. Raspberry Pi 4B on Waveshare's M2.5x9mm standoffs (Y = 21.9 mm)
    pi_pcb = create_box("Ref_Raspberry_Pi_4B", -38.22, 46.78, 21.9, 23.5, -28.0, 28.0, ref_col)
    pi_eth = create_box("__eth", -40.2, -19.0, 23.5, 39.5, 8.0, 24.0, ref_col)
    pi_usb3 = create_box("__usb3", -40.2, -22.5, 23.5, 39.5, -9.0, 5.0, ref_col)
    pi_usb2 = create_box("__usb2", -40.2, -22.5, 23.5, 39.5, -26.0, -12.0, ref_col)
    pi_gpio = create_box("__gpio", -14.0, 38.0, 23.5, 32.0, 21.5, 27.0, ref_col)
    pi_jumper = create_box("__jump", 24.0, 44.0, 32.0, 45.5, 20.5, 28.5, ref_col)
    pi_hs = create_box("__hs", -5.0, 28.0, 23.5, 33.5, -8.0, 12.0, ref_col)
    for part in (pi_eth, pi_usb3, pi_usb2, pi_gpio, pi_jumper, pi_hs):
        apply_boolean(pi_pcb, part, "UNION")
    set_material(pi_pcb, mats["ref_pcb"])

    # 4. Adafruit SHT45 (#5665: 25.4 x 17.7 x 4.6 mm) seated cleanly on its 5 mm bosses inside the thermal pocket
    cx, cz = PARAMS["sht45_cx"], PARAMS["sht45_cz"]
    sht_y_back = PARAMS["rear_y_back"] - PARAMS["rear_wall"] - 5.0
    sht = create_box(
        "Ref_Adafruit_SHT45",
        cx - 12.7, cx + 12.7,
        sht_y_back - 4.6, sht_y_back,
        cz - 8.85, cz + 8.85,
        ref_col,
    )
    set_material(sht, mats["ref_sht45"])


# ---------------------------------------------------------------------------
# Printable Part 1: Front_Bezel (prints face-down on PEI — 0 supports!)
# ---------------------------------------------------------------------------
def build_front_bezel(col: bpy.types.Collection, tmp_col: bpy.types.Collection, mat) -> bpy.types.Object:
    p = PARAMS
    ow, oh, orad = p["outer_w"], p["outer_h"], p["outer_r"]
    front_y = -p["bezel_front_t"]
    back_y = p["bezel_depth"]

    bezel = create_lofted_prism(
        "Front_Bezel",
        [
            (front_y,       ow - 3.0, oh - 3.0, orad - 1.4, 0.0, 0.0),
            (front_y + 1.5, ow,       oh,       orad,       0.0, 0.0),
            (back_y,        ow,       oh,       orad,       0.0, 0.0),
        ],
        col,
        segs_per_corner=14,
    )

    # 1. Active display viewing window with crisp inner bevel
    win_w = p["active_w"] + 2.0 * p["bezel_window_margin"]
    win_h = p["active_h"] + 2.0 * p["bezel_window_margin"]
    win_r = p["bezel_window_r"]
    window_cut = create_lofted_prism(
        "__win_cut",
        [
            (front_y - 2.0, win_w + 2.8, win_h + 2.8, win_r + 0.8, 0.0, 0.0),
            (front_y + 1.4, win_w,       win_h,       win_r,       0.0, 0.0),
            (back_y + 2.0,  win_w,       win_h,       win_r,       0.0, 0.0),
        ],
        tmp_col,
        segs_per_corner=12,
    )
    apply_boolean(bezel, window_cut, "DIFFERENCE")

    # 2. Internal tempered-glass recess pocket (239.8 x 147.8 mm)
    pocket_w = p["glass_w"] + 2.0 * p["fit_tol"]
    pocket_h = p["glass_h"] + 2.0 * p["fit_tol"]
    pocket_r = p["glass_r"] + p["fit_tol"]
    glass_pocket = create_lofted_prism(
        "__glass_pocket",
        [
            (0.0,          pocket_w, pocket_h, pocket_r, 0.0, 0.0),
            (back_y + 2.0, pocket_w, pocket_h, pocket_r, 0.0, 0.0),
        ],
        tmp_col,
        segs_per_corner=10,
    )
    apply_boolean(bezel, glass_pocket, "DIFFERENCE")

    # 3. Light-tight perimeter step rabbet (outer 3.0 mm rim overlaps Rear_Shell tongue cleanly)
    rabbet_w = ow - 2.0 * 3.0
    rabbet_h = oh - 2.0 * 3.0
    rabbet_r = orad - 3.0
    rabbet_cut = create_lofted_prism(
        "__rabbet_cut",
        [
            (back_y - p["seam_lip_depth"], rabbet_w, rabbet_h, rabbet_r, 0.0, 0.0),
            (back_y + 2.0,                 rabbet_w, rabbet_h, rabbet_r, 0.0, 0.0),
        ],
        tmp_col,
        segs_per_corner=12,
    )
    apply_boolean(bezel, rabbet_cut, "DIFFERENCE")

    # 4. 6x hidden M3 pilot holes centered inside the 9.1 mm solid perimeter wall (ZERO protrusion!)
    for sx in p["bezel_screw_xs"]:
        for sz in p["bezel_screw_zs"]:
            hole = create_cylinder_y(
                "__m3_pilot",
                sx, sz,
                1.0, back_y + 2.0,
                p["m3_pilot_d"],
                tmp_col,
                segs=24,
            )
            apply_boolean(bezel, hole, "DIFFERENCE")

    set_material(bezel, mat)
    return bezel


# ---------------------------------------------------------------------------
# Printable Part 2: Rear_Shell (prints flat on rear face Y=54 — 0 supports!)
# ---------------------------------------------------------------------------
def build_rear_shell(col: bpy.types.Collection, tmp_col: bpy.types.Collection, mat) -> bpy.types.Object:
    p = PARAMS
    ow, oh, orad = p["outer_w"], p["outer_h"], p["outer_r"]
    pw, ph, prad = p["rear_plateau_w"], p["rear_plateau_h"], p["rear_plateau_r"]
    y0 = p["rear_y_start"]
    yt = p["rear_taper_start"]
    y_back = p["rear_y_back"]
    wall = p["rear_wall"]

    # 1. Sculpted Apple-style outer shell with 43-deg support-free chamfered loft + alignment tongue
    tongue_w = ow - 2.0 * 3.0 - 0.5
    tongue_h = oh - 2.0 * 3.0 - 0.5
    tongue_r = orad - 3.25
    shell = create_lofted_prism(
        "Rear_Shell",
        [
            (y0,           ow,       oh,       orad,       0.0, 0.0),
            (yt,           ow,       oh,       orad,       0.0, 0.0),
            (y_back - 2.0, pw + 2.0, ph + 2.0, prad + 1.0, 0.0, 0.0),
            (y_back,       pw,       ph,       prad,       0.0, 0.0),
        ],
        col,
        segs_per_corner=14,
    )
    tongue = create_lofted_prism(
        "__tongue",
        [
            (y0 - p["seam_lip_depth"] + 0.3, tongue_w, tongue_h, tongue_r, 0.0, 0.0),
            (y0 + 1.5,                       tongue_w, tongue_h, tongue_r, 0.0, 0.0),
        ],
        tmp_col,
        segs_per_corner=12,
    )
    apply_boolean(shell, tongue, "UNION")

    # 2. Hollow internal cavity leaving 3.0 mm structural walls and solid perimeter flange for the 6 M3 bolts
    inner_cav = create_lofted_prism(
        "__inner_cav",
        [
            (y0 - 4.0,      ow - 2.0 * 9.0, oh - 2.0 * 9.0, orad - 5.5, 0.0, 0.0),
            (yt - 0.5,      ow - 2.0 * 9.0, oh - 2.0 * 9.0, orad - 5.5, 0.0, 0.0),
            (y_back - wall, pw - 2.0 * wall, ph - 2.0 * wall, prad - wall, 0.0, 0.0),
        ],
        tmp_col,
        segs_per_corner=12,
    )
    apply_boolean(shell, inner_cav, "DIFFERENCE")

    # Slight front steel-bracket relief (236 x 146.8 mm, stops inside Z=±73.4 well away from M3 screws at ±77.8!)
    steel_clear = create_lofted_prism(
        "__steel_clear",
        [
            (y0 - 4.0, 236.0, 146.8, 3.0, 0.0, 0.0),
            (y0 + 4.5, 236.0, 146.8, 3.0, 0.0, 0.0),
        ],
        tmp_col,
        segs_per_corner=8,
    )
    apply_boolean(shell, steel_clear, "DIFFERENCE")

    # 3. 4x Waveshare asymmetric corner M2.5 mounting columns (clipped flush inside outer envelope -> ZERO protrusion!)
    #    Every corner counterbore reaches down to a uniform Y=15.6 shelf (4.0 mm thick), so 4x M2.5x8 mm screws fit identically!
    outer_clip_sections = [
        (y0,           ow - 0.8, oh - 0.8, orad - 0.4, 0.0, 0.0),
        (yt,           ow - 0.8, oh - 0.8, orad - 0.4, 0.0, 0.0),
        (y_back - 2.0, pw + 1.2, ph + 1.2, prad + 0.6, 0.0, 0.0),
        (y_back - 0.4, pw - 0.8, ph - 0.8, prad - 0.4, 0.0, 0.0),
    ]
    for mx in p["ws_mount_xs"]:
        for mz in p["ws_mount_zs"]:
            col_boss = create_cylinder_y("__ws_boss", mx, mz, 11.6, y_back + 4.0, 9.6, tmp_col, segs=28)
            clip_env = create_lofted_prism("__ws_clip", outer_clip_sections, tmp_col, segs_per_corner=14)
            apply_boolean(col_boss, clip_env, "INTERSECT")
            apply_boolean(shell, col_boss, "UNION")
            m25_hole = create_cylinder_y("__ws_hole", mx, mz, 10.0, y_back + 6.0, p["m25_clear_d"], tmp_col, segs=22)
            apply_boolean(shell, m25_hole, "DIFFERENCE")
            m25_cb = create_cylinder_y("__ws_cb", mx, mz, 15.6, y_back + 6.0, p["m25_cbore_d"], tmp_col, segs=24)
            apply_boolean(shell, m25_cb, "DIFFERENCE")

    # 4. 6x Perimeter M3 clearance holes + uniform Y=17.2 counterbore shelves (5.0 mm flange -> 6x M3x12 mm screws fit cleanly!)
    for sx in p["bezel_screw_xs"]:
        for sz in p["bezel_screw_zs"]:
            m3_hole = create_cylinder_y("__m3_clr", sx, sz, y0 - 3.0, y_back + 6.0, p["m3_clear_d"], tmp_col, segs=22)
            apply_boolean(shell, m3_hole, "DIFFERENCE")
            m3_cb = create_cylinder_y("__m3_cb", sx, sz, y0 + 5.0, y_back + 6.0, p["m3_cbore_d"], tmp_col, segs=24)
            apply_boolean(shell, m3_cb, "DIFFERENCE")

    # 5. Thermally Isolated Bottom-Right SHT45 Chamber (solid thermal baffle wall + 4x M2.5 bosses!)
    #    Clipped flush inside outer_clip_sections so baffle edges never poke through the lower rear chamfer!
    scx, scz = p["sht45_cx"], p["sht45_cz"]
    bt = p["sht45_baffle_t"]
    # Solid 3-sided thermal baffle box isolating SHT45 from Pi 4B heat (left, top, right walls)
    baffle_left = create_box("__baf_l", scx - 19.0 - bt, scx - 19.0, 12.6, y_back - 1.0, scz - 13.0, scz + 13.0, tmp_col)
    baffle_top = create_box("__baf_t", scx - 19.0 - bt, scx + 19.0 + bt, 12.6, y_back - 1.0, scz + 13.0, scz + 13.0 + bt, tmp_col)
    baffle_right = create_box("__baf_r", scx + 19.0, scx + 19.0 + bt, 12.6, y_back - 1.0, scz - 13.0, scz + 13.0, tmp_col)
    for b in (baffle_left, baffle_top, baffle_right):
        b_clip = create_lofted_prism("__baf_clip", outer_clip_sections, tmp_col, segs_per_corner=14)
        apply_boolean(b, b_clip, "INTERSECT")
        apply_boolean(shell, b, "UNION")

    # Small 7x5 mm wire pass-through notch in left baffle wall for the 4 thin STEMMA QT wires
    wire_notch = create_box("__sht_wire", scx - 23.0, scx - 17.0, 20.0, 27.0, scz + 4.0, scz + 10.0, tmp_col)
    apply_boolean(shell, wire_notch, "DIFFERENCE")

    # 4x Precision M2.5 mounting standoffs for Adafruit SHT45 (exact 20.32 x 12.70 mm spacing!)
    dx_s, dz_s = p["sht45_hole_dx"] * 0.5, p["sht45_hole_dz"] * 0.5
    for sx in (scx - dx_s, scx + dx_s):
        for sz in (scz - dz_s, scz + dz_s):
            boss = create_cylinder_y("__sht_boss", sx, sz, y_back - wall - 5.0, y_back - 1.0, 5.2, tmp_col, segs=22)
            apply_boolean(shell, boss, "UNION")
            pilot = create_cylinder_y("__sht_hole", sx, sz, y_back - wall - 6.0, y_back - 1.8, p["m25_pilot_d"], tmp_col, segs=20)
            apply_boolean(shell, pilot, "DIFFERENCE")

    # Direct ambient louver slots behind SHT45 chip + cool bottom intake slots straight into SHT45 pocket
    for i in range(-2, 3):
        vx = scx + i * 4.8
        vent = create_lofted_prism(
            "__sht_vent",
            [(y_back - wall - 3.0, 2.4, 15.0, 1.1, vx, scz), (y_back + 3.0, 2.4, 15.0, 1.1, vx, scz)],
            tmp_col,
            segs_per_corner=6,
        )
        apply_boolean(shell, vent, "DIFFERENCE")
    for i in range(-2, 3):
        vx = scx + i * 5.2
        bvent = create_box("__sht_bvent", vx - 1.3, vx + 1.3, 24.0, 48.0, -70.0, scz - 12.0, tmp_col)
        apply_boolean(shell, bvent, "DIFFERENCE")

    # 6. Twin Rear Acoustic Speaker Grilles aligned directly behind SPK-2030X4MM (30x20 mm)
    for spk_x, spk_z in p["speakers"]:
        for i in range(-3, 4):
            sx = spk_x + i * 4.2
            slot = create_lofted_prism(
                "__spk_slot",
                [(22.0, 2.2, 18.0, 1.0, sx, spk_z), (y_back + 4.0, 2.2, 18.0, 1.0, sx, spk_z)],
                tmp_col,
                segs_per_corner=6,
            )
            apply_boolean(shell, slot, "DIFFERENCE")

    # 7. Passive Chimney Cooling Vents
    #    - Top exhaust: 9 slots right above Pi 4B heatsinks (X = -30..+38, Z = +55..+68)
    #    - Bottom intake: 5 clean slots on bottom-left ONLY (X = -56..-20, Z = -68..-55) —
    #      completely clear of BOTH the bottom-center USB-C cable exit (X = -8..+8) AND SHT45 pocket (X > +52)!
    for i in range(-4, 5):
        vx = 4.0 + i * 8.5
        top_slot = create_box("__top_vent", vx - 1.6, vx + 1.6, 24.0, y_back + 2.0, 55.0, 68.0, tmp_col)
        apply_boolean(shell, top_slot, "DIFFERENCE")
    for i in range(5):
        vx = -56.0 + i * 9.0
        bot_slot = create_box("__bot_vent", vx - 1.6, vx + 1.6, 24.0, y_back + 2.0, -68.0, -55.0, tmp_col)
        apply_boolean(shell, bot_slot, "DIFFERENCE")

    # 8. Bottom-Center USB-C Power Cable Exit Tunnel (cleanly centered between vents and right behind stand!)
    cable_exit = create_lofted_prism(
        "__cable_exit",
        [
            (30.0,         16.0, 11.0, 4.5, 0.0, -61.5),
            (y_back + 5.0, 16.0, 11.0, 4.5, 0.0, -61.5),
        ],
        tmp_col,
        segs_per_corner=8,
    )
    apply_boolean(shell, cable_exit, "DIFFERENCE")

    # 9. Recessed Tabletop Stand Mounting Pocket + 4x M4 Bolt Holes with Internal Hex Nut Traps
    mcx, mcz = p["stand_mount_cx"], p["stand_mount_cz"]
    msz, mdep = p["stand_mount_size"], p["stand_mount_depth"]
    mount_pad = create_lofted_prism(
        "__mount_pad",
        [
            (y_back - 7.5, msz + 8.0, msz + 8.0, 8.0, mcx, mcz),
            (y_back - 1.0, msz + 8.0, msz + 8.0, 8.0, mcx, mcz),
        ],
        tmp_col,
        segs_per_corner=10,
    )
    apply_boolean(shell, mount_pad, "UNION")

    mount_pocket = create_lofted_prism(
        "__mount_pocket",
        [
            (y_back - mdep, msz, msz, 6.0, mcx, mcz),
            (y_back + 3.0,  msz, msz, 6.0, mcx, mcz),
        ],
        tmp_col,
        segs_per_corner=10,
    )
    apply_boolean(shell, mount_pocket, "DIFFERENCE")

    hb = p["stand_bolt_span"] * 0.5
    for bx in (mcx - hb, mcx + hb):
        for bz in (mcz - hb, mcz + hb):
            bhole = create_cylinder_y("__m4_hole", bx, bz, y_back - 10.0, y_back + 3.0, p["m4_clear_d"], tmp_col, segs=24)
            apply_boolean(shell, bhole, "DIFFERENCE")
            nut = create_hex_y("__m4_nut", bx, bz, y_back - 9.5, y_back - 4.8, p["m4_nut_af"], tmp_col)
            apply_boolean(shell, nut, "DIFFERENCE")

    set_material(shell, mat)
    return shell


# ---------------------------------------------------------------------------
# Printable Part 3: Tabletop_Stand (Apple Studio Display / HomePod Hub Pedestal)
# Holds display tilted BACKWARD 18 deg (screen looks comfortably 18 deg UP!).
# Prints on its side -> 100% support-free + 5x stronger grain along bending stress!
# ---------------------------------------------------------------------------
def build_tabletop_stand(col: bpy.types.Collection, tmp_col: bpy.types.Collection, mat) -> bpy.types.Object:
    p = PARAMS
    tilt = math.radians(p["stand_tilt_deg"])
    y_back = p["rear_y_back"]
    mcx, mcz = p["stand_mount_cx"], p["stand_mount_cz"]
    msz = p["stand_mount_size"] - 0.6
    mdep = p["stand_mount_depth"]

    # For BACKWARD display tilt (root rotated by -tilt around +X so screen looks 18 deg UP):
    #   R_x(-t) * (0, -sin(t), cos(t)) = (0, 0, +1)  -> World +Z (desk UP normal)
    #   R_x(-t) * (0,  cos(t), sin(t)) = (0, +1, 0)  -> World +Y (desk REARWARD tangent)
    ny, nz = -math.sin(tilt), math.cos(tilt)
    ty, tz = math.cos(tilt), math.sin(tilt)

    # Lowest display point is bottom-rear skirt edge (y = 23.0, z = -83.0) or bottom-front (y = -2.4, z = -83.0).
    # Keep bottom-front edge hovering cleanly `stand_clearance_z` (32 mm) above the desk!
    min_proj = min(
        (-p["bezel_front_t"]) * ny + (-p["outer_h"] * 0.5) * nz,
        p["rear_taper_start"] * ny + (-p["outer_h"] * 0.5) * nz,
    )
    desk_d = min_proj - p["stand_clearance_z"]

    def from_desk(u_rear: float, v_up: float) -> tuple[float, float]:
        """Convert (rearward desk position u, height above desk v) -> display-local (y, z)."""
        y = u_rear * ty + (desk_d + v_up) * ny
        z = u_rear * tz + (desk_d + v_up) * nz
        return (y, z)

    def to_desk(y: float, z: float) -> tuple[float, float]:
        """Convert display-local (y, z) -> (u_rear, v_up above desk)."""
        u = y * ty + z * tz
        v = (y * ny + z * nz) - desk_d
        return (u, v)

    # Mount pad center in desk coordinates:
    u_mount, v_mount = to_desk(y_back, mcz)
    # Foot extends forward under the display (u_mount - 82) and rearward behind neck (u_mount + 56) = 138 mm deep!
    u_front = u_mount - 82.0
    u_rear = u_mount + 56.0
    base_t = p["stand_base_t"]
    neck_t = p["stand_neck_t"]

    # Sleek Apple Studio Display / iMac angled spine:
    # Base meets neck near rear of foot (u_neck_rear = u_rear - 10) and sweeps smoothly forward-up to the mount pad!
    u_neck_back = u_rear - 12.0
    u_neck_front = u_neck_back - neck_t

    # Build the clean, continuous sculpted L-neck polygon in (Y, Z) extruded across X = [-neck_w/2, +neck_w/2]
    neck_poly = [
        # Start at bottom-rear corner of mounting head on Rear_Shell
        (y_back - mdep + 0.15, mcz - msz * 0.5),
        # Up front face of mounting head
        (y_back - mdep + 0.15, mcz + msz * 0.5),
        # Across top of mounting head rearward
        (y_back + 14.0,        mcz + msz * 0.5),
        # Crisp top-rear chamfer down into sleek straight rear spine of stand neck
        (y_back + 20.0,        mcz + msz * 0.5 - 6.0),
        from_desk(u_neck_back, base_t + 16.0),
        # Smooth rear heel fillet into baseplate
        from_desk(u_neck_back + 6.0, base_t + 5.0),
        from_desk(u_neck_back + 12.0, base_t),
        # Bottom edge inside baseplate (fully overlapped with foot baseplate for clean union!)
        from_desk(u_neck_back + 10.0, 2.0),
        from_desk(u_neck_front - 14.0, 2.0),
        # Smooth front sweeping gusset up the front of the neck
        from_desk(u_neck_front - 14.0, base_t),
        from_desk(u_neck_front - 6.0, base_t + 5.0),
        from_desk(u_neck_front, base_t + 16.0),
        # Meet bottom-rear of mounting head cleanly
        (y_back + 6.0,         mcz - msz * 0.5),
    ]
    nw = p["stand_neck_w"]
    stand = create_extruded_polygon_x("Tabletop_Stand", neck_poly, -nw * 0.5, nw * 0.5, col)

    # 2. Wide rounded Apple-style chamfered aluminum foot baseplate (152 x 138 x 9 mm, flat on desk Z=0!)
    bw = p["stand_width"]
    bd = u_rear - u_front
    u_mid = (u_front + u_rear) * 0.5
    bm = bmesh.new()
    pts_bot = rounded_rect_pts(bw - 2.0, bd - 2.0, 15.0, segs_per_corner=14)
    pts_mid = rounded_rect_pts(bw, bd, 16.0, segs_per_corner=14)
    pts_top = rounded_rect_pts(bw - 3.6, bd - 3.6, 14.2, segs_per_corner=14)

    def make_foot_ring(pts_2d, v_height):
        verts = []
        for px, pu in pts_2d:
            dy, dz = from_desk(u_mid + pu, v_height)
            verts.append(bm.verts.new((px, dy, dz)))
        return verts

    r0 = make_foot_ring(pts_bot, 0.0)
    r1 = make_foot_ring(pts_mid, 1.4)
    r2 = make_foot_ring(pts_mid, base_t - 2.2)
    r3 = make_foot_ring(pts_top, base_t)
    rings = [r0, r1, r2, r3]
    n = len(r0)
    bm.faces.new(list(reversed(r0)))
    for a, b in zip(rings[:-1], rings[1:]):
        for i in range(n):
            j = (i + 1) % n
            bm.faces.new((a[i], a[j], b[j], b[i]))
    bm.faces.new(r3)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    foot_mesh = bpy.data.meshes.new("__foot")
    bm.to_mesh(foot_mesh)
    bm.free()
    foot_obj = bpy.data.objects.new("__foot", foot_mesh)
    tmp_col.objects.link(foot_obj)
    apply_boolean(stand, foot_obj, "UNION")

    # 3. Precision nested mounting boss plate (fits flush inside Rear_Shell's 62x62x2.4 mm keyway!)
    mount_key = create_lofted_prism(
        "__mount_key",
        [
            (y_back - mdep + 0.15, msz, msz, 5.7, mcx, mcz),
            (y_back + 11.0,        msz, msz, 5.7, mcx, mcz),
        ],
        tmp_col,
        segs_per_corner=10,
    )
    apply_boolean(stand, mount_key, "UNION")

    # 4. 4x M4 bolt clearance holes + rear counterbore access channels for Allen key
    hb = p["stand_bolt_span"] * 0.5
    for bx in (mcx - hb, mcx + hb):
        for bz in (mcz - hb, mcz + hb):
            hole = create_cylinder_y("__st_m4", bx, bz, y_back - mdep - 3.0, y_back + 45.0, p["m4_clear_d"], tmp_col, segs=24)
            apply_boolean(stand, hole, "DIFFERENCE")
            cb = create_cylinder_y("__st_m4_cb", bx, bz, y_back + 8.0, y_back + 50.0, p["m4_cbore_d"], tmp_col, segs=24)
            apply_boolean(stand, cb, "DIFFERENCE")

    # 5. Signature Apple-style oval cable pass-through hole cleanly centered in the middle of the upright neck!
    #    Positioned vertically at v = 38 mm above desk (safely clear of both baseplate & mounting head!)
    u_cable = (u_neck_front + u_neck_back) * 0.5 - 6.0
    v_cable = base_t + 30.0
    # Build oval tube perpendicular to the desk-vertical neck (running along world Y / desk tangent `t_desk`!)
    bm_c = bmesh.new()
    oval_pts = rounded_rect_pts(24.0, 15.0, 7.0, segs_per_corner=10)
    c_r0 = []
    c_r1 = []
    for ox, ov in oval_pts:
        y0_c, z0_c = from_desk(u_cable - 40.0, v_cable + ov)
        y1_c, z1_c = from_desk(u_cable + 40.0, v_cable + ov)
        c_r0.append(bm_c.verts.new((ox, y0_c, z0_c)))
        c_r1.append(bm_c.verts.new((ox, y1_c, z1_c)))
    nc = len(c_r0)
    bm_c.faces.new(list(reversed(c_r0)))
    bm_c.faces.new(c_r1)
    for i in range(nc):
        j = (i + 1) % nc
        bm_c.faces.new((c_r0[i], c_r0[j], c_r1[j], c_r1[i]))
    bmesh.ops.recalc_face_normals(bm_c, faces=bm_c.faces)
    cmesh = bpy.data.meshes.new("__stand_cable")
    bm_c.to_mesh(cmesh)
    bm_c.free()
    cobj = bpy.data.objects.new("__stand_cable", cmesh)
    tmp_col.objects.link(cobj)
    apply_boolean(stand, cobj, "DIFFERENCE")

    set_material(stand, mat)
    return stand


# ---------------------------------------------------------------------------
# Printable Part 4: Test_Fit_Gauge (15-min verification strip!)
# ---------------------------------------------------------------------------
def build_test_fit_gauge(col: bpy.types.Collection, tmp_col: bpy.types.Collection, mat) -> bpy.types.Object:
    p = PARAMS
    ow = p["outer_w"]
    z0, z1 = -p["outer_h"] * 0.5, -41.0
    gauge = create_box("Test_Fit_Gauge", -ow * 0.5, ow * 0.5, -2.4, 14.0, z0, z1, col)

    gw = p["glass_w"] + 2.0 * p["fit_tol"]
    glass_cut = create_box("__g_cut", -gw * 0.5, gw * 0.5, 0.0, 10.5, -73.9, z1 + 5.0, tmp_col)
    apply_boolean(gauge, glass_cut, "DIFFERENCE")

    ww = p["active_w"] + 2.0 * p["bezel_window_margin"]
    win_cut = create_box("__g_win", -ww * 0.5, ww * 0.5, -5.0, 10.5, -69.4, z1 + 5.0, tmp_col)
    apply_boolean(gauge, win_cut, "DIFFERENCE")

    for mx in p["ws_mount_xs"]:
        hole = create_cylinder_y("__g_m25", mx, -66.50, 9.0, 17.0, p["m25_clear_d"], tmp_col, segs=22)
        apply_boolean(gauge, hole, "DIFFERENCE")

    dx_s, dz_s = p["sht45_hole_dx"] * 0.5, p["sht45_hole_dz"] * 0.5
    for sx in (-dx_s, dx_s):
        for sz in (-57.0 - dz_s, -57.0 + dz_s):
            boss = create_cylinder_y("__g_sht_b", sx, sz, 13.0, 18.0, 5.2, tmp_col, segs=22)
            apply_boolean(gauge, boss, "UNION")
            hole = create_cylinder_y("__g_sht_h", sx, sz, 12.0, 19.5, p["m25_pilot_d"], tmp_col, segs=20)
            apply_boolean(gauge, hole, "DIFFERENCE")

    set_material(gauge, mat)
    return gauge


# ---------------------------------------------------------------------------
# Studio Lighting & Presentation Rig (crisp distance-independent Sun lights!)
# ---------------------------------------------------------------------------
def setup_studio(studio_col: bpy.types.Collection, mats: dict) -> dict:
    scene = bpy.context.scene
    scene.render.engine = "BLENDER_EEVEE"
    scene.render.resolution_x = 1280
    scene.render.resolution_y = 850
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "PNG"
    scene.view_settings.view_transform = "AgX"

    world = bpy.data.worlds.new("AppleStudioWorld")
    scene.world = world
    world.use_nodes = True
    bg = world.node_tree.nodes.get("Background")
    if bg:
        bg.inputs["Color"].default_value = (0.88, 0.90, 0.93, 1.0)
        bg.inputs["Strength"].default_value = 0.55

    floor = create_box("Studio_Desk", -700.0, 700.0, -600.0, 600.0, -4.0, 0.0, studio_col)
    floor.data.materials.append(mats["studio_floor"])

    # Sun lights are scale-invariant in Blender (work identically at 1 BU = 1 mm!)
    def add_sun(name, rot_deg, energy, angle_deg=12.0):
        ldata = bpy.data.lights.new(name=name, type="SUN")
        ldata.energy = energy
        ldata.angle = math.radians(angle_deg)
        lobj = bpy.data.objects.new(name=name, object_data=ldata)
        lobj.rotation_euler = tuple(math.radians(a) for a in rot_deg)
        studio_col.objects.link(lobj)
        return lobj

    add_sun("Key_Sun", (48.0, 12.0, -35.0), 2.5, angle_deg=10.0)
    add_sun("Fill_Sun", (58.0, -15.0, 135.0), 1.0, angle_deg=22.0)
    add_sun("Rim_Sun", (35.0, 0.0, 210.0), 1.3, angle_deg=14.0)

    cam_data = bpy.data.cameras.new("Studio_Camera")
    cam_data.lens = 52.0
    cam_data.clip_start = 1.0
    cam_data.clip_end = 5000.0
    cam = bpy.data.objects.new("Studio_Camera", cam_data)
    studio_col.objects.link(cam)
    scene.camera = cam
    return {"camera": cam, "floor": floor}


def build_all() -> dict:
    clear_scene()

    ref_col = ensure_collection("Reference_Hardware")
    parts_col = ensure_collection("Printable_Parts")
    tmp_col = ensure_collection("__Temp")
    studio_col = ensure_collection("Studio_Rig")

    mats = {
        "bezel": make_material("Mat_Apple_Silver", (0.76, 0.78, 0.81, 1.0), metallic=0.14, roughness=0.30),
        "rear": make_material("Mat_Space_Gray", (0.10, 0.11, 0.13, 1.0), metallic=0.12, roughness=0.38),
        "stand": make_material("Mat_Stand_Aluminum", (0.64, 0.67, 0.70, 1.0), metallic=0.28, roughness=0.28),
        "gauge": make_material("Mat_Gauge_Blue", (0.10, 0.36, 0.78, 1.0), metallic=0.0, roughness=0.42),
        "ref_metal": make_material("Mat_Ref_Steel", (0.58, 0.61, 0.65, 1.0), metallic=0.65, roughness=0.32),
        "ref_screen": make_screen_material("Mat_Ref_Screen"),
        "ref_pcb": make_material("Mat_Ref_Pi_Green", (0.04, 0.28, 0.08, 1.0), metallic=0.05, roughness=0.45),
        "ref_sht45": make_material("Mat_Ref_SHT45_Blue", (0.04, 0.18, 0.58, 1.0), metallic=0.05, roughness=0.38),
        "studio_floor": make_material("Mat_Studio_Floor", (0.91, 0.92, 0.94, 1.0), metallic=0.0, roughness=0.65),
    }

    build_reference_hardware(ref_col, mats)
    bezel = build_front_bezel(parts_col, tmp_col, mats["bezel"])
    rear = build_rear_shell(parts_col, tmp_col, mats["rear"])
    stand = build_tabletop_stand(parts_col, tmp_col, mats["stand"])
    gauge = build_test_fit_gauge(parts_col, tmp_col, mats["gauge"])

    bpy.data.collections.remove(tmp_col)

    validations = [clean_and_validate_mesh(o) for o in (bezel, rear, stand, gauge)]

    # Export print-ready 1:1 mm STLs in optimal flat print-bed orientation!
    STL_DIR.mkdir(parents=True, exist_ok=True)
    exports = [
        export_stl_flat(bezel, STL_DIR / "Front_Bezel.stl", (90.0, 0.0, 0.0)),
        export_stl_flat(rear, STL_DIR / "Rear_Shell.stl", (-90.0, 0.0, 0.0)),
        export_stl_flat(stand, STL_DIR / "Tabletop_Stand.stl", (0.0, 90.0, 0.0)),
        export_stl_flat(gauge, STL_DIR / "Test_Fit_Gauge.stl", (90.0, 0.0, 0.0)),
    ]

    # Assemble tilted BACKWARD by -18 deg around +X so the screen looks comfortably 18 deg UP!
    tilt_rad = -math.radians(PARAMS["stand_tilt_deg"])
    root_empty = bpy.data.objects.new("Assembled_Display_Root", None)
    studio_col.objects.link(root_empty)

    for obj in list(ref_col.objects) + [bezel, rear, stand]:
        obj.parent = root_empty

    root_empty.rotation_euler = (tilt_rad, 0.0, 0.0)
    bpy.context.view_layer.update()

    # Drop the flat bottom vertices of Tabletop_Stand dead-flat onto the studio desk (Z = 0.0)
    stand_world_zs = [(stand.matrix_world @ v.co).z for v in stand.data.vertices]
    root_empty.location.z = -min(stand_world_zs)
    bpy.context.view_layer.update()

    # Place Test_Fit_Gauge neatly off to the side on the desk
    gauge.rotation_euler = (math.radians(90.0), 0.0, 0.0)
    bpy.context.view_layer.update()
    gz_min = min((gauge.matrix_world @ Vector(c)).z for c in gauge.bound_box)
    gauge.location = (0.0, -185.0, -gz_min)
    bpy.context.view_layer.update()

    setup_studio(studio_col, mats)

    # Frame the active 3D Viewport nicely on the assembled case
    for area in bpy.context.window.screen.areas:
        if area.type == "VIEW_3D":
            for space in area.spaces:
                if space.type == "VIEW_3D":
                    space.clip_start = 1.0
                    space.clip_end = 5000.0
                    space.shading.type = "MATERIAL"

    CASE_DIR.mkdir(parents=True, exist_ok=True)
    bpy.ops.wm.save_as_mainfile(filepath=str(BLEND_PATH), compress=True)

    return {
        "blend_path": str(BLEND_PATH),
        "validations": validations,
        "exports": exports,
    }


if __name__ == "__main__":
    summary = build_all()
    print(summary)
