// Ambient layered wave glow behind the Home Screen.
//
// Per-frame wave drifts (`drift_a`, `drift_b`), anti-aliasing width (`px`), and the doorbell
// emerald pulse strength (`alert_weight`) are computed once on the CPU; `fs_normal` omits the
// doorbell perimeter pulse code completely on normal frames.

struct AuraUniforms {
    // (px, drift_a, drift_b, alert_weight)
    params: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u: AuraUniforms;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VertexOut {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0)
    );
    let p = pos[vertex_index];
    var out: VertexOut;
    out.position = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5);
    return out;
}

fn hash12(p: vec2<f32>) -> f32 {
    let h = dot(p, vec2<f32>(127.1, 311.7));
    return fract(sin(h) * 43758.5453123);
}

fn base_aura(uv: vec2<f32>) -> vec3<f32> {
    let px = u.params.x;
    let drift_a = u.params.y;
    let drift_b = u.params.z;

    // Layer 0 (Upper-Right Base): Vivid Sky Cyan -> Deep Azure gradient
    let sky_top = vec3<f32>(0.020, 0.785, 0.975);   // #05C8F9
    let sky_mid = vec3<f32>(0.255, 0.635, 0.960);   // #41A2F5
    var col = mix(sky_top, sky_mid, clamp(uv.x * 0.55 + uv.y * 0.65, 0.0, 1.0));

    // Layer 1 (Middle-Right Soft Icy Periwinkle Wave Fold)
    let ice_boundary = 0.17 + 0.11 * sin((uv.x - 0.38) * 4.2 + drift_b) + (uv.x - 0.55) * 0.12;
    let in_ice = smoothstep(ice_boundary - px, ice_boundary + px, uv.y);
    let ice_light = vec3<f32>(0.765, 0.875, 0.992); // #C3DFFD
    let ice_deep  = vec3<f32>(0.365, 0.580, 0.935); // #5D94EF
    let ice_grad  = mix(ice_light, ice_deep, clamp((uv.y - 0.18) * 1.45 + (1.0 - uv.x) * 0.25, 0.0, 1.0));
    col = mix(col, ice_grad, in_ice);

    // Layer 2 (Iconic Diagonal S-Curve: Vivid Coral-Red -> Hot Magenta -> Deep Plum)
    let coral_edge_y = -0.22 + uv.x * 0.86 + 0.075 * sin(uv.x * 5.0 + 0.6 + drift_a);
    let in_coral = smoothstep(coral_edge_y - px, coral_edge_y + px, uv.y);

    let coral_top_left = vec3<f32>(1.000, 0.220, 0.305); // #FF384E
    let hot_magenta    = vec3<f32>(0.965, 0.095, 0.475); // #F61879
    let rich_berry     = vec3<f32>(0.855, 0.075, 0.485); // #DA137C

    // Soft internal glossy highlight ribbon inside the coral-pink wave
    let warm_mix = clamp(uv.x * 0.52 + uv.y * 0.62, 0.0, 1.0);
    var coral_col = mix(coral_top_left, hot_magenta, warm_mix);
    let ribbon = (uv.y - (coral_edge_y + 0.14)) * 5.0;
    let highlight = exp(-(ribbon * ribbon)) * 0.12;
    coral_col = clamp(coral_col + vec3<f32>(highlight, highlight * 0.4, highlight * 0.5), vec3<f32>(0.0), vec3<f32>(1.0));
    coral_col = mix(coral_col, rich_berry, clamp((uv.y - 0.55) * 1.6, 0.0, 1.0));

    col = mix(col, coral_col, in_coral);

    // Layer 3 (Bottom Velvet Plum Undertow so the floating dock pops with glossy contrast)
    let plum_edge_y = 0.72 + 0.14 * sin(uv.x * 3.6 + 0.4 - drift_b) + uv.x * 0.16;
    let in_plum = smoothstep(plum_edge_y - px * 2.0, plum_edge_y + px * 2.0, uv.y);
    let deep_plum = mix(
        vec3<f32>(0.380, 0.095, 0.365), // #61185D
        vec3<f32>(0.685, 0.085, 0.455), // #AF1674
        uv.x
    );
    return mix(col, deep_plum, in_plum * 0.92);
}

fn finish(col: vec3<f32>, pos: vec2<f32>) -> vec4<f32> {
    let dither = (hash12(pos) - 0.5) / 255.0;
    return vec4<f32>(clamp(col + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

@fragment
fn fs_normal(in: VertexOut) -> @location(0) vec4<f32> {
    return finish(base_aura(in.uv), in.position.xy);
}

@fragment
fn fs_alert(in: VertexOut) -> @location(0) vec4<f32> {
    var col = base_aura(in.uv);
    let edge_dist = min(min(in.uv.x, 1.0 - in.uv.x), min(in.uv.y, 1.0 - in.uv.y));
    let edge_glow = exp(-edge_dist * 15.0) * u.params.w;
    col = mix(col, vec3<f32>(0.20, 0.86, 0.42), edge_glow);
    return finish(col, in.position.xy);
}
