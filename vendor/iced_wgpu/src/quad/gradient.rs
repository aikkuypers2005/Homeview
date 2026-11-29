use crate::core::{self, Rectangle};
use crate::graphics::{color, gradient};
use crate::quad::{self, Draw, Quad};
use crate::Buffer;

use bytemuck::{Pod, Zeroable};
use std::mem::{offset_of, size_of};
use std::ops::Range;

/// Minimum interior area (px^2) before splitting a 2-stop gradient into interior + rim pieces.
const SPLIT_MIN_AREA: f32 = 1024.0;

/// A quad filled with interpolated colors (general up-to-8-stop GPU instance).
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Gradient {
    /// The background gradient data of the quad.
    pub gradient: gradient::Packed,

    /// The [`Quad`] data of the [`Gradient`].
    pub quad: Quad,
}

#[allow(unsafe_code)]
unsafe impl Pod for Gradient {}

#[allow(unsafe_code)]
unsafe impl Zeroable for Gradient {}

/// Homeview: a 2-stop linear gradient recorded in a `quad::Batch`, kept unpacked on the CPU
/// so `prepare` can split it into fast zero-`distance_alg` interior pieces and flat-varying
/// rim pieces.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TwoStop {
    pub color_a: [f32; 4],
    pub color_b: [f32; 4],
    pub direction: [f32; 4],
    pub offsets: [f32; 2],
    pub quad: Quad,
}

/// Homeview: one gradient entry inside a `quad::Batch`.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Entry {
    TwoStop(TwoStop),
    General(Gradient),
}

impl Entry {
    pub(crate) fn from_core(gradient: &core::Gradient, quad: Quad) -> Self {
        let bounds = Rectangle::new(quad.position.into(), quad.size.into());
        let core::Gradient::Linear(linear) = gradient;
        if let (Some(s0), Some(s1)) = (linear.stops[0], linear.stops[1]) {
            let only_two = linear.stops[2..].iter().all(Option::is_none);
            if only_two && s0.offset < s1.offset {
                let o0 = round_f16(s0.offset);
                let o1 = round_f16(s1.offset);
                let (start, end) = linear.angle.to_distance(&bounds);
                let dx = end.x - start.x;
                let dy = end.y - start.y;
                if o0 < o1 && dx * dx + dy * dy > 1e-6 {
                    return Entry::TwoStop(TwoStop {
                        color_a: color::pack(s0.color)
                            .components()
                            .map(round_f16),
                        color_b: color::pack(s1.color)
                            .components()
                            .map(round_f16),
                        direction: [start.x, start.y, end.x, end.y],
                        offsets: [o0, o1],
                        quad,
                    });
                }
            }
        }
        Entry::General(Gradient {
            gradient: gradient::pack(gradient, bounds),
            quad,
        })
    }
}

/// Homeview: GPU instance for a 2-stop gradient interior sub-rectangle (no border/corner SDF).
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
pub struct TwoStopInterior {
    pub color_a: [f32; 4],
    pub color_b: [f32; 4],
    pub direction: [f32; 4],
    pub offsets: [f32; 2],
    pub _pad: [f32; 2],
    pub clip_rect: [f32; 4],
}

/// Homeview: GPU instance for a 2-stop gradient rim sub-rectangle (pre-scaled physical coords).
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
pub struct TwoStopRim {
    pub color_a: [f32; 4],
    pub color_b: [f32; 4],
    pub direction: [f32; 4],
    pub offsets: [f32; 2],
    pub border_width: f32,
    pub _pad: f32,
    pub position_and_scale: [f32; 4],
    pub border_color: [f32; 4],
    pub border_radius: [f32; 4],
    pub clip_rect: [f32; 4],
}

/// Homeview: which gradient pipeline draws a slice of instances.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PassKind {
    TwoStopInterior,
    TwoStopRim,
    General,
}

impl PassKind {
    const ALL: [PassKind; 3] = [
        PassKind::TwoStopInterior,
        PassKind::TwoStopRim,
        PassKind::General,
    ];
}

