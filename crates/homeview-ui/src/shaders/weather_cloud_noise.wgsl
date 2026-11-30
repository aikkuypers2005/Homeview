// Renders vertical strips (or a full fill) of 5-octave cloud `fbm` noise into an `R16Float`
// horizontal ring-buffer texture so `apple_weather_sky.wgsl` samples scrolling clouds instead
// of recomputing 10 octaves of value noise for every sky pixel on every tick.

struct CloudBakeUniforms {
    // (origin_col, dx, dy, inv_full_height)
    grid: vec4<f32>,
    // (x_offset, y_offset, 0.0, 0.0)
    offset: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> bake: CloudBakeUniforms;

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4<f32> {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0)
    );
    return vec4<f32>(pos[vertex_index], 0.0, 1.0);
}

fn fract1(x: f32) -> f32 {
    return x - floor(x);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let s = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    // The four lattice corners share x and y coordinates, so compute each axis's hash input once.
    let px = vec2<f32>(i.x, i.x + 1.0) * 0.1031;
    let px_f = px - floor(px);
    let py = vec2<f32>(i.y, i.y + 1.0) * 0.1030;
    let py_f = py - floor(py);
    let x33 = px_f + vec2<f32>(33.33, 33.33);
    let y33 = py_f + vec2<f32>(33.33, 33.33);
    let a = fract1((px_f.x + py_f.x) * (px_f.x * y33.x + py_f.x * x33.x));
    let b = fract1((px_f.y + py_f.x) * (px_f.y * y33.x + py_f.x * x33.y));
    let c = fract1((px_f.x + py_f.y) * (px_f.x * y33.y + py_f.y * x33.x));
    let d = fract1((px_f.y + py_f.y) * (px_f.y * y33.y + py_f.y * x33.y));
    return mix(mix(a, b, s.x), mix(c, d, s.x), s.y);
}

fn fbm(mut_p: vec2<f32>) -> f32 {
    var p = mut_p + vec2<f32>(100.0, 100.0);
    var val = 0.0;
    var amp = 0.52;
    // Rotation matrix `mat2x2(0.80, -0.60, 0.60, 0.80)` pre-multiplied by lacunarity 2.02.
    let rot_scaled = mat2x2<f32>(1.616, -1.212, 1.212, 1.616);
    for (var i = 0; i < 4; i = i + 1) {
        val = val + amp * value_noise(p);
        p = rot_scaled * p + vec2<f32>(17.3, 29.1);
        amp = amp * 0.50;
    }
    return val + amp * value_noise(p);
}

@fragment
fn fs_bake(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    // `pos.x` is `ix + 0.5` and `pos.y` is `iy + 0.5` in the render target, so
    // `origin_col + pos.x` lands on exact world texel centre `k + 0.5`.
    let world_x = (bake.grid.x + pos.x) * bake.grid.y + bake.offset.x;
    let world_y = (pos.y * bake.grid.w) * bake.grid.z + bake.offset.y;
    return vec4<f32>(fbm(vec2<f32>(world_x, world_y)), 0.0, 0.0, 1.0);
}
