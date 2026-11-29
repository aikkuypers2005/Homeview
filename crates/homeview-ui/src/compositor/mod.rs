//! Pictures on the graphics chip.
//!
//! iOS runs its transitions on snapshots: it photographs a panel once and then moves, scales,
//! fades and blurs that picture. This module does the same on top of the toolkit. A widget
//! asks for three kinds of work while it draws:
//!
//! - [`capture`]: copy part of the frame drawn so far into a picture;
//! - [`blur`]: make a blurred, eighth-size copy of a picture;
//! - [`composite`]: draw a picture back onto the frame;
//! - [`Pictures`]: draw several pictures and soft shadows onto the frame in one pass.
//!
//! Reading the frame needs the patched renderer in `vendor/iced_wgpu` and a graphics driver
//! that allows it. [`available`] says whether it works here; callers must have a fallback.

pub mod material;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use bytemuck::{Pod, Zeroable};
use iced::widget::shader::{wgpu, Primitive, Storage, Viewport};
use iced::{Color, Rectangle, Renderer, Vector};
use iced_wgpu::frame::FrameSource;
use iced_wgpu::primitive::Renderer as _;

/// How many times a picture is halved before it is blurred. Three halvings spread a nine-tap
/// blur over about 70 pixels, close to the heavy blur behind iOS cards.
const BLUR_HALVINGS: u32 = 3;
/// Pictures and settings nobody has used for this long are thrown away.
const UNUSED_AFTER: Duration = Duration::from_secs(8);
/// How many full-screen spare pictures are kept (~18 MB for two 1920×1200 targets).
const MOST_LARGE_SPARE: usize = 2;
/// How many medium card-sized spare pictures are kept (~10 MB across four distinct card sizes,
/// so sheets, doorbell, Sonos and light-detail cards stay warm across visits without evicting
/// the full-screen pool).
const MOST_MEDIUM_SPARE: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpareBucket {
    /// Full-screen and near-full-screen snapshots (at least 1 Mpx, ~9 MB at 1920×1200).
    Large,
    /// Card-sized snapshots (200 Kpx to 1 Mpx, ~0.8–4 MB).
    Medium,
}

impl SpareBucket {
    fn cap(self) -> usize {
        match self {
            SpareBucket::Large => MOST_LARGE_SPARE,
            SpareBucket::Medium => MOST_MEDIUM_SPARE,
        }
    }
}

/// Classifies a picture of `size` for spare-pool reuse. Tiny helper pictures (blur steps,
/// quarter-size glow, 1×1 blank) return `None` and are dropped rather than pooled.
fn spare_bucket(size: (u32, u32)) -> Option<SpareBucket> {
    let pixels = u64::from(size.0) * u64::from(size.1);
    if pixels >= 1_000_000 {
        Some(SpareBucket::Large)
    } else if pixels >= 200_000 {
        Some(SpareBucket::Medium)
    } else {
        None
    }
}

/// Slots whose transition has ended and whose chip memory can return to the spare pool on the
/// next frame preparation rather than waiting `UNUSED_AFTER` (8 s) for the cleanup sweep.
fn released_slots() -> &'static Mutex<Vec<u64>> {
    static RELEASED: OnceLock<Mutex<Vec<u64>>> = OnceLock::new();
    RELEASED.get_or_init(|| Mutex::new(Vec::new()))
}

/// Returns `slot`'s picture to the spare pool on the next frame preparation so the next
/// transition can reuse its GPU memory without a fresh allocation.
pub fn release(slot: Slot) {
    if let Ok(mut queue) = released_slots().lock() {
        queue.push(slot.0);
    }
}

/// True when the frame can be read, so snapshots, fades and blur work.
pub fn available() -> bool {
    iced_wgpu::frame::window_frames_readable()
}

/// Names one picture. Reusing a name replaces the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Slot(pub u64);

/// How a picture is drawn by [`composite`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// The part of the picture to draw, as fractions of its size: left, top, right, bottom.
    pub crop: [f32; 4],
    pub opacity: f32,
    /// Corner radius of the drawn rectangle in logical pixels.
    pub corner_radius: f32,
    /// A colour laid over the picture, and how strongly (0 to 1).
    pub wash: Color,
    pub wash_amount: f32,
    /// 1 leaves colours alone; more makes them richer, as Apple's materials do.
    pub saturation: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            crop: [0.0, 0.0, 1.0, 1.0],
            opacity: 1.0,
            corner_radius: 0.0,
            wash: Color::BLACK,
            wash_amount: 0.0,
            saturation: 1.0,
        }
    }
}

/// Copies `region` of the frame drawn so far into `slot`. `done`, when given, is set once
/// the copy has really been made.
pub fn capture(
    renderer: &mut Renderer,
    region: Rectangle,
    slot: Slot,
    done: Option<&Arc<AtomicBool>>,
) {
    renderer.draw_primitive(
        region,
        Op::Capture {
            slot,
            done: done.cloned(),
        },
    );
}

/// Blurs the picture in `from` into `to`. `window` is the whole window.
pub fn blur(renderer: &mut Renderer, window: Rectangle, from: Slot, to: Slot) {
    renderer.draw_primitive(window, Op::Blur { from, to });
}

/// Draws the picture in `slot` into `dest`. `key` must differ between two drawings of the
/// same picture in one frame.
pub fn composite(renderer: &mut Renderer, dest: Rectangle, slot: Slot, key: u64, look: Look) {
    if dest.width <= 0.0 || dest.height <= 0.0 || look.opacity <= 0.0 {
        return;
    }
    renderer.draw_primitive(dest, Op::Composite { slot, key, look });
}

/// Measuring-only switch (`HOMEVIEW_COMPOSITOR_SKIP=back|dim|shadow|front|stretch|all`), read
/// once at startup so normal runs pay nothing. Leaves out one kind of draw at a time to measure
/// its chip time on the Pi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Skip {
    None,
    Back,
    Dim,
    Shadow,
    Front,
    Stretch,
    All,
}

fn parse_skip(value: Option<&str>) -> Skip {
    match value.map(str::trim) {
        Some(v) if v.eq_ignore_ascii_case("back") => Skip::Back,
        Some(v) if v.eq_ignore_ascii_case("dim") => Skip::Dim,
        Some(v) if v.eq_ignore_ascii_case("shadow") => Skip::Shadow,
        Some(v) if v.eq_ignore_ascii_case("front") => Skip::Front,
        Some(v) if v.eq_ignore_ascii_case("stretch") => Skip::Stretch,
        Some(v) if v.eq_ignore_ascii_case("all") => Skip::All,
        _ => Skip::None,
    }
}

fn skip() -> Skip {
    static SKIP: OnceLock<Skip> = OnceLock::new();
    *SKIP.get_or_init(|| parse_skip(std::env::var("HOMEVIEW_COMPOSITOR_SKIP").ok().as_deref()))
}

/// What part of a moving layer a picture in [`Pictures`] draws. Used only by
/// `HOMEVIEW_COMPOSITOR_SKIP` when attributing draw time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Back,
    Dim,
    Front,
}

/// One picture or shadow in a [`Pictures`] list.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Draw {
    Picture {
        dest: Rectangle,
        slot: Slot,
        look: Look,
        role: Role,
    },
    Shadow {
        rect: Rectangle,
        corner_radius: f32,
        spread: f32,
        opacity: f32,
    },
}

impl Draw {
    /// The area the draw covers, which is also what it is clipped to.
    fn bounds(&self) -> Rectangle {
        match *self {
            Draw::Picture { dest, .. } => dest,
            Draw::Shadow { rect, spread, .. } => rect.expand(spread),
        }
    }

    /// The picture the draw samples.
    fn source(&self) -> u64 {
        match *self {
            Draw::Picture { slot, .. } => slot.0,
            Draw::Shadow { .. } => BLANK,
        }
    }

    fn skipped(&self, skip: Skip) -> bool {
        match (self, skip) {
            (_, Skip::None) => false,
            (_, Skip::All) => true,
            (
                Draw::Picture {
                    role: Role::Back, ..
                },
                Skip::Back,
            ) => true,
            (
                Draw::Picture {
                    role: Role::Dim, ..
                },
                Skip::Dim,
            ) => true,
            (
                Draw::Picture {
                    role: Role::Front, ..
                },
                Skip::Front,
            ) => true,
            (Draw::Shadow { .. }, Skip::Shadow) => true,
            _ => false,
        }
    }
}

/// Several pictures and soft shadows drawn onto the frame in a single render pass.
///
/// Each [`composite`] call costs a render pass of its own, and on a tile-based chip (the
/// Raspberry Pi's) every pass reads and writes the whole frame however small the rectangle
/// drawn in it. A moving card is four drawings a frame. Collected here, they are the same
/// draws in the same order, with the same settings and clipping, in one pass, and their
/// settings reach the chip in one upload (each upload is a job of its own on that chip too).
#[derive(Debug)]
pub struct Pictures {
    key: u64,
    draws: Vec<Draw>,
}

