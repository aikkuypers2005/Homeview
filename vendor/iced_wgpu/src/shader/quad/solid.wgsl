// Homeview: specialized pipelines for solid quads.
//
// iced_wgpu originally ran every solid quad pixel through a single fragment shader that
// interpolated 24 smooth varyings and evaluated both border and outer continuous-corner SDFs
// plus shadow SDF. On the Pi 4's V3D 4.2 chip that made plain rectangles and panel interiors
// ~10x slower than a plain fill. Here:
// - plain_vs_main / plain_fs_main draw plain quads and panel interiors (1 flat color).
// - Rim pipelines share one instance layout (pre-scaled physical coordinates + a clip_rect
//   sub-rectangle to rasterize) and use @interpolate(flat) on every varying, with dedicated
//   entry points for shadow-only outer strips, rounded-only rims, bordered rims, and full
//   shadowed rims.

struct PlainVertexInput {
    @builtin(vertex_index) vertex_index: u32,
    @location(0) color: vec4<f32>,
    @location(1) rect: vec4<f32>,
}

struct PlainVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) color: vec4<f32>,
}

@vertex
fn plain_vs_main(input: PlainVertexInput) -> PlainVertexOutput {
    var out: PlainVertexOutput;
    let p = input.rect.xy + vertex_position(input.vertex_index) * input.rect.zw;
    out.position = globals.transform * vec4<f32>(p, 0.0, 1.0);
    out.color = input.color;
    return out;
}

@fragment
fn plain_fs_main(input: PlainVertexOutput) -> @location(0) vec4<f32> {
    return input.color;
}

struct RoundedVertexInput {
    @builtin(vertex_index) vertex_index: u32,
    @location(0) color: vec4<f32>,
    @location(1) pos: vec2<f32>,
    @location(2) scale: vec2<f32>,
    @location(4) border_radius: vec4<f32>,
    @location(9) clip_rect: vec4<f32>,
}

struct RoundedVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) color: vec4<f32>,
    @location(1) @interpolate(flat) pos: vec2<f32>,
    @location(2) @interpolate(flat) scale: vec2<f32>,
    @location(3) @interpolate(flat) border_radius: vec4<f32>,
}

@vertex
fn rounded_vs_main(input: RoundedVertexInput) -> RoundedVertexOutput {
    var out: RoundedVertexOutput;
    let p = input.clip_rect.xy + vertex_position(input.vertex_index) * input.clip_rect.zw;
    out.position = globals.transform * vec4<f32>(p, 0.0, 1.0);
    out.color = input.color;
    out.pos = input.pos;
    out.scale = input.scale;
    out.border_radius = input.border_radius;
    return out;
}

@fragment
fn rounded_fs_main(input: RoundedVertexOutput) -> @location(0) vec4<f32> {
    let border_radius = select_border_radius(
        input.border_radius,
        input.position.xy,
        (input.pos + input.scale * 0.5).xy
    );

    let dist: f32 = distance_alg(
        input.position.xy,
        input.pos,
        input.scale,
        border_radius
    );

    let radius_alpha: f32 = 1.0 - smoothstep(
        max(border_radius - 0.5, 0.0),
        border_radius + 0.5,
        dist
    );

    return vec4<f32>(input.color.x, input.color.y, input.color.z, input.color.w * radius_alpha);
}

struct BorderedVertexInput {
    @builtin(vertex_index) vertex_index: u32,
    @location(0) color: vec4<f32>,
    @location(1) pos: vec2<f32>,
    @location(2) scale: vec2<f32>,
    @location(3) border_color: vec4<f32>,
    @location(4) border_radius: vec4<f32>,
    @location(5) border_width: f32,
    @location(9) clip_rect: vec4<f32>,
}

struct BorderedVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) color: vec4<f32>,
    @location(1) @interpolate(flat) border_color: vec4<f32>,
    @location(2) @interpolate(flat) pos: vec2<f32>,
    @location(3) @interpolate(flat) scale: vec2<f32>,
    @location(4) @interpolate(flat) border_radius: vec4<f32>,
    @location(5) @interpolate(flat) border_width: f32,
}

