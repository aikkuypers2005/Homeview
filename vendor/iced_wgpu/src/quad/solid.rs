use crate::graphics::color;
use crate::quad::{self, Draw, Quad};
use crate::Buffer;

use bytemuck::{Pod, Zeroable};
use std::mem::{offset_of, size_of};
use std::ops::Range;

/// Minimum saved pixel area (px^2) before splitting a quad into sub-rectangles, so tiny
/// shapes like dots or small badges stay as one single instance.
const SPLIT_MIN_AREA: f32 = 1024.0;

/// A quad filled with a solid color.
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
pub struct Solid {
    /// The background color data of the quad.
    pub color: color::Packed,

    /// The [`Quad`] data of the [`Solid`].
    pub quad: Quad,
}

/// Homeview: a plain axis-aligned solid rectangle (or carved panel interior) drawn with a
/// minimal 1-varying fragment shader.
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
pub struct Plain {
    pub color: [f32; 4],
    /// Physical pixel rectangle `[x, y, width, height]`.
    pub rect: [f32; 4],
}

/// Homeview: a rim or shadow sub-rectangle of a solid quad, with all attributes pre-scaled
/// into physical pixels so the vertex shader only positions `clip_rect` and passes flat
/// varyings to the specialized fragment shader.
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
pub struct Rim {
    pub color: [f32; 4],
    pub pos: [f32; 2],
    pub scale: [f32; 2],
    pub border_color: [f32; 4],
    pub border_radius: [f32; 4],
    pub border_width: f32,
    pub shadow_blur_radius: f32,
    pub shadow_offset: [f32; 2],
    pub shadow_color: [f32; 4],
    /// Physical pixel sub-rectangle `[x, y, width, height]` to rasterize.
    pub clip_rect: [f32; 4],
}

/// Homeview: which solid pipeline draws a slice of instances.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PassKind {
    /// Plain solid fill with alpha == 1, drawn with `blend: None` (no destination read).
    PlainOpaque,
    /// Plain solid fill with 0 < alpha < 1, alpha-blended.
    PlainBlend,
    /// Outer shadow strip strictly outside the quad box (no `distance_alg`).
    ShadowOnly,
    /// Rounded quad without border or shadow (1x `distance_alg`).
    Rounded,
    /// Bordered quad without shadow (2x `distance_alg`, no shadow math).
    Bordered,
    /// Shadowed inner rim / corner (full `solid_fs_main`, flat varyings).
    Full,
}

impl PassKind {
    fn index(self) -> usize {
        match self {
            PassKind::PlainOpaque => 0,
            PassKind::PlainBlend => 1,
            PassKind::ShadowOnly => 2,
            PassKind::Rounded => 3,
            PassKind::Bordered => 4,
            PassKind::Full => 5,
        }
    }

    const ALL: [PassKind; 6] = [
        PassKind::PlainOpaque,
        PassKind::PlainBlend,
        PassKind::ShadowOnly,
        PassKind::Rounded,
        PassKind::Bordered,
        PassKind::Full,
    ];
}

#[derive(Debug)]
pub struct Layer {
    plain_buffer: Buffer<Plain>,
    rim_buffer: Buffer<Rim>,
    plain_cpu: Vec<Plain>,
    rim_cpu: Vec<Rim>,
    pending_plain: [Vec<Plain>; 2],
    pending_rim: [Vec<Rim>; 4],
    /// Bounding box and single-bucket tag (if every piece of that quad went to one bucket)
    /// for each quad in the current unflushed group, so overlapping quads never reorder.
    pending_boxes: Vec<([f32; 4], Option<PassKind>)>,
}

impl Layer {
    pub fn new(device: &wgpu::Device) -> Self {
        let plain_buffer = Buffer::new(
            device,
            "iced_wgpu.quad.solid.plain_buffer",
            quad::INITIAL_INSTANCES,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );
        let rim_buffer = Buffer::new(
            device,
            "iced_wgpu.quad.solid.rim_buffer",
            quad::INITIAL_INSTANCES,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );

        Self {
            plain_buffer,
            rim_buffer,
            plain_cpu: Vec::new(),
            rim_cpu: Vec::new(),
            pending_plain: [Vec::new(), Vec::new()],
            pending_rim: [Vec::new(), Vec::new(), Vec::new(), Vec::new()],
            pending_boxes: Vec::new(),
        }
    }

    pub(crate) fn begin_frame(&mut self) {
        self.plain_cpu.clear();
        self.rim_cpu.clear();
        for buf in &mut self.pending_plain {
            buf.clear();
        }
        for buf in &mut self.pending_rim {
            buf.clear();
        }
        self.pending_boxes.clear();
    }

    pub(crate) fn push(
        &mut self,
        solid: &Solid,
        scale: f32,
        draws: &mut Vec<Draw>,
    ) {
        let mut plan = Decomposed::default();
        decompose_solid(solid, scale, &mut plan);
        if plan.is_empty() {
            return;
        }

        let single = plan.single_kind();
        let overlaps_conflict =
            self.pending_boxes.iter().any(|&(prev_box, prev_single)| {
                boxes_overlap(prev_box, plan.outer_box)
                    && !(prev_single.is_some() && prev_single == single)
            });

        if overlaps_conflict {
            self.flush(draws);
        }

        for (kind, item) in plan.plain {
            self.pending_plain[kind.index()].push(item);
        }
        for (kind, item) in plan.rim {
            self.pending_rim[kind.index() - 2].push(item);
        }
        self.pending_boxes.push((plan.outer_box, single));
    }