#[derive(Debug)]
pub struct Layer {
    interior_buffer: Buffer<TwoStopInterior>,
    rim_buffer: Buffer<TwoStopRim>,
    general_buffer: Buffer<Gradient>,
    interior_cpu: Vec<TwoStopInterior>,
    rim_cpu: Vec<TwoStopRim>,
    general_cpu: Vec<Gradient>,
    pending_interior: Vec<TwoStopInterior>,
    pending_rim: Vec<TwoStopRim>,
    pending_general: Vec<Gradient>,
    pending_boxes: Vec<([f32; 4], Option<PassKind>)>,
}

impl Layer {
    pub fn new(device: &wgpu::Device) -> Self {
        let interior_buffer = Buffer::new(
            device,
            "iced_wgpu.quad.gradient.two_stop_interior",
            quad::INITIAL_INSTANCES,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );
        let rim_buffer = Buffer::new(
            device,
            "iced_wgpu.quad.gradient.two_stop_rim",
            quad::INITIAL_INSTANCES,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );
        let general_buffer = Buffer::new(
            device,
            "iced_wgpu.quad.gradient.buffer",
            quad::INITIAL_INSTANCES,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        );

        Self {
            interior_buffer,
            rim_buffer,
            general_buffer,
            interior_cpu: Vec::new(),
            rim_cpu: Vec::new(),
            general_cpu: Vec::new(),
            pending_interior: Vec::new(),
            pending_rim: Vec::new(),
            pending_general: Vec::new(),
            pending_boxes: Vec::new(),
        }
    }

    pub(crate) fn begin_frame(&mut self) {
        self.interior_cpu.clear();
        self.rim_cpu.clear();
        self.general_cpu.clear();
        self.pending_interior.clear();
        self.pending_rim.clear();
        self.pending_general.clear();
        self.pending_boxes.clear();
    }

    pub(crate) fn push(
        &mut self,
        entry: &Entry,
        scale: f32,
        draws: &mut Vec<Draw>,
    ) {
        match entry {
            Entry::TwoStop(spec) => {
                let mut plan = Decomposed::default();
                decompose_two_stop(spec, scale, &mut plan);
                if plan.is_empty() {
                    return;
                }
                let single = plan.single_kind();
                let conflict = self.pending_boxes.iter().any(|&(pb, ps)| {
                    boxes_overlap(pb, plan.outer_box)
                        && !(ps.is_some() && ps == single)
                });
                if conflict {
                    self.flush(draws);
                }
                self.pending_interior.extend(plan.interior);
                self.pending_rim.extend(plan.rim);
                self.pending_boxes.push((plan.outer_box, single));
            }
            Entry::General(grad) => {
                let q = grad.quad;
                let outer = [
                    q.position[0] * scale - 0.5,
                    q.position[1] * scale - 0.5,
                    (q.position[0] + q.size[0]) * scale + 0.5,
                    (q.position[1] + q.size[1]) * scale + 0.5,
                ];
                let conflict = self.pending_boxes.iter().any(|&(pb, ps)| {
                    boxes_overlap(pb, outer) && ps != Some(PassKind::General)
                });
                if conflict {
                    self.flush(draws);
                }
                self.pending_general.push(*grad);
                self.pending_boxes.push((outer, Some(PassKind::General)));
            }
        }
    }