impl Pictures {
    /// `key` names the list; it must differ between two lists drawn in one frame.
    pub fn new(key: u64) -> Self {
        Self {
            key,
            draws: Vec::new(),
        }
    }

    /// Adds what [`composite`] would draw.
    pub fn composite(&mut self, dest: Rectangle, slot: Slot, look: Look, role: Role) {
        if dest.width <= 0.0 || dest.height <= 0.0 || look.opacity <= 0.0 {
            return;
        }
        self.draws.push(Draw::Picture {
            dest,
            slot,
            look,
            role,
        });
    }

    /// Adds a soft shadow around the rounded rectangle `rect`.
    pub fn shadow(&mut self, rect: Rectangle, corner_radius: f32, spread: f32, opacity: f32) {
        if opacity <= 0.0 || spread <= 0.0 {
            return;
        }
        self.draws.push(Draw::Shadow {
            rect,
            corner_radius,
            spread,
            opacity,
        });
    }

    /// Draws everything collected, in order. `area` must be the bounds of the layer being
    /// drawn into (the whole window for the stage), so each draw is clipped exactly as it
    /// would have been on its own.
    pub fn draw(self, renderer: &mut Renderer, area: Rectangle) {
        if self.draws.is_empty() {
            return;
        }
        renderer.draw_primitive(
            area,
            Op::Pictures {
                key: self.key,
                area,
                draws: self.draws,
            },
        );
    }
}

#[derive(Debug)]
enum Op {
    Pictures {
        key: u64,
        area: Rectangle,
        draws: Vec<Draw>,
    },
    Capture {
        slot: Slot,
        done: Option<Arc<AtomicBool>>,
    },
    Blur {
        from: Slot,
        to: Slot,
    },
    Composite {
        slot: Slot,
        key: u64,
        look: Look,
    },
}

/// The block of numbers handed to `compositor.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Params {
    dest: [f32; 4],
    src: [f32; 4],
    shape: [f32; 4],
    wash: [f32; 4],
    extra: [f32; 4],
}

const WHOLE_TARGET: [f32; 4] = [-1.0, 1.0, 1.0, -1.0];
const WHOLE_PICTURE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
/// A corner radius below zero tells `fs_copy_graded` not to mask at all.
const UNMASKED: f32 = -1.0;

impl Params {
    /// A plain copy of `src` (in texture coordinates) over the whole target.
    fn copy(src: [f32; 4]) -> Self {
        Self {
            dest: WHOLE_TARGET,
            src,
            shape: [1.0, 1.0, UNMASKED, 1.0],
            wash: [0.0; 4],
            extra: [0.0, 1.0, 0.0, 0.0],
        }
    }

    /// One pass of the blur over the whole target, stepping by `step` texture coordinates.
    fn blur(step: [f32; 2]) -> Self {
        Self {
            extra: [0.0, 1.0, step[0], step[1]],
            ..Self::copy(WHOLE_PICTURE)
        }
    }
}

/// Distance between two draws' settings in one buffer, for a device that only allows offsets
/// that are a multiple of `alignment`.
fn list_stride(alignment: usize) -> usize {
    let alignment = alignment.max(1);
    std::mem::size_of::<Params>().div_ceil(alignment) * alignment
}

/// The settings of a list's draws laid out one per `stride` bytes, as the shader reads them.
fn pack(params: &[Params], stride: usize) -> Vec<u8> {
    let mut bytes = vec![0_u8; params.len() * stride];
    for (slot, params) in bytes.chunks_exact_mut(stride).zip(params) {
        slot[..std::mem::size_of::<Params>()].copy_from_slice(bytemuck::bytes_of(params));
    }
    bytes
}

/// `rect` in logical pixels, in physical pixels.
fn to_physical(rect: Rectangle, scale: f32) -> Rectangle {
    Rectangle {
        x: rect.x * scale,
        y: rect.y * scale,
        width: rect.width * scale,
        height: rect.height * scale,
    }
}

/// The numbers for drawing a picture into `physical` (physical pixels) with `look`.
fn composite_params(
    physical: Rectangle,
    frame_size: (u32, u32),
    look: &Look,
    scale: f32,
) -> Params {
    Params {
        dest: to_clip(physical, frame_size),
        src: look.crop,
        shape: [
            physical.width,
            physical.height,
            look.corner_radius.max(0.0) * scale,
            look.opacity.clamp(0.0, 1.0),
        ],
        wash: [
            look.wash.r,
            look.wash.g,
            look.wash.b,
            look.wash_amount.clamp(0.0, 1.0),
        ],
        extra: [0.0, look.saturation, 0.0, 0.0],
    }
}

/// The numbers for a soft shadow filling `physical`, which already includes the spread.
fn shadow_params(
    physical: Rectangle,
    frame_size: (u32, u32),
    corner_radius: f32,
    spread: f32,
    opacity: f32,
    scale: f32,
) -> Params {
    Params {
        dest: to_clip(physical, frame_size),
        src: WHOLE_PICTURE,
        shape: [
            physical.width,
            physical.height,
            corner_radius * scale,
            opacity.clamp(0.0, 1.0),
        ],
        // The shader reads the spread from the fourth number.
        wash: [0.0, 0.0, 0.0, spread * scale],
        extra: [0.0, 1.0, 0.0, 0.0],
    }
}

/// True when `physical` covers every pixel inside `scissor`, so an unrounded box distance
/// is at least 0.5 pixels inside on every rasterised pixel (coverage is identically 1.0).
fn covers_scissor(physical: Rectangle, scissor: Rectangle<u32>) -> bool {
    physical.x <= scissor.x as f32
        && physical.y <= scissor.y as f32
        && physical.x + physical.width >= (scissor.x + scissor.width) as f32
        && physical.y + physical.height >= (scissor.y + scissor.height) as f32
}

/// Which fragment entry point a picture copy needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CopyKind {
    /// Plain opaque copy with no mask, wash or saturation change (`fs_copy_opaque`).
    Opaque,
    /// Unmasked copy with a colour wash or opacity below 1 (`fs_copy_wash`).
    Wash,
    /// Copy with rounded corners (or fractional-edge AA) and opacity (`fs_copy_rounded`).
    Rounded,
    /// Full path with saturation adjustment and/or both wash and mask (`fs_copy_graded`).
    Graded,
}

fn choose_copy_kind(look: &Look, physical: Rectangle, scissor: Rectangle<u32>) -> CopyKind {
    let unmasked = look.corner_radius <= 0.0 && covers_scissor(physical, scissor);
    if look.saturation != 1.0 {
        CopyKind::Graded
    } else if unmasked {
        if look.wash_amount <= 0.0 && look.opacity >= 1.0 {
            CopyKind::Opaque
        } else {
            CopyKind::Wash
        }
    } else if look.wash_amount <= 0.0 {
        CopyKind::Rounded
    } else {
        CopyKind::Graded
    }
}

/// True when `physical` maps the whole picture onto `picture_size` at exact integer pixel
/// positions, so every pixel samples a texel centre and nearest filtering gives the same
/// colour as linear filtering with one texture fetch instead of four.
fn is_one_to_one(physical: Rectangle, crop: [f32; 4], picture_size: (u32, u32)) -> bool {
    crop == WHOLE_PICTURE
        && physical.x.fract() == 0.0
        && physical.y.fract() == 0.0
        && physical.width == picture_size.0 as f32
        && physical.height == picture_size.1 as f32
}

/// Which pipeline a picture draw uses: opaque unmasked draws disable blending completely so
/// the tile chip writes straight to the tile buffer without reading the destination first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CopyPipeline {
    ReplaceOpaque,
    ReplaceWash,
    BlendWash,
    BlendRounded,
    BlendGraded,
}

fn choose_copy_pipeline(look: &Look, physical: Rectangle, scissor: Rectangle<u32>) -> CopyPipeline {
    match choose_copy_kind(look, physical, scissor) {
        CopyKind::Opaque => CopyPipeline::ReplaceOpaque,
        CopyKind::Wash if look.opacity >= 1.0 => CopyPipeline::ReplaceWash,
        CopyKind::Wash => CopyPipeline::BlendWash,
        CopyKind::Rounded => CopyPipeline::BlendRounded,
        CopyKind::Graded => CopyPipeline::BlendGraded,
    }
}

/// Where a draw covering `physical` may touch a frame whose drawable part is `clip`: what
/// the toolkit would have given that draw as its own clip. `None` when nothing is left.
fn clip_within(physical: Rectangle, clip: &Rectangle<u32>) -> Option<Rectangle<u32>> {
    physical
        .intersection(&Rectangle::<f32>::from(*clip))
        .and_then(Rectangle::snap)
}

/// Minimum interior area (in physical pixels) before splitting a rounded picture into an
/// unmasked interior cross plus a corner/edge rim, or punching it out of layers behind it.
/// Below this (~128×128, e.g. a small button at the start of an open) one draw is cheaper.
const MIN_SPLIT_PIXELS: u64 = 16_384;

fn clamp_edge(value: f32, lo: u32, hi: u32) -> u32 {
    if value <= lo as f32 {
        lo
    } else if value >= hi as f32 {
        hi
    } else {
        value as u32
    }
}

