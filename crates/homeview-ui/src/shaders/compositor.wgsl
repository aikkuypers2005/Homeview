// Draws one picture (a snapshot kept on the graphics chip) into a rectangle.
//
// Each job has its own small fragment entry point instead of one branching uber-shader:
// on the Raspberry Pi's V3D 4.2 chip, register pressure from blur and rounded-corner code
// slows down even plain copies.
//   fs_copy_opaque   plain opaque copy, no mask or colour adjustment
//   fs_copy_wash     unmasked copy with a colour wash and opacity
//   fs_copy_rounded  copy with rounded corners (or fractional edge AA) and opacity
//   fs_copy_graded   copy with saturation change, wash, opacity and optional mask
//   fs_shadow        soft shadow around a rounded rectangle (does not sample `picture`)
//   fs_blur          nine-tap Gaussian blur along one axis (in five bilinear fetches)

struct Params {
    // Destination rectangle in clip space: left, top, right, bottom.
    dest: vec4<f32>,
    // Source rectangle in texture coordinates: left, top, right, bottom.
    src: vec4<f32>,
    // Destination size in pixels (x, y), corner radius in pixels, opacity.
    shape: vec4<f32>,
    // Colour to wash towards (rgb) and how far (a). For shadow: colour (rgb) and spread (a).
    wash: vec4<f32>,
    // Unused (x), saturation (y), blur step in texture coordinates (z, w).
    extra: vec4<f32>,
};

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var picture_sampler: sampler;
@group(1) @binding(0) var<uniform> params: Params;

struct UvOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

struct LocalOutput {
    @builtin(position) position: vec4<f32>,
    // Position inside the destination rectangle, in pixels.
    @location(0) local: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    // Position inside the destination rectangle, in pixels.
    @location(1) local: vec2<f32>,
};

fn unit_corner(index: u32) -> vec2<f32> {
    // Two triangles covering the unit square.
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    return corners[index];
}

fn dest_position(corner: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(
        mix(params.dest.x, params.dest.z, corner.x),
        mix(params.dest.y, params.dest.w, corner.y),
        0.0,
        1.0,
    );
}

fn src_uv(corner: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(
        mix(params.src.x, params.src.z, corner.x),
        mix(params.src.y, params.src.w, corner.y),
    );
}

@vertex
fn vs_uv(@builtin(vertex_index) index: u32) -> UvOutput {
    let corner = unit_corner(index);
    var out: UvOutput;
    out.position = dest_position(corner);
    out.uv = src_uv(corner);
    return out;
}

@vertex
fn vs_local(@builtin(vertex_index) index: u32) -> LocalOutput {
    let corner = unit_corner(index);
    var out: LocalOutput;
    out.position = dest_position(corner);
    out.local = corner * params.shape.xy;
    return out;
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let corner = unit_corner(index);
    var out: VertexOutput;
    out.position = dest_position(corner);
    out.uv = src_uv(corner);
    out.local = corner * params.shape.xy;
    return out;
}

// Distance from `point` to the edge of a rounded rectangle of `size`; negative inside. The
// corners follow Apple's continuous curve, the same one the renderer draws for every panel
// and button (see `distance_alg` in vendor/iced_wgpu/src/shader/quad.wgsl).
fn rounded_distance(point: vec2<f32>, size: vec2<f32>, radius: f32) -> f32 {
    let half = size * 0.5;
    let shorter = min(half.x, half.y);
    let r = min(radius, shorter);
    if r <= 0.0 {
        let outside = abs(point - half) - half;
        return max(outside.x, outside.y);
    }
    let extent = min(r * 1.528, shorter);
    let q = abs(point - half) - (half - vec2<f32>(extent, extent));
    let corner = max(q, vec2<f32>(0.0, 0.0));
    // Away from the corners (most of a card) both parts are zero, and the curve below then
    // gives exactly zero too: pow(0, p) is 0 for the positive powers used here. Skipping it
    // there gives the same number without three powers and a logarithm per point, which
    // are dear on the Raspberry Pi's chip.
    var along = 0.0;
    if corner.x > 0.0 || corner.y > 0.0 {
        let power = -0.6931472 / log(1.0 - 0.2928932 * r / extent);
        along = pow(pow(corner.x, power) + pow(corner.y, power), 1.0 / power);
    }
    return along + min(max(q.x, q.y), 0.0) - extent;
}

@fragment
fn fs_copy_opaque(in: UvOutput) -> @location(0) vec4<f32> {
    let colour = textureSample(picture, picture_sampler, in.uv).rgb;
    return vec4<f32>(colour, 1.0);
}

@fragment
fn fs_copy_wash(in: UvOutput) -> @location(0) vec4<f32> {
    let colour = mix(
        textureSample(picture, picture_sampler, in.uv).rgb,
        params.wash.rgb,
        params.wash.a,
    );
    return vec4<f32>(colour, params.shape.w);
}

@fragment
fn fs_copy_rounded(in: VertexOutput) -> @location(0) vec4<f32> {
    let colour = textureSample(picture, picture_sampler, in.uv).rgb;
    let d = rounded_distance(in.local, params.shape.xy, params.shape.z);
    let coverage = clamp(0.5 - d, 0.0, 1.0);
    return vec4<f32>(colour, params.shape.w * coverage);
}

@fragment
fn fs_copy_graded(in: VertexOutput) -> @location(0) vec4<f32> {
    var colour = textureSample(picture, picture_sampler, in.uv).rgb;
    let grey = dot(colour, vec3<f32>(0.2126, 0.7152, 0.0722));
    colour = max(
        mix(vec3<f32>(grey, grey, grey), colour, params.extra.y),
        vec3<f32>(0.0, 0.0, 0.0),
    );
    colour = mix(colour, params.wash.rgb, params.wash.a);

    // A negative radius means the rectangle is drawn whole, with no rounded mask.
    var coverage = 1.0;
    if params.shape.z >= 0.0 {
        let d = rounded_distance(in.local, params.shape.xy, params.shape.z);
        coverage = clamp(0.5 - d, 0.0, 1.0);
    }
    return vec4<f32>(colour, params.shape.w * coverage);
}

@fragment
fn fs_shadow(in: LocalOutput) -> @location(0) vec4<f32> {
    // `shape` describes the whole quad; the casting rectangle sits inside it, inset by the
    // blur distance carried in `wash.a`.
    let blur = max(params.wash.a, 0.001);
    let inner = params.shape.xy - vec2<f32>(2.0 * blur, 2.0 * blur);
    let d = rounded_distance(in.local - vec2<f32>(blur, blur), inner, params.shape.z);
    let falloff = 1.0 - smoothstep(-blur * 0.5, blur, d);
    return vec4<f32>(params.wash.rgb, params.shape.w * falloff * falloff);
}

@fragment
fn fs_blur(in: UvOutput) -> @location(0) vec4<f32> {
    // Nine-tap Gaussian along `extra.zw`, done in five fetches by sampling between texels.
    let step = params.extra.zw;
    var colour = textureSample(picture, picture_sampler, in.uv) * 0.2270270270;
    colour += textureSample(picture, picture_sampler, in.uv + step * 1.3846153846) * 0.3162162162;
    colour += textureSample(picture, picture_sampler, in.uv - step * 1.3846153846) * 0.3162162162;
    colour += textureSample(picture, picture_sampler, in.uv + step * 3.2307692308) * 0.0702702703;
    colour += textureSample(picture, picture_sampler, in.uv - step * 3.2307692308) * 0.0702702703;
    return vec4<f32>(colour.rgb, 1.0);
}