    pub(crate) fn flush(&mut self, draws: &mut Vec<Draw>) {
        if self.pending_boxes.is_empty() {
            return;
        }

        for kind in PassKind::ALL {
            match kind {
                PassKind::PlainOpaque | PassKind::PlainBlend => {
                    let bucket = &mut self.pending_plain[kind.index()];
                    if !bucket.is_empty() {
                        let start = self.plain_cpu.len();
                        self.plain_cpu.append(bucket);
                        let end = self.plain_cpu.len();
                        push_solid_draw(draws, kind, start..end);
                    }
                }
                PassKind::ShadowOnly
                | PassKind::Rounded
                | PassKind::Bordered
                | PassKind::Full => {
                    let bucket = &mut self.pending_rim[kind.index() - 2];
                    if !bucket.is_empty() {
                        let start = self.rim_cpu.len();
                        self.rim_cpu.append(bucket);
                        let end = self.rim_cpu.len();
                        push_solid_draw(draws, kind, start..end);
                    }
                }
            }
        }
        self.pending_boxes.clear();
    }

    pub(crate) fn upload(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        belt: &mut wgpu::util::StagingBelt,
    ) {
        if !self.plain_cpu.is_empty() {
            let _ = self.plain_buffer.resize(device, self.plain_cpu.len());
            let _ = self.plain_buffer.write(
                device,
                encoder,
                belt,
                0,
                &self.plain_cpu,
            );
        }
        if !self.rim_cpu.is_empty() {
            let _ = self.rim_buffer.resize(device, self.rim_cpu.len());
            let _ = self.rim_buffer.write(
                device,
                encoder,
                belt,
                0,
                &self.rim_cpu,
            );
        }
    }
}

fn push_solid_draw(
    draws: &mut Vec<Draw>,
    kind: PassKind,
    range: Range<usize>,
) {
    if let Some(Draw::Solid(prev_kind, prev_range)) = draws.last_mut() {
        if *prev_kind == kind && prev_range.end == range.start {
            prev_range.end = range.end;
            return;
        }
    }
    draws.push(Draw::Solid(kind, range));
}

fn boxes_overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

#[derive(Default)]
struct Decomposed {
    outer_box: [f32; 4],
    plain: Vec<(PassKind, Plain)>,
    rim: Vec<(PassKind, Rim)>,
}

impl Decomposed {
    fn is_empty(&self) -> bool {
        self.plain.is_empty() && self.rim.is_empty()
    }

    fn single_kind(&self) -> Option<PassKind> {
        let mut found: Option<PassKind> = None;
        for &(kind, _) in &self.plain {
            match found {
                None => found = Some(kind),
                Some(prev) if prev == kind => {}
                Some(_) => return None,
            }
        }
        for &(kind, _) in &self.rim {
            match found {
                None => found = Some(kind),
                Some(prev) if prev == kind => {}
                Some(_) => return None,
            }
        }
        found
    }

    fn push_plain(&mut self, kind: PassKind, color: [f32; 4], rect: [f32; 4]) {
        if rect[2] > 0.0 && rect[3] > 0.0 {
            self.plain.push((kind, Plain { color, rect }));
        }
    }

    fn push_rim(&mut self, kind: PassKind, mut base: Rim, rect: [f32; 4]) {
        if rect[2] > 0.0 && rect[3] > 0.0 {
            base.clip_rect = rect;
            self.rim.push((kind, base));
        }
    }
}