fn rect_from_edges(x0: u32, y0: u32, x1: u32, y1: u32) -> Option<Rectangle<u32>> {
    (x1 > x0 && y1 > y0).then(|| Rectangle {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    })
}

fn rect_pixels(rect: Rectangle<u32>) -> u64 {
    u64::from(rect.width) * u64::from(rect.height)
}

/// Exact integer scissor partition of `scissor` for a rounded rectangle `physical` with
/// physical corner radius `radius_px`.
///
/// Inside `interior` (up to three disjoint rectangles forming a cross), `rounded_distance` in
/// `compositor.wgsl` is guaranteed `<= -1.5`, so coverage is identically `1.0` and the draw
/// can use the unmasked opaque/wash pipeline with no corner math. `rim` holds the remaining
/// edges and corners so `interior ∪ rim == scissor` with no overlap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RoundedSplit {
    interior: [Option<Rectangle<u32>>; 3],
    rim: [Option<Rectangle<u32>>; 8],
}

impl RoundedSplit {
    fn interior_pixels(&self) -> u64 {
        self.interior
            .iter()
            .flatten()
            .map(|r| rect_pixels(*r))
            .sum()
    }
}

fn split_rounded(physical: Rectangle, radius_px: f32, scissor: Rectangle<u32>) -> RoundedSplit {
    let sx0 = scissor.x;
    let sy0 = scissor.y;
    let sx1 = scissor.x + scissor.width;
    let sy1 = scissor.y + scissor.height;

    let shorter = 0.5 * physical.width.min(physical.height);
    let r = radius_px.max(0.0).min(shorter);
    if r <= 0.0 && covers_scissor(physical, scissor) {
        return RoundedSplit {
            interior: [Some(scissor), None, None],
            rim: [None; 8],
        };
    }

    // Matching `compositor.wgsl`'s `rounded_distance`: `extent = min(r * 1.528, shorter)`.
    // Insetting by 1 full pixel keeps every interior pixel centre at least 1.5 px inside the
    // edge and corner extent, so coverage is identically 1.0 even under interpolator rounding.
    let extent = if r <= 0.0 {
        0.0
    } else {
        (r * 1.528).min(shorter)
    };
    let in_x0 = clamp_edge((physical.x + 1.0).ceil(), sx0, sx1);
    let in_x1 = clamp_edge((physical.x + physical.width - 1.0).floor(), in_x0, sx1);
    let in_y0 = clamp_edge((physical.y + 1.0).ceil(), sy0, sy1);
    let in_y1 = clamp_edge((physical.y + physical.height - 1.0).floor(), in_y0, sy1);
    if in_x0 >= in_x1 || in_y0 >= in_y1 {
        return RoundedSplit {
            interior: [None; 3],
            rim: [Some(scissor), None, None, None, None, None, None, None],
        };
    }

    let cx0 = clamp_edge((physical.x + extent + 1.0).ceil(), in_x0, in_x1);
    let cx1 = clamp_edge(
        (physical.x + physical.width - extent - 1.0).floor(),
        cx0,
        in_x1,
    );
    let cy0 = clamp_edge((physical.y + extent + 1.0).ceil(), in_y0, in_y1);
    let cy1 = clamp_edge(
        (physical.y + physical.height - extent - 1.0).floor(),
        cy0,
        in_y1,
    );

    RoundedSplit {
        interior: [
            rect_from_edges(in_x0, cy0, in_x1, cy1),
            rect_from_edges(cx0, in_y0, cx1, cy0),
            rect_from_edges(cx0, cy1, cx1, in_y1),
        ],
        rim: [
            rect_from_edges(sx0, sy0, sx1, in_y0),
            rect_from_edges(sx0, in_y1, sx1, sy1),
            rect_from_edges(sx0, in_y0, cx0, cy0),
            rect_from_edges(cx1, in_y0, sx1, cy0),
            rect_from_edges(sx0, cy0, in_x0, cy1),
            rect_from_edges(in_x1, cy0, sx1, cy1),
            rect_from_edges(sx0, cy1, cx0, in_y1),
            rect_from_edges(cx1, cy1, sx1, in_y1),
        ],
    }
}

/// Subtracts `hole` from `outer`, appending up to 4 pairwise-disjoint rectangles whose union
/// equals `outer \ hole`.
fn subtract_rect(outer: Rectangle<u32>, hole: Rectangle<u32>, out: &mut Vec<Rectangle<u32>>) {
    let ox0 = outer.x;
    let oy0 = outer.y;
    let ox1 = outer.x + outer.width;
    let oy1 = outer.y + outer.height;

    let hx0 = hole.x.max(ox0);
    let hy0 = hole.y.max(oy0);
    let hx1 = (hole.x + hole.width).min(ox1);
    let hy1 = (hole.y + hole.height).min(oy1);
    if hx0 >= hx1 || hy0 >= hy1 {
        out.push(outer);
        return;
    }

    for rect in [
        rect_from_edges(ox0, oy0, ox1, hy0),
        rect_from_edges(ox0, hy1, ox1, oy1),
        rect_from_edges(ox0, hy0, hx0, hy1),
        rect_from_edges(hx1, hy0, ox1, hy1),
    ]
    .into_iter()
    .flatten()
    {
        out.push(rect);
    }
}

/// Subtracts every rectangle in `holes` from `outer`, returning pairwise-disjoint rectangles
/// covering `outer \ ⋃ holes`.
fn subtract_holes(outer: Rectangle<u32>, holes: &[Rectangle<u32>]) -> Vec<Rectangle<u32>> {
    let mut visible = vec![outer];
    let mut next = Vec::new();
    for &hole in holes {
        next.clear();
        for rect in visible.drain(..) {
            subtract_rect(rect, hole, &mut next);
        }
        std::mem::swap(&mut visible, &mut next);
        if visible.is_empty() {
            break;
        }
    }
    visible
}

/// Converts a rectangle in physical pixels to clip space for a target of `size`.
fn to_clip(rect: Rectangle, size: (u32, u32)) -> [f32; 4] {
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    [
        rect.x / w * 2.0 - 1.0,
        1.0 - rect.y / h * 2.0,
        (rect.x + rect.width) / w * 2.0 - 1.0,
        1.0 - (rect.y + rect.height) / h * 2.0,
    ]
}

struct Picture {
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
    /// The same picture bound with a nearest-neighbour sampler, used for 1:1 pixel-aligned
    /// copies where nearest matches linear bit-for-bit at a quarter of the texture reads.
    nearest_bind_group: wgpu::BindGroup,
    size: (u32, u32),
    used: Instant,
    // Kept so the texture lives as long as its view.
    _texture: wgpu::Texture,
}

struct Setting {
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// What the buffer holds, so the same numbers are not uploaded again: on the Pi's chip
    /// every upload is a job of its own.
    params: Option<Params>,
    /// Physical rectangle covered by this draw, used when choosing the shader variant.
    area: Rectangle,
    used: Instant,
}

/// Dedicated pipelines for the copy shader variants so plain draws never carry the register
/// pressure of rounded-corner or colour-grading code, and opaque draws disable blending.
struct CopyPipelines {
    replace_opaque: wgpu::RenderPipeline,
    replace_wash: wgpu::RenderPipeline,
    blend_wash: wgpu::RenderPipeline,
    blend_rounded: wgpu::RenderPipeline,
    blend_graded: wgpu::RenderPipeline,
}