@vertex
fn bordered_vs_main(input: BorderedVertexInput) -> BorderedVertexOutput {
    var out: BorderedVertexOutput;
    let p = input.clip_rect.xy + vertex_position(input.vertex_index) * input.clip_rect.zw;
    out.position = globals.transform * vec4<f32>(p, 0.0, 1.0);
    out.color = input.color;
    out.border_color = input.border_color;
    out.pos = input.pos;
    out.scale = input.scale;
    out.border_radius = input.border_radius;
    out.border_width = input.border_width;
    return out;
}

@fragment
fn bordered_fs_main(input: BorderedVertexOutput) -> @location(0) vec4<f32> {
    let border_radius = select_border_radius(
        input.border_radius,
        input.position.xy,
        (input.pos + input.scale * 0.5).xy
    );

    let internal_border: f32 = max(border_radius - input.border_width, 0.0);

    let internal_distance: f32 = distance_alg(
        input.position.xy,
        input.pos + vec2<f32>(input.border_width, input.border_width),
        input.scale - vec2<f32>(input.border_width * 2.0, input.border_width * 2.0),
        internal_border
    );

    let border_mix: f32 = smoothstep(
        max(internal_border - 0.5, 0.0),
        internal_border + 0.5,
        internal_distance
    );

    let mixed_color = mix(
        input.color,
        input.border_color,
        vec4<f32>(border_mix, border_mix, border_mix, border_mix)
    );

    let dist: f32 = distance_alg(
        input.position.xy,
        input.pos,
        input.scale,
        border_radius
    );

    let radius_alpha: f32 = 1.0 - smoothstep(
        max(border_radius - 0.5, 0.0),
        border_radius + 0.5,
        dist
    );

    return vec4<f32>(mixed_color.x, mixed_color.y, mixed_color.z, mixed_color.w * radius_alpha);
}

struct ShadowOnlyVertexInput {
    @builtin(vertex_index) vertex_index: u32,
    @location(1) pos: vec2<f32>,
    @location(2) scale: vec2<f32>,
    @location(4) border_radius: vec4<f32>,
    @location(6) shadow_color: vec4<f32>,
    @location(7) shadow_offset: vec2<f32>,
    @location(8) shadow_blur_radius: f32,
    @location(9) clip_rect: vec4<f32>,
}

struct ShadowOnlyVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) pos: vec2<f32>,
    @location(1) @interpolate(flat) scale: vec2<f32>,
    @location(2) @interpolate(flat) border_radius: vec4<f32>,
    @location(3) @interpolate(flat) shadow_color: vec4<f32>,
    @location(4) @interpolate(flat) shadow_offset: vec2<f32>,
    @location(5) @interpolate(flat) shadow_blur_radius: f32,
}

@vertex
fn shadow_only_vs_main(input: ShadowOnlyVertexInput) -> ShadowOnlyVertexOutput {
    var out: ShadowOnlyVertexOutput;
    let p = input.clip_rect.xy + vertex_position(input.vertex_index) * input.clip_rect.zw;
    out.position = globals.transform * vec4<f32>(p, 0.0, 1.0);
    out.pos = input.pos;
    out.scale = input.scale;
    out.border_radius = input.border_radius;
    out.shadow_color = input.shadow_color;
    out.shadow_offset = input.shadow_offset;
    out.shadow_blur_radius = input.shadow_blur_radius;
    return out;
}

// Strictly outside the quad box, radius_alpha is 0 so neither distance_alg is needed.
@fragment
fn shadow_only_fs_main(input: ShadowOnlyVertexOutput) -> @location(0) vec4<f32> {
    let shadow_radius = select_border_radius(
        input.border_radius,
        input.position.xy - input.shadow_offset,
        (input.pos + input.scale * 0.5).xy
    );
    let shadow_distance = max(
        rounded_box_sdf(
            input.position.xy - input.pos - input.shadow_offset - (input.scale / 2.0),
            input.scale / 2.0,
            shadow_radius
        ),
        0.0
    );
    let shadow_alpha = 1.0 - smoothstep(-input.shadow_blur_radius, input.shadow_blur_radius, shadow_distance);
    return vec4<f32>(input.shadow_color.x, input.shadow_color.y, input.shadow_color.z, input.shadow_color.w * shadow_alpha);
}