/// Decomposes one solid quad into mutually disjoint sub-rectangles covering the exact raster
/// region of `solid_vs_main`, moving interiors to `Plain*` and outer shadow strips to
/// `ShadowOnly`, and skipping invisible quads and transparent interiors.
fn decompose_solid(solid: &Solid, scale: f32, out: &mut Decomposed) {
    let q = solid.quad;
    let c = solid.color.components();
    let bc = q.border_color.components();
    let sc = q.shadow_color.components();

    let has_border = q.border_width > 0.0;
    let has_shadow = sc[3] > 0.0;

    // A quad whose fill, border and shadow all have zero alpha is a no-op under SrcAlpha blend.
    if c[3] <= 0.0 && (!has_border || bc[3] <= 0.0) && !has_shadow {
        return;
    }

    // Match solid_vs_main's exact scaling, 1px hairline snapping, and border radius clamping.
    let exp_x = (q.position[0] + q.shadow_offset[0].min(0.0)
        - q.shadow_blur_radius)
        * scale;
    let exp_y = (q.position[1] + q.shadow_offset[1].min(0.0)
        - q.shadow_blur_radius)
        * scale;
    let exp_w = (q.size[0]
        + q.shadow_offset[0].abs()
        + q.shadow_blur_radius * 2.0)
        * scale;
    let exp_h = (q.size[1]
        + q.shadow_offset[1].abs()
        + q.shadow_blur_radius * 2.0)
        * scale;

    let snap_x = if q.size[0] == 1.0 {
        exp_x.round_ties_even() - exp_x
    } else {
        0.0
    };
    let snap_y = if q.size[1] == 1.0 {
        exp_y.round_ties_even() - exp_y
    } else {
        0.0
    };

    let px0 = q.position[0] * scale + snap_x;
    let py0 = q.position[1] * scale + snap_y;
    let pw = q.size[0] * scale;
    let ph = q.size[1] * scale;
    let px1 = px0 + pw;
    let py1 = py0 + ph;

    let min_br = q.size[0].min(q.size[1]) * 0.5;
    let br = [
        q.border_radius[0].min(min_br) * scale,
        q.border_radius[1].min(min_br) * scale,
        q.border_radius[2].min(min_br) * scale,
        q.border_radius[3].min(min_br) * scale,
    ];
    let max_r = br[0].max(br[1]).max(br[2]).max(br[3]);
    let bw = if has_border {
        q.border_width * scale
    } else {
        0.0
    };

    // Without a visible shadow, pixels outside [px0 - 0.5, px1 + 0.5] have radius_alpha == 0.
    let (ox0, oy0, ox1, oy1) = if has_shadow {
        (
            exp_x - 0.5 + snap_x,
            exp_y - 0.5 + snap_y,
            exp_x + exp_w + 0.5 + snap_x,
            exp_y + exp_h + 0.5 + snap_y,
        )
    } else {
        (px0 - 0.5, py0 - 0.5, px1 + 0.5, py1 + 0.5)
    };

    if ox1 <= ox0 || oy1 <= oy0 {
        return;
    }
    out.outer_box = [ox0, oy0, ox1, oy1];

    // Inside the safe interior (border_mix == 0, radius_alpha == 1), solid_fs_main evaluates to
    // one constant color. When a shadow is present, solid_fs_main mixes shadow.rgb/0 with color
    // by color.a (producing alpha = color.a^2 when translucent, and color itself when opaque).
    let interior_color = if has_shadow {
        let a = c[3];
        [
            sc[0] * (1.0 - a) + c[0] * a,
            sc[1] * (1.0 - a) + c[1] * a,
            sc[2] * (1.0 - a) + c[2] * a,
            a * a,
        ]
    } else {
        c
    };
    let plain_kind = if interior_color[3] >= 1.0 {
        PassKind::PlainOpaque
    } else {
        PassKind::PlainBlend
    };
    let rim_kind = if has_shadow {
        PassKind::Full
    } else if has_border {
        PassKind::Bordered
    } else {
        PassKind::Rounded
    };

    // Fast path: an integer-aligned rectangle with no radius, border or shadow has
    // rounded_box_sdf == 0 inside every pixel of [px0, px1) x [py0, py1) and >= 0.5 outside,
    // so the whole quad is a single plain fill with zero rim strips.
    if !has_shadow
        && !has_border
        && max_r <= 0.0
        && pw > 0.0
        && ph > 0.0
        && is_exact_int(px0)
        && is_exact_int(py0)
        && is_exact_int(px1)
        && is_exact_int(py1)
    {
        out.outer_box = [px0, py0, px1, py1];
        if interior_color[3] > 0.0 {
            out.push_plain(plain_kind, interior_color, [px0, py0, pw, ph]);
        }
        return;
    }

    let base_rim = Rim {
        color: c,
        pos: [px0, py0],
        scale: [pw, ph],
        border_color: bc,
        border_radius: br,
        border_width: bw,
        shadow_blur_radius: q.shadow_blur_radius * scale,
        shadow_offset: [q.shadow_offset[0] * scale, q.shadow_offset[1] * scale],
        shadow_color: sc,
        clip_rect: [0.0; 4],
    };

    // Degenerate dimensions or zero-blur shadows stay unsplit to match smoothstep behavior.
    if pw <= 0.0 || ph <= 0.0 || (has_shadow && q.shadow_blur_radius <= 0.0) {
        out.push_rim(rim_kind, base_rim, [ox0, oy0, ox1 - ox0, oy1 - oy0]);
        return;
    }

    // 1. Split off outer shadow strips strictly outside [px0 - 1, px1 + 1] x [py0 - 1, py1 + 1],
    //    where radius_alpha is guaranteed 0 and neither distance_alg is needed.
    let (rx0, ry0, rx1, ry1) = if has_shadow {
        let bx0 = (px0 - 1.0).floor().max(ox0).min(ox1);
        let bx1 = (px1 + 1.0).ceil().max(ox0).min(ox1);
        let by0 = (py0 - 1.0).floor().max(oy0).min(oy1);
        let by1 = (py1 + 1.0).ceil().max(oy0).min(oy1);
        let outer_area = (ox1 - ox0) * (oy1 - oy0);
        let core_area = (bx1 - bx0).max(0.0) * (by1 - by0).max(0.0);
        if bx0 < bx1 && by0 < by1 && outer_area - core_area >= SPLIT_MIN_AREA {
            // Top & bottom full-width strips, then left & right middle strips.
            out.push_rim(
                PassKind::ShadowOnly,
                base_rim,
                [ox0, oy0, ox1 - ox0, by0 - oy0],
            );
            out.push_rim(
                PassKind::ShadowOnly,
                base_rim,
                [ox0, by1, ox1 - ox0, oy1 - by1],
            );
            out.push_rim(
                PassKind::ShadowOnly,
                base_rim,
                [ox0, by0, bx0 - ox0, by1 - by0],
            );
            out.push_rim(
                PassKind::ShadowOnly,
                base_rim,
                [bx1, by0, ox1 - bx1, by1 - by0],
            );
            (bx0, by0, bx1, by1)
        } else {
            (ox0, oy0, ox1, oy1)
        }
    } else {
        (ox0, oy0, ox1, oy1)
    };

    // 2. Carve an integer-aligned cross interior (up to 3 non-overlapping rectangles) strictly
    //    inside the border AA fringe and corner curves.
    let edge_inset = if has_border { bw + 1.0 } else { 1.0 };
    let min_half = pw.min(ph) * 0.5;
    let outer_extent = if max_r > 0.0 {
        min_half.clamp(max_r, max_r * 1.528)
    } else {
        0.0
    };
    let inner_min_half =
        (pw - 2.0 * bw).max(0.0).min((ph - 2.0 * bw).max(0.0)) * 0.5;
    let inner_r = (max_r - bw).max(0.0);
    let inner_extent = if has_border && inner_r > 0.0 {
        inner_min_half.clamp(inner_r, inner_r * 1.528)
    } else {
        0.0
    };
    let corner_inset = outer_extent.max(bw + inner_extent) + 1.0;

    let ex0 = (px0 + edge_inset).ceil().max(rx0).min(rx1);
    let ex1 = (px1 - edge_inset).floor().max(rx0).min(rx1);
    let ey0 = (py0 + edge_inset).ceil().max(ry0).min(ry1);
    let ey1 = (py1 - edge_inset).floor().max(ry0).min(ry1);

    if ex0 < ex1 && ey0 < ey1 {
        let cx0 = (px0 + corner_inset).ceil().max(ex0).min(ex1);
        let cx1 = (px1 - corner_inset).floor().max(ex0).min(ex1);
        let cy0 = (py0 + corner_inset).ceil().max(ey0).min(ey1);
        let cy1 = (py1 - corner_inset).floor().max(ey0).min(ey1);

        if cx0 < cx1 && cy0 < cy1 {
            // Full cross interior: 3 plain rects, up to 8 rim rects across 5 horizontal bands.
            let area = (cx1 - cx0) * (cy0 - ey0)
                + (ex1 - ex0) * (cy1 - cy0)
                + (cx1 - cx0) * (ey1 - cy1);
            if area >= SPLIT_MIN_AREA {
                // Band 1: top straight edge.
                out.push_rim(
                    rim_kind,
                    base_rim,
                    [rx0, ry0, rx1 - rx0, ey0 - ry0],
                );
                // Band 2: top corners + top interior strip.
                out.push_rim(
                    rim_kind,
                    base_rim,
                    [rx0, ey0, cx0 - rx0, cy0 - ey0],
                );
                if interior_color[3] > 0.0 {
                    out.push_plain(
                        plain_kind,
                        interior_color,
                        [cx0, ey0, cx1 - cx0, cy0 - ey0],
                    );
                }
                out.push_rim(
                    rim_kind,
                    base_rim,
                    [cx1, ey0, rx1 - cx1, cy0 - ey0],
                );
                // Band 3: left/right straight edges + wide center interior.
                out.push_rim(
                    rim_kind,
                    base_rim,
                    [rx0, cy0, ex0 - rx0, cy1 - cy0],
                );
                if interior_color[3] > 0.0 {
                    out.push_plain(
                        plain_kind,
                        interior_color,
                        [ex0, cy0, ex1 - ex0, cy1 - cy0],
                    );
                }
                out.push_rim(
                    rim_kind,
                    base_rim,
                    [ex1, cy0, rx1 - ex1, cy1 - cy0],
                );
                // Band 4: bottom corners + bottom interior strip.
                out.push_rim(
                    rim_kind,
                    base_rim,
                    [rx0, cy1, cx0 - rx0, ey1 - cy1],
                );
                if interior_color[3] > 0.0 {
                    out.push_plain(
                        plain_kind,
                        interior_color,
                        [cx0, cy1, cx1 - cx0, ey1 - cy1],
                    );
                }
                out.push_rim(
                    rim_kind,
                    base_rim,
                    [cx1, cy1, rx1 - cx1, ey1 - cy1],
                );
                // Band 5: bottom straight edge.
                out.push_rim(
                    rim_kind,
                    base_rim,
                    [rx0, ey1, rx1 - rx0, ry1 - ey1],
                );
                return;
            }
        } else {
            // Pill shape: either horizontal [cx0..cx1] x [ey0..ey1] or vertical [ex0..ex1] x [cy0..cy1].
            let single_rect = if cx0 < cx1 {
                Some((cx0, ey0, cx1, ey1))
            } else if cy0 < cy1 {
                Some((ex0, cy0, ex1, cy1))
            } else {
                None
            };
            if let Some((ix0, iy0, ix1, iy1)) = single_rect {
                let area = (ix1 - ix0) * (iy1 - iy0);
                if area >= SPLIT_MIN_AREA {
                    out.push_rim(
                        rim_kind,
                        base_rim,
                        [rx0, ry0, rx1 - rx0, iy0 - ry0],
                    );
                    out.push_rim(
                        rim_kind,
                        base_rim,
                        [rx0, iy0, ix0 - rx0, iy1 - iy0],
                    );
                    if interior_color[3] > 0.0 {
                        out.push_plain(
                            plain_kind,
                            interior_color,
                            [ix0, iy0, ix1 - ix0, iy1 - iy0],
                        );
                    }
                    out.push_rim(
                        rim_kind,
                        base_rim,
                        [ix1, iy0, rx1 - ix1, iy1 - iy0],
                    );
                    out.push_rim(
                        rim_kind,
                        base_rim,
                        [rx0, iy1, rx1 - rx0, ry1 - iy1],
                    );
                    return;
                }
            }
        }
    }

    // Small quad: draw the whole core rectangle in one rim instance.
    out.push_rim(rim_kind, base_rim, [rx0, ry0, rx1 - rx0, ry1 - ry0]);
}