impl CopyPipelines {
    fn get(&self, which: CopyPipeline) -> &wgpu::RenderPipeline {
        match which {
            CopyPipeline::ReplaceOpaque => &self.replace_opaque,
            CopyPipeline::ReplaceWash => &self.replace_wash,
            CopyPipeline::BlendWash => &self.blend_wash,
            CopyPipeline::BlendRounded => &self.blend_rounded,
            CopyPipeline::BlendGraded => &self.blend_graded,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListedPipeline {
    Copy(CopyPipeline),
    Shadow,
}

/// The settings of every draw in one [`Pictures`] list, side by side in one buffer and
/// uploaded together. Each draw finds its own at `index * stride`.
struct List {
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// How many draws the buffer has room for.
    capacity: usize,
    /// What the buffer holds.
    bytes: Vec<u8>,
    /// For each draw, the area it covers in physical pixels, which it is clipped to.
    areas: Vec<Rectangle>,
    /// Physical pixels per logical pixel when `areas` were prepared.
    scale: f32,
    used: Instant,
}

/// Everything this module keeps on the graphics chip, kept as it is in the renderer's
/// storage (not behind a lock), so a draw can borrow from it for as long as a render pass
/// lives.
struct Gpu {
    format: wgpu::TextureFormat,
    /// How a picture (or the frame) is bound for sampling. Made with exactly the entries of
    /// the frame's own layout (`FrameSource::layout`), so the graphics library treats the two
    /// as one and the frame binds wherever a picture does.
    picture_layout: wgpu::BindGroupLayout,
    /// Linear filtering, matching the frame's sampler, for scaled or blurred draws.
    sampler: wgpu::Sampler,
    /// Nearest filtering for 1:1 pixel-aligned copies.
    nearest_sampler: wgpu::Sampler,
    /// Separable Gaussian blur overwriting an offscreen picture.
    replace_blur: wgpu::RenderPipeline,
    /// Copy variants for single draws (capture, blur halvings, stretch, single composite).
    single: CopyPipelines,
    /// Copy variants reading settings from a [`List`].
    listed: CopyPipelines,
    /// Soft shadow reading settings from a [`List`].
    shadow_listed: wgpu::RenderPipeline,
    settings_layout: wgpu::BindGroupLayout,
    list_layout: wgpu::BindGroupLayout,
    /// Distance between two draws' settings in a [`List`]: the size of one, rounded up to
    /// what the device allows as an offset.
    list_stride: usize,
    pictures: HashMap<u64, Picture>,
    /// Large pictures nobody uses any more, kept for the next picture of the same size: the
    /// photograph of the whole screen behind a move is 9 MB, and making it anew for every
    /// move after a pause costs time on the first, already heaviest, frame. Every picture is
    /// cleared before it is drawn into, so nothing old shows through.
    spare: Vec<Picture>,
    settings: HashMap<u64, Setting>,
    lists: HashMap<u64, List>,
    last_cleanup: Instant,
}

/// Makes sure the state exists for `format`, and returns it with the size of the frame.
/// `None` when it cannot be made yet (before the renderer has a frame for primitives).
fn gpu_for<'a>(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    storage: &'a mut Storage,
) -> Option<(&'a mut Gpu, (u32, u32))> {
    let frame_size = storage.get::<FrameSource>()?.size;
    if storage.get::<Gpu>().map(|gpu| gpu.format) != Some(format) {
        storage.store(Gpu::new(device, format, frame_size));
    }
    let gpu = storage.get_mut::<Gpu>()?;
    gpu.drain_releases();
    Some((gpu, frame_size))
}

/// For a background that is cheaper to draw small: gets ready to draw it at one `divisor`th
/// of its size into `slot` and stretch the result over `bounds`. Returns the size to draw
/// at, or `None` when the caller should draw straight onto the frame instead.
#[allow(clippy::too_many_arguments)]
pub fn prepare_stretched(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    storage: &mut Storage,
    bounds: &Rectangle,
    viewport: &Viewport,
    slot: Slot,
    divisor: u32,
) -> Option<(u32, u32)> {
    if divisor <= 1 {
        return None;
    }
    let (gpu, frame_size) = gpu_for(device, format, storage)?;
    let scale = viewport.scale_factor() as f32;
    let physical = Rectangle {
        x: bounds.x * scale,
        y: bounds.y * scale,
        width: bounds.width * scale,
        height: bounds.height * scale,
    };
    let size = small_size(physical, divisor);
    gpu.ensure_picture(device, slot.0, size);
    gpu.set(
        device,
        queue,
        derived(slot.0, STRETCH_SETTING),
        Params {
            dest: to_clip(physical, frame_size),
            ..Params::copy(WHOLE_PICTURE)
        },
    );
    Some(size)
}

/// The size of a picture of `physical` drawn at one `divisor`th of its size.
fn small_size(physical: Rectangle, divisor: u32) -> (u32, u32) {
    let divisor = divisor.max(1) as f32;
    (
        ((physical.width / divisor).ceil() as u32).max(1),
        ((physical.height / divisor).ceil() as u32).max(1),
    )
}

/// Hands `draw` the picture in `slot` to draw into. `None` when there is no such picture.
pub fn with_picture<R>(
    storage: &Storage,
    slot: Slot,
    draw: impl FnOnce(&wgpu::TextureView) -> R,
) -> Option<R> {
    let gpu = storage.get::<Gpu>()?;
    gpu.pictures.get(&slot.0).map(|picture| draw(&picture.view))
}

/// Stretches the picture in `slot` over the place given to [`prepare_stretched`], inside the
/// frame's open render pass.
pub fn stretch<'a>(
    storage: &'a Storage,
    render_pass: &mut wgpu::RenderPass<'a>,
    clip_bounds: &Rectangle<u32>,
    slot: Slot,
) {
    if skip() == Skip::Stretch {
        return;
    }
    let Some(gpu) = storage.get::<Gpu>() else {
        return;
    };
    // Stretched backgrounds (the Home glow and the Weather sky) are always opaque and scaled up,
    // so they overwrite the frame with no blending and linear filtering.
    gpu.draw_in_pass(
        render_pass,
        clip_bounds,
        slot.0,
        derived(slot.0, STRETCH_SETTING),
        CopyPipeline::ReplaceOpaque,
        false,
    );
}

/// Mixes a name with a purpose so one picture can own several settings and helpers.
fn derived(base: u64, purpose: u64) -> u64 {
    base.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ purpose.wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
}

/// Key of the single 1×1 picture bound when a draw does not sample anything.
const BLANK: u64 = u64::MAX;

impl Gpu {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat, frame_size: (u32, u32)) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("homeview compositor shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/compositor.wgsl").into()),
        });
        // Exactly the entries of `FrameSource::layout` in vendor/iced_wgpu/src/frame.rs.
        let picture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("homeview compositor picture layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        // The same settings as the frame's sampler.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("homeview compositor sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let nearest_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("homeview compositor nearest sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..wgpu::SamplerDescriptor::default()
        });
        let settings_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("homeview compositor settings layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("homeview compositor pipeline layout"),
            bind_group_layouts: &[&picture_layout, &settings_layout],
            push_constant_ranges: &[],
        });
        let list_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("homeview compositor list layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<Params>() as u64),
                },
                count: None,
            }],
        });
        let list_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("homeview compositor list pipeline layout"),
            bind_group_layouts: &[&picture_layout, &list_layout],
            push_constant_ranges: &[],
        });
        let pipeline = |label: &str,
                        layout: &wgpu::PipelineLayout,
                        vertex_entry: &str,
                        fragment_entry: &str,
                        blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: vertex_entry,
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: fragment_entry,
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview: None,
            })
        };
        let copy_pipelines = |prefix: &str, layout: &wgpu::PipelineLayout| CopyPipelines {
            replace_opaque: pipeline(
                &format!("{prefix} replace opaque"),
                layout,
                "vs_uv",
                "fs_copy_opaque",
                None,
            ),
            replace_wash: pipeline(
                &format!("{prefix} replace wash"),
                layout,
                "vs_uv",
                "fs_copy_wash",
                None,
            ),
            blend_wash: pipeline(
                &format!("{prefix} blend wash"),
                layout,
                "vs_uv",
                "fs_copy_wash",
                Some(wgpu::BlendState::ALPHA_BLENDING),
            ),
            blend_rounded: pipeline(
                &format!("{prefix} blend rounded"),
                layout,
                "vs_main",
                "fs_copy_rounded",
                Some(wgpu::BlendState::ALPHA_BLENDING),
            ),
            blend_graded: pipeline(
                &format!("{prefix} blend graded"),
                layout,
                "vs_main",
                "fs_copy_graded",
                Some(wgpu::BlendState::ALPHA_BLENDING),
            ),
        };
        let alignment = device.limits().min_uniform_buffer_offset_alignment as usize;
        let mut gpu = Self {
            format,
            picture_layout,
            sampler,
            nearest_sampler,
            replace_blur: pipeline(
                "homeview compositor replace blur",
                &layout,
                "vs_uv",
                "fs_blur",
                None,
            ),
            single: copy_pipelines("homeview compositor single", &layout),
            listed: copy_pipelines("homeview compositor listed", &list_pipeline_layout),
            shadow_listed: pipeline(
                "homeview compositor shadow listed",
                &list_pipeline_layout,
                "vs_local",
                "fs_shadow",
                Some(wgpu::BlendState::ALPHA_BLENDING),
            ),
            settings_layout,
            list_layout,
            list_stride: list_stride(alignment),
            pictures: HashMap::new(),
            spare: Vec::new(),
            settings: HashMap::new(),
            lists: HashMap::new(),
            last_cleanup: Instant::now(),
        };
        gpu.pictures.insert(BLANK, gpu.make_picture(device, (1, 1)));
        // Pre-allocate two full-screen spare pictures while Home renders its first frame: on
        // the Pi, creating 9 MB CMA textures lazily on the first tap adds ~75 ms to frame 1.
        if spare_bucket(frame_size) == Some(SpareBucket::Large) {
            for _ in 0..MOST_LARGE_SPARE {
                let picture = gpu.make_picture(device, frame_size);
                gpu.spare.push(picture);
            }
        }
        gpu
    }

    fn make_picture(&self, device: &wgpu::Device, size: (u32, u32)) -> Picture {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("homeview compositor picture"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("homeview compositor picture"),
            layout: &self.picture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        let nearest_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("homeview compositor picture nearest"),
            layout: &self.picture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.nearest_sampler),
                },
            ],
        });
        Picture {
            view,
            bind_group,
            nearest_bind_group,
            size,
            used: Instant::now(),
            _texture: texture,
        }
    }

    /// Moves any slots released by settled transitions back into the spare pool immediately.
    fn drain_releases(&mut self) {
        let keys: Vec<u64> = match released_slots().lock() {
            Ok(mut queue) if !queue.is_empty() => std::mem::take(&mut *queue),
            _ => return,
        };
        for key in keys {
            if key == BLANK {
                continue;
            }
            if let Some(picture) = self.pictures.remove(&key) {
                self.keep_spare(picture);
            }
        }
    }

    /// Makes sure the picture `key` exists with `size`, creating or replacing it if not.
    fn ensure_picture(&mut self, device: &wgpu::Device, key: u64, size: (u32, u32)) {
        let size = (size.0.max(1), size.1.max(1));
        if let Some(picture) = self.pictures.get_mut(&key) {
            if picture.size == size {
                picture.used = Instant::now();
                return;
            }
        }
        if let Some(old) = self.pictures.remove(&key) {
            self.keep_spare(old);
        }
        if let Some(index) = self.spare.iter().position(|p| p.size == size) {
            let mut picture = self.spare.swap_remove(index);
            picture.used = Instant::now();
            self.pictures.insert(key, picture);
            return;
        }
        let picture = self.make_picture(device, size);
        self.pictures.insert(key, picture);
    }

    /// Keeps a picture nobody uses for a later one of the same size, if it is large enough
    /// to be worth it; the oldest spare in the same size bucket goes when that bucket is full.
    fn keep_spare(&mut self, picture: Picture) {
        let Some(bucket) = spare_bucket(picture.size) else {
            return;
        };
        self.spare.push(picture);
        let in_bucket = self
            .spare
            .iter()
            .filter(|p| spare_bucket(p.size) == Some(bucket))
            .count();
        if in_bucket > bucket.cap() {
            if let Some(oldest) = self
                .spare
                .iter()
                .position(|p| spare_bucket(p.size) == Some(bucket))
            {
                self.spare.remove(oldest);
            }
        }
    }

    /// Stores the numbers for one draw under `key`.
    fn set(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, key: u64, params: Params) {
        let layout = &self.settings_layout;
        let setting = self.settings.entry(key).or_insert_with(|| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("homeview compositor settings"),
                size: std::mem::size_of::<Params>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("homeview compositor settings"),
                layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            Setting {
                buffer,
                bind_group,
                params: None,
                area: Rectangle::default(),
                used: Instant::now(),
            }
        });
        setting.used = Instant::now();
        let unchanged = setting
            .params
            .is_some_and(|old| bytemuck::bytes_of(&old) == bytemuck::bytes_of(&params));
        if !unchanged {
            iced_wgpu::bench::upload(); // Counted for `--bench`; does nothing otherwise.
            queue.write_buffer(&setting.buffer, 0, bytemuck::bytes_of(&params));
            setting.params = Some(params);
        }
    }

    /// Stores the numbers for every draw of the list `key`, in one upload, and the area
    /// each draw is clipped to. Nothing is uploaded when the numbers are the same as last
    /// time.
    fn set_list(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: u64,
        params: &[Params],
        areas: Vec<Rectangle>,
        scale: f32,
    ) {
        let stride = self.list_stride;
        let bytes = pack(params, stride);
        let fits = self
            .lists
            .get(&key)
            .is_some_and(|list| list.capacity >= params.len());
        if !fits {
            // Room for a few more than needed, so a list that grows by one draw does not
            // make a new buffer.
            let capacity = params.len().max(4).next_power_of_two();
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("homeview compositor list"),
                size: (capacity * stride) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("homeview compositor list"),
                layout: &self.list_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &buffer,
                        offset: 0,
                        size: wgpu::BufferSize::new(std::mem::size_of::<Params>() as u64),
                    }),
                }],
            });
            self.lists.insert(
                key,
                List {
                    buffer,
                    bind_group,
                    capacity,
                    bytes: Vec::new(),
                    areas: Vec::new(),
                    scale,
                    used: Instant::now(),
                },
            );
        }
        let Some(list) = self.lists.get_mut(&key) else {
            return;
        };
        list.used = Instant::now();
        list.areas = areas;
        list.scale = scale;
        if list.bytes != bytes {
            iced_wgpu::bench::upload(); // Counted for `--bench`; does nothing otherwise.
            queue.write_buffer(&list.buffer, 0, &bytes);
            list.bytes = bytes;
        }
    }

    fn cleanup(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.last_cleanup) < Duration::from_secs(2) {
            return;
        }
        self.last_cleanup = now;
        let unused: Vec<u64> = self
            .pictures
            .iter()
            .filter(|(key, p)| **key != BLANK && now.duration_since(p.used) >= UNUSED_AFTER)
            .map(|(key, _)| *key)
            .collect();
        for key in unused {
            if let Some(picture) = self.pictures.remove(&key) {
                self.keep_spare(picture);
            }
        }
        self.settings
            .retain(|_, s| now.duration_since(s.used) < UNUSED_AFTER);
        self.lists
            .retain(|_, l| now.duration_since(l.used) < UNUSED_AFTER);
    }

    /// Draws `source` over the whole of picture `target` using the settings under `setting`.
    fn fill_picture(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: u64,
        source: &wgpu::BindGroup,
        setting: u64,
        pipeline: &wgpu::RenderPipeline,
    ) {
        let (Some(target), Some(setting)) =
            (self.pictures.get(&target), self.settings.get(&setting))
        else {
            return;
        };
        // Counted for `--bench`; does nothing otherwise. One pass, one draw.
        iced_wgpu::bench::pass_named("compositor picture");
        iced_wgpu::bench::draw();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("homeview compositor picture pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, source, &[]);
        pass.set_bind_group(1, &setting.bind_group, &[]);
        pass.draw(0..6, 0..1);
    }

    /// Draws picture `source` onto the frame using the settings under `setting`, inside the
    /// frame's open render pass. A pass of its own would load and store the whole frame on
    /// a tile-based chip; the draw itself is the same.
    fn draw_in_pass<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        clip: &Rectangle<u32>,
        source: u64,
        setting: u64,
        pipeline: CopyPipeline,
        nearest: bool,
    ) {
        let (Some(source), Some(setting)) =
            (self.pictures.get(&source), self.settings.get(&setting))
        else {
            return;
        };
        if clip.width == 0 || clip.height == 0 {
            return;
        }
        let source_bind_group = if nearest {
            &source.nearest_bind_group
        } else {
            &source.bind_group
        };
        // Counted for `--bench`; does nothing otherwise.
        iced_wgpu::bench::draw();
        pass.set_scissor_rect(clip.x, clip.y, clip.width, clip.height);
        pass.set_pipeline(self.single.get(pipeline));
        pass.set_bind_group(0, source_bind_group, &[]);
        pass.set_bind_group(1, &setting.bind_group, &[]);
        pass.draw(0..6, 0..1);
    }

    /// Draws a [`Pictures`] list inside the frame's open render pass. Every pixel comes out
    /// identical to calling [`Gpu::draw_in_pass`] for each draw in order:
    /// - opaque front pictures punch their interior cross out of earlier backdrop/shadow draws
    ///   using disjoint scissor rects, avoiding overdraw where the front picture overwrites the
    ///   pixel completely;
    /// - rounded pictures split their unmasked interior cross onto the fast opaque/wash shader
    ///   and run `fs_copy_rounded` only on the narrow edge and corner rim.
    fn draw_pictures<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        clip: &Rectangle<u32>,
        key: u64,
        draws: &[Draw],
    ) {
        let skip = skip();
        if skip == Skip::All {
            return;
        }
        let Some(list) = self.lists.get(&key) else {
            return;
        };

        // Find any opaque picture in the list whose interior completely overwrites earlier draws.
        // In practice this is the moving `FRONT` layer (90%+ of card/app frames have opacity 1).
        let mut occluders: Vec<(usize, [Option<Rectangle<u32>>; 3])> = Vec::new();
        for (index, (draw, area)) in draws.iter().zip(&list.areas).enumerate() {
            if draw.skipped(skip) || !self.pictures.contains_key(&draw.source()) {
                continue;
            }
            let Draw::Picture { look, .. } = draw else {
                continue;
            };
            if look.opacity < 1.0 {
                continue;
            }
            let Some(scissor) = clip_within(*area, clip) else {
                continue;
            };
            let split = split_rounded(*area, look.corner_radius * list.scale, scissor);
            if split.interior_pixels() >= MIN_SPLIT_PIXELS {
                occluders.push((index, split.interior));
            }
        }

        let mut current_pipeline: Option<ListedPipeline> = None;
        let mut holes: Vec<Rectangle<u32>> = Vec::new();
        for (index, (draw, area)) in draws.iter().zip(&list.areas).enumerate() {
            if draw.skipped(skip) {
                continue;
            }
            let Some(source) = self.pictures.get(&draw.source()) else {
                continue;
            };
            let Some(scissor) = clip_within(*area, clip) else {
                continue;
            };
            let Ok(offset) = u32::try_from(index * self.list_stride) else {
                continue;
            };

            holes.clear();
            for (occ_index, rects) in &occluders {
                if *occ_index > index {
                    holes.extend(rects.iter().flatten().copied());
                }
            }

            let (wanted, source_bind_group) = match draw {
                Draw::Picture { look, .. } => {
                    let bg = if is_one_to_one(*area, look.crop, source.size) {
                        &source.nearest_bind_group
                    } else {
                        &source.bind_group
                    };
                    (
                        ListedPipeline::Copy(choose_copy_pipeline(look, *area, scissor)),
                        bg,
                    )
                }
                Draw::Shadow { .. } => (ListedPipeline::Shadow, &source.bind_group),
            };

            let mut emit = |which: ListedPipeline, rects: &[Rectangle<u32>]| {
                if rects.is_empty() {
                    return;
                }
                if current_pipeline != Some(which) {
                    let pipeline = match which {
                        ListedPipeline::Copy(copy) => self.listed.get(copy),
                        ListedPipeline::Shadow => &self.shadow_listed,
                    };
                    pass.set_pipeline(pipeline);
                    current_pipeline = Some(which);
                }
                pass.set_bind_group(0, source_bind_group, &[]);
                pass.set_bind_group(1, &list.bind_group, &[offset]);
                for rect in rects {
                    // Counted for `--bench`; does nothing otherwise.
                    iced_wgpu::bench::draw();
                    pass.set_scissor_rect(rect.x, rect.y, rect.width, rect.height);
                    pass.draw(0..6, 0..1);
                }
            };

            if holes.is_empty() {
                if let (
                    Draw::Picture { look, .. },
                    ListedPipeline::Copy(CopyPipeline::BlendRounded),
                ) = (draw, wanted)
                {
                    let split = split_rounded(*area, look.corner_radius * list.scale, scissor);
                    if split.interior_pixels() >= MIN_SPLIT_PIXELS {
                        let interior_pipeline = if look.opacity >= 1.0 {
                            CopyPipeline::ReplaceOpaque
                        } else {
                            CopyPipeline::BlendWash
                        };
                        let interior_rects: Vec<Rectangle<u32>> =
                            split.interior.into_iter().flatten().collect();
                        let rim_rects: Vec<Rectangle<u32>> =
                            split.rim.into_iter().flatten().collect();
                        emit(ListedPipeline::Copy(interior_pipeline), &interior_rects);
                        emit(wanted, &rim_rects);
                        continue;
                    }
                }
                emit(wanted, &[scissor]);
            } else {
                let visible = subtract_holes(scissor, &holes);
                emit(wanted, &visible);
            }
        }
    }
}