struct SolidVertexInput {
    @builtin(vertex_index) vertex_index: u32,
    @location(0) color: vec4<f32>,
    @location(1) pos: vec2<f32>,
    @location(2) scale: vec2<f32>,
    @location(3) border_color: vec4<f32>,
    @location(4) border_radius: vec4<f32>,
    @location(5) border_width: f32,
    @location(6) shadow_color: vec4<f32>,
    @location(7) shadow_offset: vec2<f32>,
    @location(8) shadow_blur_radius: f32,
    @location(9) clip_rect: vec4<f32>,
}

struct SolidVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) color: vec4<f32>,
    @location(1) @interpolate(flat) border_color: vec4<f32>,
    @location(2) @interpolate(flat) pos: vec2<f32>,
    @location(3) @interpolate(flat) scale: vec2<f32>,
    @location(4) @interpolate(flat) border_radius: vec4<f32>,
    @location(5) @interpolate(flat) border_width: f32,
    @location(6) @interpolate(flat) shadow_color: vec4<f32>,
    @location(7) @interpolate(flat) shadow_offset: vec2<f32>,
    @location(8) @interpolate(flat) shadow_blur_radius: f32,
}

@vertex
fn solid_vs_main(input: SolidVertexInput) -> SolidVertexOutput {
    var out: SolidVertexOutput;
    let p = input.clip_rect.xy + vertex_position(input.vertex_index) * input.clip_rect.zw;
    out.position = globals.transform * vec4<f32>(p, 0.0, 1.0);
    out.color = input.color;
    out.border_color = input.border_color;
    out.pos = input.pos;
    out.scale = input.scale;
    out.border_radius = input.border_radius;
    out.border_width = input.border_width;
    out.shadow_color = input.shadow_color;
    out.shadow_offset = input.shadow_offset;
    out.shadow_blur_radius = input.shadow_blur_radius;
    return out;
}

@fragment
fn solid_fs_main(
    input: SolidVertexOutput
) -> @location(0) vec4<f32> {
    var mixed_color: vec4<f32> = input.color;

    var border_radius = select_border_radius(
        input.border_radius,
        input.position.xy,
        (input.pos + input.scale * 0.5).xy
    );

    if (input.border_width > 0.0) {
        var internal_border: f32 = max(border_radius - input.border_width, 0.0);

        var internal_distance: f32 = distance_alg(
            input.position.xy,
            input.pos + vec2<f32>(input.border_width, input.border_width),
            input.scale - vec2<f32>(input.border_width * 2.0, input.border_width * 2.0),
            internal_border
        );

        var border_mix: f32 = smoothstep(
            max(internal_border - 0.5, 0.0),
            internal_border + 0.5,
            internal_distance
        );

        mixed_color = mix(input.color, input.border_color, vec4<f32>(border_mix, border_mix, border_mix, border_mix));
    }

    var dist: f32 = distance_alg(
        vec2<f32>(input.position.x, input.position.y),
        input.pos,
        input.scale,
        border_radius
    );

    var radius_alpha: f32 = 1.0 - smoothstep(
        max(border_radius - 0.5, 0.0),
        border_radius + 0.5,
        dist
    );

    let quad_color = vec4<f32>(mixed_color.x, mixed_color.y, mixed_color.z, mixed_color.w * radius_alpha);

    if input.shadow_color.a > 0.0 {
        let shadow_radius = select_border_radius(
            input.border_radius,
            input.position.xy - input.shadow_offset,
            (input.pos + input.scale * 0.5).xy
        );
        let shadow_distance = max(rounded_box_sdf(input.position.xy - input.pos - input.shadow_offset - (input.scale / 2.0), input.scale / 2.0, shadow_radius), 0.);

        let shadow_alpha = 1.0 - smoothstep(-input.shadow_blur_radius, input.shadow_blur_radius, shadow_distance);
        let shadow_color = input.shadow_color;
        let base_color = mix(
            vec4<f32>(shadow_color.x, shadow_color.y, shadow_color.z, 0.0),
            quad_color,
            quad_color.a
        );

        return mix(base_color, shadow_color, (1.0 - radius_alpha) * shadow_alpha);
    } else {
        return quad_color;
    }
}
