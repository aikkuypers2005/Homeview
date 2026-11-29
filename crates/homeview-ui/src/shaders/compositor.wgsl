// Draws one picture (a snapshot kept on the graphics chip) into a rectangle.
//
// The same shader serves four jobs, chosen by `mode`:
//   0  copy the picture, with opacity, rounded corners, a colour wash and a saturation change
//   1  blur the picture along one axis (used twice, across then down)
//   2  draw a soft shadow for a rounded rectangle (the picture is not used)

struct Params {
    // Destination rectangle in clip space: left, top, right, bottom.
    dest: vec4<f32>,
    // Source rectangle in texture coordinates: left, top, right, bottom.
    src: vec4<f32>,
    // Destination size in pixels (x, y), corner radius in pixels, opacity.
    shape: vec4<f32>,
    // Colour to wash towards (rgb) and how far (a).
    wash: vec4<f32>,
    // mode, saturation, blur step in texture coordinates (x, y).
    extra: vec4<f32>,
};

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var picture_sampler: sampler;
@group(1) @binding(0) var<uniform> params: Params;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    // Position inside the destination rectangle, in pixels.
    @location(1) local: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    // Two triangles covering the unit square.
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let corner = corners[index];
    var out: VertexOutput;
    out.position = vec4<f32>(
        mix(params.dest.x, params.dest.z, corner.x),
        mix(params.dest.y, params.dest.w, corner.y),
        0.0,
        1.0,
    );
    out.uv = vec2<f32>(
        mix(params.src.x, params.src.z, corner.x),
        mix(params.src.y, params.src.w, corner.y),
    );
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
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let mode = params.extra.x;

    if mode > 1.5 {
        // Shadow. `shape` describes the whole quad; the casting rectangle sits inside it,
        // inset by the blur distance carried in `wash.a`.
        let blur = max(params.wash.a, 0.001);
        let inner = params.shape.xy - vec2<f32>(2.0 * blur, 2.0 * blur);
        let d = rounded_distance(in.local - vec2<f32>(blur, blur), inner, params.shape.z);
        let falloff = 1.0 - smoothstep(-blur * 0.5, blur, d);
        return vec4<f32>(params.wash.rgb, params.shape.w * falloff * falloff);
    }

    if mode > 0.5 {
        // Nine-tap Gaussian along `extra.zw`, done in five fetches by sampling between texels.
        let step = params.extra.zw;
        var colour = textureSample(picture, picture_sampler, in.uv) * 0.2270270270;
        colour += textureSample(picture, picture_sampler, in.uv + step * 1.3846153846) * 0.3162162162;
        colour += textureSample(picture, picture_sampler, in.uv - step * 1.3846153846) * 0.3162162162;
        colour += textureSample(picture, picture_sampler, in.uv + step * 3.2307692308) * 0.0702702703;
        colour += textureSample(picture, picture_sampler, in.uv - step * 3.2307692308) * 0.0702702703;
        return vec4<f32>(colour.rgb, 1.0);
    }

    var colour = textureSample(picture, picture_sampler, in.uv).rgb;
    let grey = dot(colour, vec3<f32>(0.2126, 0.7152, 0.0722));
    colour = max(mix(vec3<f32>(grey, grey, grey), colour, params.extra.y), vec3<f32>(0.0, 0.0, 0.0));
    colour = mix(colour, params.wash.rgb, params.wash.a);

    // A negative radius means the rectangle is drawn whole, with no rounded mask.
    var coverage = 1.0;
    if params.shape.z >= 0.0 {
        let d = rounded_distance(in.local, params.shape.xy, params.shape.z);
        coverage = clamp(0.5 - d, 0.0, 1.0);
    }
    return vec4<f32>(colour, params.shape.w * coverage);
}