// Purposes for `derived`: the settings and helper pictures that belong to one named picture.
const CAPTURE_SETTING: u64 = 1;
const STRETCH_SETTING: u64 = 2;
/// Helper pictures and settings of the blur: one per halving, plus the two blur passes.
const BLUR_STEP: u64 = 16;
const BLUR_ACROSS: u64 = 30;
const BLUR_DOWN: u64 = 31;

impl Primitive for Op {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        storage: &mut Storage,
        bounds: &Rectangle,
        viewport: &Viewport,
    ) {
        let Some((gpu, frame_size)) = gpu_for(device, format, storage) else {
            return;
        };
        gpu.cleanup();
        gpu.ensure_picture(device, BLANK, (1, 1));

        let scale = viewport.scale_factor() as f32;
        let physical = Rectangle {
            x: bounds.x * scale,
            y: bounds.y * scale,
            width: bounds.width * scale,
            height: bounds.height * scale,
        };

        match self {
            Op::Capture { slot, .. } => {
                let Some(region) = physical.snap() else {
                    return;
                };
                gpu.ensure_picture(device, slot.0, (region.width, region.height));
                let (w, h) = (frame_size.0.max(1) as f32, frame_size.1.max(1) as f32);
                let src = [
                    region.x as f32 / w,
                    region.y as f32 / h,
                    (region.x + region.width) as f32 / w,
                    (region.y + region.height) as f32 / h,
                ];
                gpu.set(
                    device,
                    queue,
                    derived(slot.0, CAPTURE_SETTING),
                    Params::copy(src),
                );
            }
            Op::Blur { from, to } => {
                let Some(mut size) = gpu.pictures.get(&from.0).map(|p| p.size) else {
                    return;
                };
                // Each halving is a helper picture; the last one is the blurred picture itself.
                for step in 1..=BLUR_HALVINGS {
                    size = ((size.0 / 2).max(1), (size.1 / 2).max(1));
                    let key = if step == BLUR_HALVINGS {
                        to.0
                    } else {
                        derived(to.0, BLUR_STEP + u64::from(step))
                    };
                    gpu.ensure_picture(device, key, size);
                    gpu.set(
                        device,
                        queue,
                        derived(to.0, BLUR_STEP + u64::from(step)),
                        Params::copy(WHOLE_PICTURE),
                    );
                }
                gpu.ensure_picture(device, derived(to.0, BLUR_ACROSS), size);
                let texel = [1.0 / size.0 as f32, 1.0 / size.1 as f32];
                gpu.set(
                    device,
                    queue,
                    derived(to.0, BLUR_ACROSS),
                    Params::blur([texel[0], 0.0]),
                );
                gpu.set(
                    device,
                    queue,
                    derived(to.0, BLUR_DOWN),
                    Params::blur([0.0, texel[1]]),
                );
            }
            Op::Composite { slot, key, look } => {
                if let Some(picture) = gpu.pictures.get_mut(&slot.0) {
                    picture.used = Instant::now();
                }
                let params = composite_params(physical, frame_size, look, scale);
                gpu.set(device, queue, *key, params);
                if let Some(setting) = gpu.settings.get_mut(key) {
                    setting.area = physical;
                }
            }
            Op::Pictures { key, area, draws } => {
                // The layer may have moved the whole list; each draw moves with it.
                let shift = Vector::new(bounds.x - area.x, bounds.y - area.y);
                let mut params = Vec::with_capacity(draws.len());
                let mut areas = Vec::with_capacity(draws.len());
                for draw in draws {
                    let physical = to_physical(draw.bounds() + shift, scale);
                    params.push(match draw {
                        Draw::Picture { slot, look, .. } => {
                            if let Some(picture) = gpu.pictures.get_mut(&slot.0) {
                                picture.used = Instant::now();
                            }
                            composite_params(physical, frame_size, look, scale)
                        }
                        Draw::Shadow {
                            corner_radius,
                            spread,
                            opacity,
                            ..
                        } => shadow_params(
                            physical,
                            frame_size,
                            *corner_radius,
                            *spread,
                            *opacity,
                            scale,
                        ),
                    });
                    areas.push(physical);
                }
                gpu.set_list(device, queue, *key, &params, areas, scale);
            }
        }
    }

    fn render(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        storage: &Storage,
        _target: &wgpu::TextureView,
        _clip_bounds: &Rectangle<u32>,
    ) {
        let (Some(gpu), Some(source)) = (storage.get::<Gpu>(), storage.get::<FrameSource>()) else {
            return;
        };
        match self {
            Op::Capture { slot, done } => {
                let Some(frame) = &source.bind_group else {
                    return;
                };
                gpu.fill_picture(
                    encoder,
                    slot.0,
                    frame,
                    derived(slot.0, CAPTURE_SETTING),
                    &gpu.single.replace_opaque,
                );
                if let Some(done) = done {
                    done.store(true, Ordering::Release);
                }
            }
            Op::Blur { from, to } => {
                let mut previous = from.0;
                for step in 1..=BLUR_HALVINGS {
                    let key = if step == BLUR_HALVINGS {
                        to.0
                    } else {
                        derived(to.0, BLUR_STEP + u64::from(step))
                    };
                    let Some(input) = gpu.pictures.get(&previous) else {
                        return;
                    };
                    gpu.fill_picture(
                        encoder,
                        key,
                        &input.bind_group,
                        derived(to.0, BLUR_STEP + u64::from(step)),
                        &gpu.single.replace_opaque,
                    );
                    previous = key;
                }
                let across = derived(to.0, BLUR_ACROSS);
                if let Some(input) = gpu.pictures.get(&to.0) {
                    gpu.fill_picture(
                        encoder,
                        across,
                        &input.bind_group,
                        across,
                        &gpu.replace_blur,
                    );
                }
                if let Some(input) = gpu.pictures.get(&across) {
                    gpu.fill_picture(
                        encoder,
                        to.0,
                        &input.bind_group,
                        derived(to.0, BLUR_DOWN),
                        &gpu.replace_blur,
                    );
                }
            }
            Op::Composite { .. } | Op::Pictures { .. } => {
                // Drawn inside the frame's pass by `draw`.
            }
        }
    }

    fn draws_in_pass(&self) -> bool {
        // These only sample our own pictures, never the frame, so they can go into the
        // frame's open pass; captures read the frame and blurs fill pictures of their own.
        matches!(self, Op::Composite { .. } | Op::Pictures { .. })
    }

    fn draw<'a>(
        &self,
        storage: &'a Storage,
        render_pass: &mut wgpu::RenderPass<'a>,
        clip_bounds: &Rectangle<u32>,
    ) {
        let Some(gpu) = storage.get::<Gpu>() else {
            return;
        };
        match self {
            Op::Composite { slot, key, look } => {
                let (pipeline, nearest) = match (gpu.settings.get(key), gpu.pictures.get(&slot.0)) {
                    (Some(setting), Some(picture)) => (
                        choose_copy_pipeline(look, setting.area, *clip_bounds),
                        is_one_to_one(setting.area, look.crop, picture.size),
                    ),
                    _ => (CopyPipeline::BlendGraded, false),
                };
                gpu.draw_in_pass(render_pass, clip_bounds, slot.0, *key, pipeline, nearest);
            }
            Op::Pictures { key, draws, .. } => {
                gpu.draw_pictures(render_pass, clip_bounds, *key, draws);
            }
            Op::Capture { .. } | Op::Blur { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangles_map_to_clip_space_with_y_up() {
        let whole = to_clip(
            Rectangle::new((0.0, 0.0).into(), (1920.0, 1200.0).into()),
            (1920, 1200),
        );
        assert_eq!(whole, WHOLE_TARGET);

        let quarter = to_clip(
            Rectangle::new((960.0, 0.0).into(), (960.0, 600.0).into()),
            (1920, 1200),
        );
        assert_eq!(quarter, [0.0, 1.0, 1.0, 0.0]);
    }

    #[test]
    fn a_background_drawn_small_keeps_its_shape() {
        let window = Rectangle::new((0.0, 0.0).into(), (1920.0, 1200.0).into());
        assert_eq!(small_size(window, 4), (480, 300));
        assert_eq!(small_size(window, 2), (960, 600));
        // Odd sizes round up, and nothing is ever smaller than one pixel.
        assert_eq!(
            small_size(Rectangle::new((0.0, 0.0).into(), (1921.0, 3.0).into()), 4),
            (481, 1)
        );
        assert_eq!(small_size(window, 0), (1920, 1200));
    }

    #[test]
    fn derived_names_do_not_collide_for_one_picture() {
        let base = 42;
        let mut seen = std::collections::HashSet::new();
        for purpose in [
            CAPTURE_SETTING,
            STRETCH_SETTING,
            BLUR_STEP + 1,
            BLUR_STEP + 2,
            BLUR_STEP + 3,
            BLUR_ACROSS,
            BLUR_DOWN,
        ] {
            assert!(
                seen.insert(derived(base, purpose)),
                "purpose {purpose} collides"
            );
        }
        assert!(!seen.contains(&base));
    }

    #[test]
    fn a_pictures_list_keeps_the_order_and_skips_what_a_single_call_would_skip() {
        let window = Rectangle::new((0.0, 0.0).into(), (1920.0, 1200.0).into());
        let card = Rectangle::new((400.0, 200.0).into(), (1100.0, 800.0).into());
        let mut pictures = Pictures::new(7);
        pictures.composite(window, Slot(1), Look::default(), Role::Back);
        pictures.composite(
            window,
            Slot(1),
            Look {
                opacity: 0.0,
                ..Look::default()
            },
            Role::Dim,
        );
        pictures.shadow(card, 24.0, 40.0, 0.3);
        pictures.shadow(card, 24.0, 40.0, 0.0);
        pictures.shadow(card, 24.0, 0.0, 0.3);
        pictures.composite(
            Rectangle::new((5.0, 5.0).into(), (0.0, 10.0).into()),
            Slot(2),
            Look::default(),
            Role::Front,
        );
        pictures.composite(card, Slot(3), Look::default(), Role::Front);
        let sources: Vec<u64> = pictures.draws.iter().map(Draw::source).collect();
        assert_eq!(sources, vec![1, BLANK, 3]);
        assert_eq!(pictures.draws[1].bounds(), card.expand(40.0));
    }

    #[test]
    fn the_measuring_switch_skips_only_the_named_draw_kind() {
        assert_eq!(parse_skip(None), Skip::None);
        assert_eq!(parse_skip(Some("")), Skip::None);
        assert_eq!(parse_skip(Some("BACK")), Skip::Back);
        assert_eq!(parse_skip(Some("dim")), Skip::Dim);
        assert_eq!(parse_skip(Some("shadow")), Skip::Shadow);
        assert_eq!(parse_skip(Some("front")), Skip::Front);
        assert_eq!(parse_skip(Some("stretch")), Skip::Stretch);
        assert_eq!(parse_skip(Some("all")), Skip::All);

        let rect = Rectangle::new((0.0, 0.0).into(), (100.0, 100.0).into());
        let back = Draw::Picture {
            dest: rect,
            slot: Slot(1),
            look: Look::default(),
            role: Role::Back,
        };
        let dim = Draw::Picture {
            dest: rect,
            slot: Slot(1),
            look: Look::default(),
            role: Role::Dim,
        };
        let shadow = Draw::Shadow {
            rect,
            corner_radius: 12.0,
            spread: 20.0,
            opacity: 0.3,
        };
        let front = Draw::Picture {
            dest: rect,
            slot: Slot(2),
            look: Look::default(),
            role: Role::Front,
        };
        for draw in [back, dim, shadow, front] {
            assert!(!draw.skipped(Skip::None));
            assert!(draw.skipped(Skip::All));
        }
        assert!(back.skipped(Skip::Back) && !dim.skipped(Skip::Back));
        assert!(dim.skipped(Skip::Dim) && !front.skipped(Skip::Dim));
        assert!(shadow.skipped(Skip::Shadow) && !back.skipped(Skip::Shadow));
        assert!(front.skipped(Skip::Front) && !shadow.skipped(Skip::Front));
    }

    #[test]
    fn only_large_unused_pictures_are_kept_for_reuse() {
        assert_eq!(
            spare_bucket((1920, 1200)),
            Some(SpareBucket::Large),
            "the whole screen behind a move"
        );
        assert_eq!(
            spare_bucket((1100, 920)),
            Some(SpareBucket::Large),
            "a large card"
        );
        assert_eq!(
            spare_bucket((600, 700)),
            Some(SpareBucket::Medium),
            "a medium detail card stays in its own bucket so it never evicts full-screen spares"
        );
        assert_eq!(spare_bucket((480, 300)), None, "the glow, drawn small");
        assert_eq!(spare_bucket((240, 150)), None, "a blur step");
    }

    #[test]
    fn each_draw_of_a_list_finds_its_own_settings_at_its_offset() {
        // A desktop card allows offsets every 256 bytes, some chips every 16 or 64.
        assert_eq!(list_stride(256), 256);
        assert_eq!(list_stride(64), 128);
        assert_eq!(list_stride(16), std::mem::size_of::<Params>());
        assert_eq!(list_stride(0), std::mem::size_of::<Params>());

        let first = Params::copy([0.0, 0.0, 1.0, 1.0]);
        let second = Params::blur([0.25, 0.0]);
        let stride = list_stride(256);
        let bytes = pack(&[first, second], stride);
        let size = std::mem::size_of::<Params>();
        assert_eq!(bytes.len(), 2 * stride);
        assert_eq!(&bytes[..size], bytemuck::bytes_of(&first));
        assert_eq!(&bytes[stride..stride + size], bytemuck::bytes_of(&second));
        assert!(bytes[size..stride].iter().all(|&b| b == 0));
        // The same numbers pack to the same bytes, which is what lets an unchanged list skip
        // its upload.
        assert_eq!(bytes, pack(&[first, second], stride));
    }

    #[test]
    fn a_draw_in_a_list_is_clipped_exactly_as_the_toolkit_clips_it_alone() {
        use iced::Transformation;
        let scale = 1.25_f32;
        let frame = (2400_u32, 1500_u32);
        let layer = Rectangle::<f32>::from(Rectangle::<u32>::with_size(frame.into()));
        let clip = layer.snap().expect("the frame is not empty");
        for rect in [
            Rectangle::new((400.3, 200.7).into(), (1100.2, 800.9).into()),
            Rectangle::new((-30.5, 1100.25).into(), (300.0, 400.0).into()),
            Rectangle::new((1900.0, -12.0).into(), (64.4, 64.4).into()),
            Rectangle::new((3000.0, 10.0).into(), (10.0, 10.0).into()),
        ] {
            let alone = (rect * Transformation::scale(scale))
                .intersection(&layer)
                .and_then(Rectangle::snap);
            assert_eq!(
                clip_within(to_physical(rect, scale), &clip),
                alone,
                "{rect:?}"
            );
        }
    }

    #[test]
    fn each_copy_picks_the_simplest_exact_shader_variant() {
        let full = Rectangle::new((0.0, 0.0).into(), (1920.0, 1200.0).into());
        let scissor = Rectangle::<u32>::with_size((1920, 1200).into());

        // Plain opaque full-screen BACK: smallest opaque copy shader.
        assert_eq!(
            choose_copy_kind(&Look::default(), full, scissor),
            CopyKind::Opaque
        );

        // Dimmed BACK (Balanced): unmasked wash shader.
        let dim = Look {
            opacity: 0.6,
            wash_amount: 0.42,
            ..Look::default()
        };
        assert_eq!(choose_copy_kind(&dim, full, scissor), CopyKind::Wash);

        // Zoomed App BACK extending outside the viewport still covers the scissor.
        let zoomed = Rectangle::new((-19.2, -12.0).into(), (1958.4, 1224.0).into());
        let app_back = Look {
            wash_amount: 0.25,
            ..Look::default()
        };
        assert_eq!(choose_copy_kind(&app_back, zoomed, scissor), CopyKind::Wash);

        // Unsourced App FRONT shrinking inside the viewport has fractional edges that need AA.
        let shrunk = Rectangle::new((76.8, 48.0).into(), (1766.4, 1104.0).into());
        let shrunk_scissor = clip_within(shrunk, &scissor).unwrap();
        assert!(!covers_scissor(shrunk, shrunk_scissor));
        assert_eq!(
            choose_copy_kind(&Look::default(), shrunk, shrunk_scissor),
            CopyKind::Rounded
        );

        // Moving card FRONT with rounded corners.
        let rounded = Look {
            corner_radius: 24.0,
            opacity: 0.8,
            ..Look::default()
        };
        assert_eq!(choose_copy_kind(&rounded, full, scissor), CopyKind::Rounded);

        // Blurred backdrop or material with saturation != 1 uses the full graded shader.
        let graded = Look {
            wash_amount: 0.58,
            saturation: 1.8,
            corner_radius: 20.0,
            ..Look::default()
        };
        assert_eq!(choose_copy_kind(&graded, full, scissor), CopyKind::Graded);
    }

    #[test]
    fn opaque_unmasked_draws_disable_blending_and_one_to_one_draws_use_nearest_filtering() {
        let full = Rectangle::new((0.0, 0.0).into(), (1920.0, 1200.0).into());
        let scissor = Rectangle::<u32>::with_size((1920, 1200).into());

        // Card BACK: 1:1, opaque, unmasked -> no blending, nearest sampler.
        assert_eq!(
            choose_copy_pipeline(&Look::default(), full, scissor),
            CopyPipeline::ReplaceOpaque
        );
        assert!(is_one_to_one(full, WHOLE_PICTURE, (1920, 1200)));

        // App BACK: zoomed, opaque, washed -> no blending, linear sampler.
        let zoomed = Rectangle::new((-19.2, -12.0).into(), (1958.4, 1224.0).into());
        let app_back = Look {
            wash_amount: 0.35,
            ..Look::default()
        };
        assert_eq!(
            choose_copy_pipeline(&app_back, zoomed, scissor),
            CopyPipeline::ReplaceWash
        );
        assert!(!is_one_to_one(zoomed, WHOLE_PICTURE, (1920, 1200)));

        // Card dimmed BACK (Balanced): 1:1, opacity < 1 -> alpha blending, nearest sampler.
        let dim = Look {
            opacity: 0.5,
            wash_amount: 0.42,
            ..Look::default()
        };
        assert_eq!(
            choose_copy_pipeline(&dim, full, scissor),
            CopyPipeline::BlendWash
        );
        assert!(is_one_to_one(full, WHOLE_PICTURE, (1920, 1200)));

        // Blurred backdrop (1/8 size) and cropped or fractional rectangles keep linear filtering.
        assert!(!is_one_to_one(full, WHOLE_PICTURE, (240, 150)));
        assert!(!is_one_to_one(full, [0.1, 0.0, 0.9, 1.0], (1920, 1200)));
        let fractional = Rectangle::new((0.5, 0.0).into(), (1920.0, 1200.0).into());
        assert!(!is_one_to_one(fractional, WHOLE_PICTURE, (1920, 1200)));
    }

    /// Mirrors `rounded_distance` in `compositor.wgsl` so tests can verify the interior split
    /// matches the shader on every pixel centre.
    fn rounded_distance_cpu(px: f32, py: f32, width: f32, height: f32, radius: f32) -> f32 {
        let hx = width * 0.5;
        let hy = height * 0.5;
        let shorter = hx.min(hy);
        let r = radius.min(shorter);
        if r <= 0.0 {
            let ox = (px - hx).abs() - hx;
            let oy = (py - hy).abs() - hy;
            return ox.max(oy);
        }
        let extent = (r * 1.528).min(shorter);
        let qx = (px - hx).abs() - (hx - extent);
        let qy = (py - hy).abs() - (hy - extent);
        let cx = qx.max(0.0);
        let cy = qy.max(0.0);
        let along = if cx > 0.0 || cy > 0.0 {
            let power = -0.6931472 / (1.0 - 0.2928932 * r / extent).ln();
            (cx.powf(power) + cy.powf(power)).powf(1.0 / power)
        } else {
            0.0
        };
        along + qx.max(qy).min(0.0) - extent
    }

    fn contains_pixel(rect: Rectangle<u32>, x: u32, y: u32) -> bool {
        x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
    }

    #[test]
    fn rounded_split_partitions_the_scissor_exactly_and_keeps_every_interior_pixel_fully_opaque() {
        let cases = [
            // Normal card with fractional coordinates and continuous corners.
            (
                Rectangle::new((12.3, 15.7).into(), (140.4, 96.6).into()),
                18.0_f32,
                Rectangle::<u32>::with_size((180, 130).into()),
            ),
            // Unrounded shrinking app with fractional edges.
            (
                Rectangle::new((7.4, 5.2).into(), (110.2, 80.6).into()),
                0.0_f32,
                Rectangle::<u32>::with_size((140, 100).into()),
            ),
            // Capsule/pill where 2 * extent exceeds the height.
            (
                Rectangle::new((10.0, 20.0).into(), (120.0, 32.0).into()),
                16.0_f32,
                Rectangle::<u32>::with_size((150, 70).into()),
            ),
            // Partially off-screen card.
            (
                Rectangle::new((-20.5, -10.25).into(), (100.0, 80.0).into()),
                20.0_f32,
                Rectangle::<u32>::with_size((120, 100).into()),
            ),
            // Unrounded rect covering the entire scissor (no rim needed).
            (
                Rectangle::new((-4.0, -4.0).into(), (108.0, 88.0).into()),
                0.0_f32,
                Rectangle::<u32>::with_size((100, 80).into()),
            ),
            // Tiny sliver with no interior.
            (
                Rectangle::new((10.2, 10.2).into(), (1.5, 20.0).into()),
                4.0_f32,
                Rectangle::<u32>::with_size((40, 40).into()),
            ),
        ];

        for (physical, radius, clip) in cases {
            let scissor = clip_within(physical, &clip).expect("non-empty test case");
            let split = split_rounded(physical, radius, scissor);
            let interior: Vec<_> = split.interior.into_iter().flatten().collect();
            let rim: Vec<_> = split.rim.into_iter().flatten().collect();

            for y in scissor.y..scissor.y + scissor.height {
                for x in scissor.x..scissor.x + scissor.width {
                    let in_hits = interior
                        .iter()
                        .filter(|r| contains_pixel(**r, x, y))
                        .count();
                    let rim_hits = rim.iter().filter(|r| contains_pixel(**r, x, y)).count();
                    assert_eq!(
                        in_hits + rim_hits,
                        1,
                        "pixel ({x}, {y}) covered {in_hits}+{rim_hits} times for {physical:?}"
                    );
                    if in_hits == 1 {
                        let d = rounded_distance_cpu(
                            x as f32 + 0.5 - physical.x,
                            y as f32 + 0.5 - physical.y,
                            physical.width,
                            physical.height,
                            radius,
                        );
                        assert!(
                            d <= -0.5,
                            "interior pixel ({x}, {y}) has distance {d} > -0.5 for {physical:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn subtracting_an_opaque_interior_covers_every_pixel_outside_the_holes_once() {
        let outer = Rectangle::<u32>::with_size((160, 120).into());
        let card = Rectangle::new((24.4, 18.6).into(), (110.2, 82.8).into());
        let scissor = clip_within(card, &outer).unwrap();
        let split = split_rounded(card, 16.0, scissor);
        let holes: Vec<_> = split.interior.into_iter().flatten().collect();
        assert!(!holes.is_empty());

        let visible = subtract_holes(outer, &holes);
        assert!(
            visible.len() <= 8,
            "at most 8 disjoint bands around a cross"
        );
        for y in 0..outer.height {
            for x in 0..outer.width {
                let inside_hole = holes.iter().any(|h| contains_pixel(*h, x, y));
                let hits = visible.iter().filter(|r| contains_pixel(**r, x, y)).count();
                assert_eq!(
                    hits,
                    usize::from(!inside_hole),
                    "pixel ({x}, {y}) inside_hole={inside_hole} hits={hits}"
                );
            }
        }

        // A full-screen opaque front leaves nothing of the backdrop to draw.
        assert!(subtract_holes(outer, &[outer]).is_empty());
    }
}