    pub(crate) fn flush(&mut self, draws: &mut Vec<Draw>) {
        if self.pending_boxes.is_empty() {
            return;
        }
        for kind in PassKind::ALL {
            match kind {
                PassKind::TwoStopInterior => {
                    if !self.pending_interior.is_empty() {
                        let start = self.interior_cpu.len();
                        self.interior_cpu.append(&mut self.pending_interior);
                        push_grad_draw(
                            draws,
                            kind,
                            start..self.interior_cpu.len(),
                        );
                    }
                }
                PassKind::TwoStopRim => {
                    if !self.pending_rim.is_empty() {
                        let start = self.rim_cpu.len();
                        self.rim_cpu.append(&mut self.pending_rim);
                        push_grad_draw(draws, kind, start..self.rim_cpu.len());
                    }
                }
                PassKind::General => {
                    if !self.pending_general.is_empty() {
                        let start = self.general_cpu.len();
                        self.general_cpu.append(&mut self.pending_general);
                        push_grad_draw(
                            draws,
                            kind,
                            start..self.general_cpu.len(),
                        );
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
        if !self.interior_cpu.is_empty() {
            let _ = self
                .interior_buffer
                .resize(device, self.interior_cpu.len());
            let _ = self.interior_buffer.write(
                device,
                encoder,
                belt,
                0,
                &self.interior_cpu,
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
        if !self.general_cpu.is_empty() {
            let _ =
                self.general_buffer.resize(device, self.general_cpu.len());
            let _ = self.general_buffer.write(
                device,
                encoder,
                belt,
                0,
                &self.general_cpu,
            );
        }
    }
}

fn push_grad_draw(draws: &mut Vec<Draw>, kind: PassKind, range: Range<usize>) {
    if let Some(Draw::Gradient(prev_kind, prev_range)) = draws.last_mut() {
        if *prev_kind == kind && prev_range.end == range.start {
            prev_range.end = range.end;
            return;
        }
    }
    draws.push(Draw::Gradient(kind, range));
}

fn boxes_overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn is_exact_int(v: f32) -> bool {
    v.is_finite() && v.fract() == 0.0
}

/// Rounds a finite `f32` to IEEE-754 binary16 precision (round-to-nearest-even) and back,
/// matching `iced_graphics::gradient::pack` so 2-stop gradients stay pixel-identical to the
/// general gradient shader.
fn round_f16(v: f32) -> f32 {
    if !v.is_finite() || v == 0.0 {
        return v;
    }
    let bits = v.to_bits();
    let sign = bits & 0x8000_0000;
    let abs_bits = bits & 0x7FFF_FFFF;
    let exp = ((abs_bits >> 23) as i32) - 127;
    if exp > 15 {
        return v;
    }
    if exp >= -14 {
        let low = abs_bits & 0x1FFF;
        let lsb = (abs_bits >> 13) & 1;
        let inc = if low > 0x1000 || (low == 0x1000 && lsb == 1) {
            0x2000
        } else {
            0
        };
        return f32::from_bits(sign | ((abs_bits & !0x1FFF) + inc));
    }
    if exp < -25 {
        return f32::from_bits(sign);
    }
    let shift = (-14 - exp) as u32;
    let full = (1u32 << 23) | (abs_bits & 0x007F_FFFF);
    let drop = 13 + shift;
    let half = 1u32 << (drop - 1);
    let mask = (1u32 << drop) - 1;
    let low = full & mask;
    let q = full >> drop;
    let rounded = if low > half || (low == half && (q & 1) == 1) {
        q + 1
    } else {
        q
    };
    let val = (rounded as f32) * (1.0 / 16_777_216.0);
    if sign != 0 {
        -val
    } else {
        val
    }
}

#[derive(Default)]
struct Decomposed {
    outer_box: [f32; 4],
    interior: Vec<TwoStopInterior>,
    rim: Vec<TwoStopRim>,
}

impl Decomposed {
    fn is_empty(&self) -> bool {
        self.interior.is_empty() && self.rim.is_empty()
    }

    fn single_kind(&self) -> Option<PassKind> {
        match (!self.interior.is_empty(), !self.rim.is_empty()) {
            (true, false) => Some(PassKind::TwoStopInterior),
            (false, true) => Some(PassKind::TwoStopRim),
            _ => None,
        }
    }

    fn push_interior(&mut self, mut base: TwoStopInterior, rect: [f32; 4]) {
        if rect[2] > 0.0 && rect[3] > 0.0 {
            base.clip_rect = rect;
            self.interior.push(base);
        }
    }

    fn push_rim(&mut self, mut base: TwoStopRim, rect: [f32; 4]) {
        if rect[2] > 0.0 && rect[3] > 0.0 {
            base.clip_rect = rect;
            self.rim.push(base);
        }
    }
}

/// Decomposes a 2-stop linear gradient quad into an integer-aligned cross-interior (drawn
/// without `distance_alg`) and disjoint rim pieces covering the exact raster region.
fn decompose_two_stop(spec: &TwoStop, scale: f32, out: &mut Decomposed) {
    let q = spec.quad;
    let px0 = q.position[0] * scale;
    let py0 = q.position[1] * scale;
    let pw = q.size[0] * scale;
    let ph = q.size[1] * scale;
    let px1 = px0 + pw;
    let py1 = py0 + ph;

    let ox0 = px0 - 0.5;
    let oy0 = py0 - 0.5;
    let ox1 = px1 + 0.5;
    let oy1 = py1 + 0.5;
    if ox1 <= ox0 || oy1 <= oy0 {
        return;
    }
    out.outer_box = [ox0, oy0, ox1, oy1];

    let has_border = q.border_width > 0.0;
    let bw = if has_border {
        q.border_width * scale
    } else {
        0.0
    };
    let min_br = q.size[0].min(q.size[1]) * 0.5;
    let br = [
        q.border_radius[0].min(min_br) * scale,
        q.border_radius[1].min(min_br) * scale,
        q.border_radius[2].min(min_br) * scale,
        q.border_radius[3].min(min_br) * scale,
    ];
    let max_r = br[0].max(br[1]).max(br[2]).max(br[3]);

    let direction = [
        spec.direction[0] * scale,
        spec.direction[1] * scale,
        spec.direction[2] * scale,
        spec.direction[3] * scale,
    ];

    let base_interior = TwoStopInterior {
        color_a: spec.color_a,
        color_b: spec.color_b,
        direction,
        offsets: spec.offsets,
        _pad: [0.0; 2],
        clip_rect: [0.0; 4],
    };

    // Fast path: integer-aligned rectangle with no border or rounded corners.
    if !has_border
        && max_r <= 0.0
        && pw > 0.0
        && ph > 0.0
        && is_exact_int(px0)
        && is_exact_int(py0)
        && is_exact_int(px1)
        && is_exact_int(py1)
    {
        out.outer_box = [px0, py0, px1, py1];
        out.push_interior(base_interior, [px0, py0, pw, ph]);
        return;
    }

    let base_rim = TwoStopRim {
        color_a: spec.color_a,
        color_b: spec.color_b,
        direction,
        offsets: spec.offsets,
        border_width: bw,
        _pad: 0.0,
        position_and_scale: [px0, py0, pw, ph],
        border_color: q.border_color.components(),
        border_radius: br,
        clip_rect: [0.0; 4],
    };

    if pw <= 0.0 || ph <= 0.0 {
        out.push_rim(base_rim, [ox0, oy0, ox1 - ox0, oy1 - oy0]);
        return;
    }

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

    let ex0 = (px0 + edge_inset).ceil().max(ox0).min(ox1);
    let ex1 = (px1 - edge_inset).floor().max(ox0).min(ox1);
    let ey0 = (py0 + edge_inset).ceil().max(oy0).min(oy1);
    let ey1 = (py1 - edge_inset).floor().max(oy0).min(oy1);

    if ex0 < ex1 && ey0 < ey1 {
        let cx0 = (px0 + corner_inset).ceil().max(ex0).min(ex1);
        let cx1 = (px1 - corner_inset).floor().max(ex0).min(ex1);
        let cy0 = (py0 + corner_inset).ceil().max(ey0).min(ey1);
        let cy1 = (py1 - corner_inset).floor().max(ey0).min(ey1);

        if cx0 < cx1 && cy0 < cy1 {
            let area = (cx1 - cx0) * (cy0 - ey0)
                + (ex1 - ex0) * (cy1 - cy0)
                + (cx1 - cx0) * (ey1 - cy1);
            if area >= SPLIT_MIN_AREA {
                out.push_rim(base_rim, [ox0, oy0, ox1 - ox0, ey0 - oy0]);
                out.push_rim(base_rim, [ox0, ey0, cx0 - ox0, cy0 - ey0]);
                out.push_interior(
                    base_interior,
                    [cx0, ey0, cx1 - cx0, cy0 - ey0],
                );
                out.push_rim(base_rim, [cx1, ey0, ox1 - cx1, cy0 - ey0]);
                out.push_rim(base_rim, [ox0, cy0, ex0 - ox0, cy1 - cy0]);
                out.push_interior(
                    base_interior,
                    [ex0, cy0, ex1 - ex0, cy1 - cy0],
                );
                out.push_rim(base_rim, [ex1, cy0, ox1 - ex1, cy1 - cy0]);
                out.push_rim(base_rim, [ox0, cy1, cx0 - ox0, ey1 - cy1]);
                out.push_interior(
                    base_interior,
                    [cx0, cy1, cx1 - cx0, ey1 - cy1],
                );
                out.push_rim(base_rim, [cx1, cy1, ox1 - cx1, ey1 - cy1]);
                out.push_rim(base_rim, [ox0, ey1, ox1 - ox0, oy1 - ey1]);
                return;
            }
        } else {
            let single = if cx0 < cx1 {
                Some((cx0, ey0, cx1, ey1))
            } else if cy0 < cy1 {
                Some((ex0, cy0, ex1, cy1))
            } else {
                None
            };
            if let Some((ix0, iy0, ix1, iy1)) = single {
                if (ix1 - ix0) * (iy1 - iy0) >= SPLIT_MIN_AREA {
                    out.push_rim(base_rim, [ox0, oy0, ox1 - ox0, iy0 - oy0]);
                    out.push_rim(base_rim, [ox0, iy0, ix0 - ox0, iy1 - iy0]);
                    out.push_interior(
                        base_interior,
                        [ix0, iy0, ix1 - ix0, iy1 - iy0],
                    );
                    out.push_rim(base_rim, [ix1, iy0, ox1 - ix1, iy1 - iy0]);
                    out.push_rim(base_rim, [ox0, iy1, ox1 - ox0, oy1 - iy1]);
                    return;
                }
            }
        }
    }

    out.push_rim(base_rim, [ox0, oy0, ox1 - ox0, oy1 - oy0]);
}

#[derive(Debug)]
pub struct Pipeline {
    #[cfg(not(target_arch = "wasm32"))]
    two_stop_interior: wgpu::RenderPipeline,
    #[cfg(not(target_arch = "wasm32"))]
    two_stop_rim: wgpu::RenderPipeline,
    #[cfg(not(target_arch = "wasm32"))]
    general: wgpu::RenderPipeline,
}

impl Pipeline {
    #[allow(unused_variables)]
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        constants_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let layout = device.create_pipeline_layout(
                &wgpu::PipelineLayoutDescriptor {
                    label: Some("iced_wgpu.quad.gradient.pipeline"),
                    push_constant_ranges: &[],
                    bind_group_layouts: &[constants_layout],
                },
            );

            let shader =
                device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("iced_wgpu.quad.gradient.shader"),
                    source: wgpu::ShaderSource::Wgsl(
                        std::borrow::Cow::Borrowed(
                            if color::GAMMA_CORRECTION {
                                concat!(
                                    include_str!("../shader/quad.wgsl"),
                                    "\n",
                                    include_str!("../shader/vertex.wgsl"),
                                    "\n",
                                    include_str!(
                                        "../shader/quad/gradient.wgsl"
                                    ),
                                    "\n",
                                    include_str!("../shader/color/oklab.wgsl")
                                )
                            } else {
                                concat!(
                                    include_str!("../shader/quad.wgsl"),
                                    "\n",
                                    include_str!("../shader/vertex.wgsl"),
                                    "\n",
                                    include_str!(
                                        "../shader/quad/gradient.wgsl"
                                    ),
                                    "\n",
                                    include_str!(
                                        "../shader/color/linear_rgb.wgsl"
                                    )
                                )
                            },
                        ),
                    ),
                });

            let blend_target = quad::color_target_state(format);

            let attr = |format, offset, shader_location| wgpu::VertexAttribute {
                format,
                offset: offset as u64,
                shader_location,
            };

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

            let interior_attrs = [
                attr(
                    wgpu::VertexFormat::Float32x4,
                    offset_of!(TwoStopInterior, color_a),
                    0,
                ),
                attr(
                    wgpu::VertexFormat::Float32x4,
                    offset_of!(TwoStopInterior, color_b),
                    1,
                ),
                attr(
                    wgpu::VertexFormat::Float32x4,
                    offset_of!(TwoStopInterior, direction),
                    2,
                ),
                attr(
                    wgpu::VertexFormat::Float32x2,
                    offset_of!(TwoStopInterior, offsets),
                    3,
                ),
                attr(
                    wgpu::VertexFormat::Float32x4,
                    offset_of!(TwoStopInterior, clip_rect),
                    4,
                ),
            ];
            let rim_attrs = [
                attr(
                    wgpu::VertexFormat::Float32x4,
                    offset_of!(TwoStopRim, color_a),
                    0,
                ),
                attr(
                    wgpu::VertexFormat::Float32x4,
                    offset_of!(TwoStopRim, color_b),
                    1,
                ),
                attr(
                    wgpu::VertexFormat::Float32x4,
                    offset_of!(TwoStopRim, direction),
                    2,
                ),
                attr(
                    wgpu::VertexFormat::Float32x2,
                    offset_of!(TwoStopRim, offsets),
                    3,
                ),
                attr(
                    wgpu::VertexFormat::Float32,
                    offset_of!(TwoStopRim, border_width),
                    4,
                ),
                attr(
                    wgpu::VertexFormat::Float32x4,
                    offset_of!(TwoStopRim, position_and_scale),
                    5,
                ),
                attr(
                    wgpu::VertexFormat::Float32x4,
                    offset_of!(TwoStopRim, border_color),
                    6,
                ),
                attr(
                    wgpu::VertexFormat::Float32x4,
                    offset_of!(TwoStopRim, border_radius),
                    7,
                ),
                attr(
                    wgpu::VertexFormat::Float32x4,
                    offset_of!(TwoStopRim, clip_rect),
                    8,
                ),
            ];

            let two_stop_interior = build(
                "iced_wgpu.quad.gradient.two_stop_interior",
                "grad2_interior_vs_main",
                "grad2_interior_fs_main",
                size_of::<TwoStopInterior>() as u64,
                &interior_attrs,
                &blend_target,
            );
            let two_stop_rim = build(
                "iced_wgpu.quad.gradient.two_stop_rim",
                "grad2_rim_vs_main",
                "grad2_rim_fs_main",
                size_of::<TwoStopRim>() as u64,
                &rim_attrs,
                &blend_target,
            );
            let general = build(
                "iced_wgpu.quad.gradient.pipeline",
                "gradient_vs_main",
                "gradient_fs_main",
                size_of::<Gradient>() as u64,
                &wgpu::vertex_attr_array!(
                    // Colors 1-2
                    0 => Uint32x4,
                    // Colors 3-4
                    1 => Uint32x4,
                    // Colors 5-6
                    2 => Uint32x4,
                    // Colors 7-8
                    3 => Uint32x4,
                    // Offsets 1-8
                    4 => Uint32x4,
                    // Direction
                    5 => Float32x4,
                    // Position & Scale
                    6 => Float32x4,
                    // Border color
                    7 => Float32x4,
                    // Border radius
                    8 => Float32x4,
                    // Border width
                    9 => Float32
                ),
                &blend_target,
            );

            Self {
                two_stop_interior,
                two_stop_rim,
                general,
            }
        }

        #[cfg(target_arch = "wasm32")]
        Self {}
    }

    #[allow(unused_variables)]
    pub(crate) fn render<'a>(
        &'a self,
        render_pass: &mut wgpu::RenderPass<'a>,
        constants: &'a wgpu::BindGroup,
        layer: &'a Layer,
        kind: PassKind,
        range: Range<usize>,
    ) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (pipeline, buffer) = match kind {
                PassKind::TwoStopInterior => (
                    &self.two_stop_interior,
                    layer.interior_buffer.slice(..),
                ),
                PassKind::TwoStopRim => {
                    (&self.two_stop_rim, layer.rim_buffer.slice(..))
                }
                PassKind::General => {
                    (&self.general, layer.general_buffer.slice(..))
                }
            };

            render_pass.set_pipeline(pipeline);
            render_pass.set_bind_group(0, constants, &[]);
            render_pass.set_vertex_buffer(0, buffer);

            crate::bench::draw(); // Homeview: counted for `--bench`.
            render_pass.draw(0..6, range.start as u32..range.end as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Color, Radians};

    fn weather_card_gradient() -> Entry {
        let g = core::Gradient::Linear(
            core::gradient::Linear::new(Radians(std::f32::consts::PI))
                .add_stop(0.0, Color::from_rgb(0.15, 0.35, 0.65))
                .add_stop(1.0, Color::from_rgb(0.08, 0.18, 0.38)),
        );
        let q = Quad {
            position: [48.0, 112.0],
            size: [900.0, 464.0],
            border_color: color::pack(Color::from_rgba(1.0, 1.0, 1.0, 0.14)),
            border_radius: [26.0; 4],
            border_width: 1.0,
            shadow_color: color::pack(Color::TRANSPARENT),
            shadow_offset: [0.0, 0.0],
            shadow_blur_radius: 0.0,
        };
        Entry::from_core(&g, q)
    }

    #[test]
    fn two_stop_linear_gradient_takes_the_fast_path_and_three_stop_stays_general()
    {
        assert!(matches!(weather_card_gradient(), Entry::TwoStop(_)));

        let g3 = core::Gradient::Linear(
            core::gradient::Linear::new(Radians(0.0))
                .add_stop(0.0, Color::BLACK)
                .add_stop(0.5, Color::WHITE)
                .add_stop(1.0, Color::BLACK),
        );
        let q = Quad {
            position: [0.0, 0.0],
            size: [100.0, 100.0],
            border_color: color::pack(Color::TRANSPARENT),
            border_radius: [0.0; 4],
            border_width: 0.0,
            shadow_color: color::pack(Color::TRANSPARENT),
            shadow_offset: [0.0, 0.0],
            shadow_blur_radius: 0.0,
        };
        assert!(matches!(Entry::from_core(&g3, q), Entry::General(_)));
    }

    #[test]
    fn two_stop_gradient_decomposition_partitions_the_raster_box_exactly() {
        let Entry::TwoStop(spec) = weather_card_gradient() else {
            panic!("expected TwoStop");
        };
        let mut plan = Decomposed::default();
        decompose_two_stop(&spec, 1.0, &mut plan);
        assert_eq!(plan.interior.len(), 3);

        let [ox0, oy0, ox1, oy1] = plan.outer_box;
        let interior_area: f32 = plan
            .interior
            .iter()
            .map(|i| i.clip_rect[2] * i.clip_rect[3])
            .sum();
        let rim_area: f32 = plan
            .rim
            .iter()
            .map(|r| r.clip_rect[2] * r.clip_rect[3])
            .sum();
        assert!(
            ((interior_area + rim_area) - (ox1 - ox0) * (oy1 - oy0)).abs()
                < 1.0,
            "interior={interior_area} rim={rim_area}"
        );
        // More than 80% of the Home weather card moves to the zero-SDF interior shader.
        assert!(interior_area > 0.80 * (ox1 - ox0) * (oy1 - oy0));

        // Sample pixel grid around the top-left corner and straight edge for zero gaps/overlaps.
        for py in 111..170 {
            let fy = py as f32 + 0.5;
            for px in 47..110 {
                let fx = px as f32 + 0.5;
                let expected =
                    usize::from(fx >= ox0 && fx < ox1 && fy >= oy0 && fy < oy1);
                let mut hits = 0usize;
                for i in &plan.interior {
                    let [rx, ry, rw, rh] = i.clip_rect;
                    if fx >= rx && fx < rx + rw && fy >= ry && fy < ry + rh {
                        hits += 1;
                    }
                }
                for r in &plan.rim {
                    let [rx, ry, rw, rh] = r.clip_rect;
                    if fx >= rx && fx < rx + rw && fy >= ry && fy < ry + rh {
                        hits += 1;
                    }
                }
                assert_eq!(hits, expected, "pixel ({px},{py})");
            }
        }
    }

    #[test]
    fn round_f16_matches_binary16_normals_subnormals_and_ties() {
        assert_eq!(round_f16(0.0), 0.0);
        assert_eq!(round_f16(1.0), 1.0);
        assert_eq!(round_f16(0.5), 0.5);
        // Nearest-even tie at 1.0 + 2^-11 rounds to even (1.0), 1.0 + 3*2^-11 rounds up.
        assert_eq!(round_f16(1.0 + 1.0 / 2048.0), 1.0);
        assert_eq!(round_f16(1.0 + 3.0 / 2048.0), 1.0 + 2.0 / 1024.0);
        // Subnormal quantum 2^-24: exact half rounds to even 0, strictly above rounds to 2^-24.
        let quantum = 1.0 / 16_777_216.0;
        assert_eq!(round_f16(quantum * 0.5), 0.0);
        assert_eq!(round_f16(quantum * 0.6), quantum);
        assert_eq!(round_f16(quantum * 1.5), quantum * 2.0);
        assert_eq!(round_f16(quantum * 1024.0), 1.0 / 16384.0);
    }
}