fn is_exact_int(v: f32) -> bool {
    v.is_finite() && v.fract() == 0.0
}

#[derive(Debug)]
pub struct Pipeline {
    plain_opaque: wgpu::RenderPipeline,
    plain_blend: wgpu::RenderPipeline,
    shadow_only: wgpu::RenderPipeline,
    rounded: wgpu::RenderPipeline,
    bordered: wgpu::RenderPipeline,
    full: wgpu::RenderPipeline,
}

impl Pipeline {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        constants_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("iced_wgpu.quad.solid.pipeline"),
                push_constant_ranges: &[],
                bind_group_layouts: &[constants_layout],
            });

        let shader =
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("iced_wgpu.quad.solid.shader"),
                source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(
                    concat!(
                        include_str!("../shader/quad.wgsl"),
                        "\n",
                        include_str!("../shader/vertex.wgsl"),
                        "\n",
                        include_str!("../shader/quad/solid.wgsl"),
                    ),
                )),
            });

        let opaque_target = [Some(wgpu::ColorTargetState {
            format,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })];
        let blend_target = quad::color_target_state(format);

        let plain_attrs = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: offset_of!(Plain, color) as u64,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: offset_of!(Plain, rect) as u64,
                shader_location: 1,
            },
        ];

        let rim_stride = size_of::<Rim>() as u64;
        let attr = |format, offset, shader_location| wgpu::VertexAttribute {
            format,
            offset: offset as u64,
            shader_location,
        };

        let a_color = attr(
            wgpu::VertexFormat::Float32x4,
            offset_of!(Rim, color),
            0,
        );
        let a_pos = attr(
            wgpu::VertexFormat::Float32x2,
            offset_of!(Rim, pos),
            1,
        );
        let a_scale = attr(
            wgpu::VertexFormat::Float32x2,
            offset_of!(Rim, scale),
            2,
        );
        let a_border_color = attr(
            wgpu::VertexFormat::Float32x4,
            offset_of!(Rim, border_color),
            3,
        );
        let a_border_radius = attr(
            wgpu::VertexFormat::Float32x4,
            offset_of!(Rim, border_radius),
            4,
        );
        let a_border_width = attr(
            wgpu::VertexFormat::Float32,
            offset_of!(Rim, border_width),
            5,
        );
        let a_shadow_color = attr(
            wgpu::VertexFormat::Float32x4,
            offset_of!(Rim, shadow_color),
            6,
        );
        let a_shadow_offset = attr(
            wgpu::VertexFormat::Float32x2,
            offset_of!(Rim, shadow_offset),
            7,
        );
        let a_shadow_blur = attr(
            wgpu::VertexFormat::Float32,
            offset_of!(Rim, shadow_blur_radius),
            8,
        );
        let a_clip = attr(
            wgpu::VertexFormat::Float32x4,
            offset_of!(Rim, clip_rect),
            9,
        );

        let build = |label,
                     vs,
                     fs,
                     stride,
                     attributes: &[wgpu::VertexAttribute],
                     targets: &[Option<wgpu::ColorTargetState>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: vs,
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: stride,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes,
                    }],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: fs,
                    targets,
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Cw,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState {
                    count: 1,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                multiview: None,
            })
        };

        let plain_stride = size_of::<Plain>() as u64;
        let plain_opaque = build(
            "iced_wgpu.quad.solid.plain_opaque",
            "plain_vs_main",
            "plain_fs_main",
            plain_stride,
            &plain_attrs,
            &opaque_target,
        );
        let plain_blend = build(
            "iced_wgpu.quad.solid.plain_blend",
            "plain_vs_main",
            "plain_fs_main",
            plain_stride,
            &plain_attrs,
            &blend_target,
        );
        let shadow_only = build(
            "iced_wgpu.quad.solid.shadow_only",
            "shadow_only_vs_main",
            "shadow_only_fs_main",
            rim_stride,
            &[
                a_pos,
                a_scale,
                a_border_radius,
                a_shadow_color,
                a_shadow_offset,
                a_shadow_blur,
                a_clip,
            ],
            &blend_target,
        );
        let rounded = build(
            "iced_wgpu.quad.solid.rounded",
            "rounded_vs_main",
            "rounded_fs_main",
            rim_stride,
            &[a_color, a_pos, a_scale, a_border_radius, a_clip],
            &blend_target,
        );
        let bordered = build(
            "iced_wgpu.quad.solid.bordered",
            "bordered_vs_main",
            "bordered_fs_main",
            rim_stride,
            &[
                a_color,
                a_pos,
                a_scale,
                a_border_color,
                a_border_radius,
                a_border_width,
                a_clip,
            ],
            &blend_target,
        );
        let full = build(
            "iced_wgpu.quad.solid.full",
            "solid_vs_main",
            "solid_fs_main",
            rim_stride,
            &[
                a_color,
                a_pos,
                a_scale,
                a_border_color,
                a_border_radius,
                a_border_width,
                a_shadow_color,
                a_shadow_offset,
                a_shadow_blur,
                a_clip,
            ],
            &blend_target,
        );

        Self {
            plain_opaque,
            plain_blend,
            shadow_only,
            rounded,
            bordered,
            full,
        }
    }

    pub(crate) fn render<'a>(
        &'a self,
        render_pass: &mut wgpu::RenderPass<'a>,
        constants: &'a wgpu::BindGroup,
        layer: &'a Layer,
        kind: PassKind,
        range: Range<usize>,
    ) {
        let (pipeline, buffer) = match kind {
            PassKind::PlainOpaque => (&self.plain_opaque, layer.plain_buffer.slice(..)),
            PassKind::PlainBlend => (&self.plain_blend, layer.plain_buffer.slice(..)),
            PassKind::ShadowOnly => (&self.shadow_only, layer.rim_buffer.slice(..)),
            PassKind::Rounded => (&self.rounded, layer.rim_buffer.slice(..)),
            PassKind::Bordered => (&self.bordered, layer.rim_buffer.slice(..)),
            PassKind::Full => (&self.full, layer.rim_buffer.slice(..)),
        };

        render_pass.set_pipeline(pipeline);
        render_pass.set_bind_group(0, constants, &[]);
        render_pass.set_vertex_buffer(0, buffer);

        crate::bench::draw(); // Homeview: counted for `--bench`.
        render_pass.draw(0..6, range.start as u32..range.end as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Color;

    fn solid_quad(
        pos: [f32; 2],
        size: [f32; 2],
        color: Color,
        radius: [f32; 4],
        bw: f32,
        border_color: Color,
        shadow_color: Color,
        shadow_offset: [f32; 2],
        shadow_blur: f32,
    ) -> Solid {
        Solid {
            color: color::pack(color),
            quad: Quad {
                position: pos,
                size,
                border_color: color::pack(border_color),
                border_radius: radius,
                border_width: bw,
                shadow_color: color::pack(shadow_color),
                shadow_offset,
                shadow_blur_radius: shadow_blur,
            },
        }
    }

    #[test]
    fn rim_and_plain_structs_keep_expected_sizes() {
        assert_eq!(size_of::<Plain>(), 32);
        assert_eq!(size_of::<Rim>(), 112);
    }

    #[test]
    fn invisible_quads_emit_nothing() {
        let q = solid_quad(
            [10.0, 20.0],
            [400.0, 80.0],
            Color::TRANSPARENT,
            [14.0; 4],
            0.0,
            Color::TRANSPARENT,
            Color::TRANSPARENT,
            [0.0, 0.0],
            0.0,
        );
        let mut plan = Decomposed::default();
        decompose_solid(&q, 1.0, &mut plan);
        assert!(plan.is_empty());
    }

    #[test]
    fn integer_plain_quads_go_straight_to_plain_without_rims() {
        let opaque = solid_quad(
            [429.0, 0.0],
            [1491.0, 1200.0],
            Color::WHITE,
            [0.0; 4],
            0.0,
            Color::TRANSPARENT,
            Color::TRANSPARENT,
            [0.0, 0.0],
            0.0,
        );
        let mut plan = Decomposed::default();
        decompose_solid(&opaque, 1.0, &mut plan);
        assert_eq!(plan.plain.len(), 1);
        assert_eq!(plan.plain[0].0, PassKind::PlainOpaque);
        assert!(plan.rim.is_empty());

        let dim = solid_quad(
            [0.0, 0.0],
            [1920.0, 1200.0],
            Color::from_rgba(0.0, 0.0, 0.0, 0.6),
            [0.0; 4],
            0.0,
            Color::TRANSPARENT,
            Color::TRANSPARENT,
            [0.0, 0.0],
            0.0,
        );
        let mut plan = Decomposed::default();
        decompose_solid(&dim, 1.0, &mut plan);
        assert_eq!(plan.plain.len(), 1);
        assert_eq!(plan.plain[0].0, PassKind::PlainBlend);
        assert!(plan.rim.is_empty());
    }

    #[test]
    fn hollow_border_quads_skip_their_transparent_interior() {
        let outline = solid_quad(
            [50.0, 50.0],
            [600.0, 400.0],
            Color::TRANSPARENT,
            [26.0; 4],
            1.0,
            Color::from_rgba(1.0, 1.0, 1.0, 0.14),
            Color::TRANSPARENT,
            [0.0, 0.0],
            0.0,
        );
        let mut plan = Decomposed::default();
        decompose_solid(&outline, 1.0, &mut plan);
        assert!(plan.plain.is_empty());
        assert!(!plan.rim.is_empty());
        assert!(plan.rim.iter().all(|(k, _)| *k == PassKind::Bordered));
        let rim_area: f32 = plan.rim.iter().map(|(_, r)| r.clip_rect[2] * r.clip_rect[3]).sum();
        assert!(rim_area < 600.0 * 400.0 * 0.15, "rim_area={rim_area}");
    }

    /// Evaluates the exact pixel grid coverage of `decompose_solid` and verifies zero gaps,
    /// zero overlaps, and that every plain pixel is strictly inside the constant interior and
    /// every shadow-only pixel is strictly outside the quad box.
    #[test]
    fn decomposed_pieces_partition_the_raster_box_with_zero_gaps_or_overlaps() {
        let cases = [
            // Home Room card (rounded, bordered, shadowed)
            solid_quad(
                [40.0, 40.0],
                [300.0, 220.0],
                Color::from_rgb(0.1, 0.1, 0.12),
                [26.0; 4],
                1.0,
                Color::from_rgba(1.0, 1.0, 1.0, 0.05),
                Color::from_rgba(0.0, 0.0, 0.0, 0.34),
                [0.0, 10.0],
                26.0,
            ),
            // Home Dock (wide pill with shadow)
            solid_quad(
                [40.0, 40.0],
                [360.0, 72.0],
                Color::from_rgb(0.12, 0.12, 0.14),
                [26.0; 4],
                1.0,
                Color::from_rgba(1.0, 1.0, 1.0, 0.14),
                Color::from_rgba(0.0, 0.0, 0.0, 0.28),
                [0.0, 8.0],
                24.0,
            ),
            // Weather translucent bordered card
            solid_quad(
                [20.0, 20.0],
                [280.0, 160.0],
                Color::from_rgba(0.1, 0.2, 0.3, 0.58),
                [18.0; 4],
                1.0,
                Color::from_rgba(1.0, 1.0, 1.0, 0.16),
                Color::TRANSPARENT,
                [0.0, 0.0],
                0.0,
            ),
            // Tall narrow pill
            solid_quad(
                [20.0, 20.0],
                [60.0, 240.0],
                Color::from_rgb(0.3, 0.3, 0.3),
                [30.0; 4],
                1.0,
                Color::WHITE,
                Color::TRANSPARENT,
                [0.0, 0.0],
                0.0,
            ),
            // Fractional plain quad
            solid_quad(
                [20.3, 20.7],
                [150.4, 100.2],
                Color::from_rgba(0.2, 0.4, 0.6, 0.8),
                [0.0; 4],
                0.0,
                Color::TRANSPARENT,
                Color::TRANSPARENT,
                [0.0, 0.0],
                0.0,
            ),
            // Asymmetric radii
            solid_quad(
                [20.0, 20.0],
                [200.0, 160.0],
                Color::WHITE,
                [0.0, 24.0, 10.0, 30.0],
                1.5,
                Color::BLACK,
                Color::TRANSPARENT,
                [0.0, 0.0],
                0.0,
            ),
            // Small badge (below split threshold)
            solid_quad(
                [20.0, 20.0],
                [24.0, 24.0],
                Color::WHITE,
                [12.0; 4],
                0.0,
                Color::TRANSPARENT,
                Color::TRANSPARENT,
                [0.0, 0.0],
                0.0,
            ),
        ];

        for (idx, case) in cases.iter().enumerate() {
            let mut plan = Decomposed::default();
            decompose_solid(case, 1.0, &mut plan);
            let [ox0, oy0, ox1, oy1] = plan.outer_box;
            let gx0 = ox0.floor() as i32 - 1;
            let gy0 = oy0.floor() as i32 - 1;
            let gx1 = ox1.ceil() as i32 + 1;
            let gy1 = oy1.ceil() as i32 + 1;

            let q = case.quad;
            for py in gy0..gy1 {
                let fy = py as f32 + 0.5;
                for px in gx0..gx1 {
                    let fx = px as f32 + 0.5;
                    let in_outer = fx >= ox0 && fx < ox1 && fy >= oy0 && fy < oy1;
                    let mut hits = 0usize;
                    for &(_, p) in &plan.plain {
                        let [rx, ry, rw, rh] = p.rect;
                        if fx >= rx && fx < rx + rw && fy >= ry && fy < ry + rh {
                            hits += 1;
                            // Must be strictly inside the quad box (or on exact int plain box).
                            assert!(
                                fx >= q.position[0]
                                    && fx <= q.position[0] + q.size[0]
                                    && fy >= q.position[1]
                                    && fy <= q.position[1] + q.size[1],
                                "case {idx}: plain hit outside quad at ({fx},{fy})"
                            );
                        }
                    }
                    for &(kind, r) in &plan.rim {
                        let [rx, ry, rw, rh] = r.clip_rect;
                        if fx >= rx && fx < rx + rw && fy >= ry && fy < ry + rh {
                            hits += 1;
                            if kind == PassKind::ShadowOnly {
                                let outside = fx <= q.position[0] - 0.5
                                    || fx >= q.position[0] + q.size[0] + 0.5
                                    || fy <= q.position[1] - 0.5
                                    || fy >= q.position[1] + q.size[1] + 0.5;
                                assert!(
                                    outside,
                                    "case {idx}: shadow_only inside quad box at ({fx},{fy})"
                                );
                            }
                        }
                    }
                    let expected = usize::from(in_outer);
                    assert_eq!(
                        hits, expected,
                        "case {idx}: pixel ({px},{py}) expected {expected} hits, got {hits}"
                    );
                }
            }
        }
    }

    #[test]
    fn overlapping_quads_never_reorder_while_disjoint_quads_batch_together() {
        let a = solid_quad(
            [0.0, 0.0],
            [200.0, 200.0],
            Color::WHITE,
            [20.0; 4],
            1.0,
            Color::BLACK,
            Color::TRANSPARENT,
            [0.0, 0.0],
            0.0,
        );
        // Disjoint from `a`: should batch into the same PlainOpaque + Bordered draws.
        let b = solid_quad(
            [300.0, 0.0],
            [200.0, 200.0],
            Color::WHITE,
            [20.0; 4],
            1.0,
            Color::BLACK,
            Color::TRANSPARENT,
            [0.0, 0.0],
            0.0,
        );
        // Overlaps `a`: must flush `a` and `b` before drawing `c`.
        let c = solid_quad(
            [50.0, 50.0],
            [100.0, 100.0],
            Color::from_rgba(1.0, 0.0, 0.0, 0.5),
            [0.0; 4],
            0.0,
            Color::TRANSPARENT,
            Color::TRANSPARENT,
            [0.0, 0.0],
            0.0,
        );

        let mut plain_cpu = Vec::new();
        let mut rim_cpu = Vec::new();
        let mut pending_plain: [Vec<Plain>; 2] = [Vec::new(), Vec::new()];
        let mut pending_rim: [Vec<Rim>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        let mut pending_boxes: Vec<([f32; 4], Option<PassKind>)> = Vec::new();
        let mut draws = Vec::new();

        let flush = |plain_cpu: &mut Vec<Plain>,
                     rim_cpu: &mut Vec<Rim>,
                     pending_plain: &mut [Vec<Plain>; 2],
                     pending_rim: &mut [Vec<Rim>; 4],
                     pending_boxes: &mut Vec<([f32; 4], Option<PassKind>)>,
                     draws: &mut Vec<Draw>| {
            for kind in PassKind::ALL {
                match kind {
                    PassKind::PlainOpaque | PassKind::PlainBlend => {
                        let bucket = &mut pending_plain[kind.index()];
                        if !bucket.is_empty() {
                            let start = plain_cpu.len();
                            plain_cpu.append(bucket);
                            push_solid_draw(draws, kind, start..plain_cpu.len());
                        }
                    }
                    _ => {
                        let bucket = &mut pending_rim[kind.index() - 2];
                        if !bucket.is_empty() {
                            let start = rim_cpu.len();
                            rim_cpu.append(bucket);
                            push_solid_draw(draws, kind, start..rim_cpu.len());
                        }
                    }
                }
            }
            pending_boxes.clear();
        };

        for s in [&a, &b, &c] {
            let mut plan = Decomposed::default();
            decompose_solid(s, 1.0, &mut plan);
            let single = plan.single_kind();
            if pending_boxes.iter().any(|&(pb, ps)| {
                boxes_overlap(pb, plan.outer_box) && !(ps.is_some() && ps == single)
            }) {
                flush(
                    &mut plain_cpu,
                    &mut rim_cpu,
                    &mut pending_plain,
                    &mut pending_rim,
                    &mut pending_boxes,
                    &mut draws,
                );
            }
            for (k, p) in plan.plain {
                pending_plain[k.index()].push(p);
            }
            for (k, r) in plan.rim {
                pending_rim[k.index() - 2].push(r);
            }
            pending_boxes.push((plan.outer_box, single));
        }
        flush(
            &mut plain_cpu,
            &mut rim_cpu,
            &mut pending_plain,
            &mut pending_rim,
            &mut pending_boxes,
            &mut draws,
        );

        // `a` and `b` batched into 1 PlainOpaque draw + 1 Bordered draw, then `c` as PlainBlend.
        assert_eq!(draws.len(), 3, "{draws:?}");
        assert!(matches!(draws[0], Draw::Solid(PassKind::PlainOpaque, _)));
        assert!(matches!(draws[1], Draw::Solid(PassKind::Bordered, _)));
        assert!(matches!(draws[2], Draw::Solid(PassKind::PlainBlend, _)));
    }
}
