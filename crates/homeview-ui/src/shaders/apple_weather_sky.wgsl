// Procedural Apple Weather-style sky background.
//
// Each weather regime has its own dedicated fragment entry point so daytime clear/cloudy skies
// never carry the register pressure of starfield, rain, snow, or lightning code on the
// Raspberry Pi's V3D 4.2 chip:
//   fs_day_clear    daytime gradient + sun corona/rays (also used for the bottom 20% below clouds)
//   fs_day_clouds   daytime gradient + sun + volumetric clouds (top 80% only)
//   fs_night_clear  night gradient + stars + moon (also used for the bottom 20% below clouds)
//   fs_night_clouds night gradient + stars + moon + volumetric clouds (top 80% only)
//   fs_full         precipitation (rain/snow) and/or thunderstorm lightning

struct WeatherSkyUniforms {
    // (resolution.x, resolution.y, aspect, animated time t)
    frame: vec4<f32>,
    // (is_day, cloud_cover, precip_intensity, is_snow)
    state: vec4<f32>,
    // (storm_mix, sun_clear, moon_clear, cloud threshold)
    sky: vec4<f32>,
    // (cloud_scroll_1, cloud_scroll_2, star_cover_mask, precomputed storm_flash)
    anim: vec4<f32>,
    // Pre-blended cloud lit colour in .rgb.
    cloud_lit: vec4<f32>,
    // Pre-blended cloud base colour in .rgb.
    cloud_base: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u: WeatherSkyUniforms;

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

fn fract1(x: f32) -> f32 {
    return x - floor(x);
}

fn fract2(v: vec2<f32>) -> vec2<f32> {
    return v - floor(v);
}

fn hash12(p: vec2<f32>) -> f32 {
    let p3 = fract2(p * vec2<f32>(0.1031, 0.1030));
    let d = dot(p3, p3.yx + vec2<f32>(33.33, 33.33));
    return fract1((p3.x + p3.y) * d);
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

fn day_base(uv: vec2<f32>) -> vec3<f32> {
    let day_zenith = vec3<f32>(0.078, 0.318, 0.600);
    let day_mid = vec3<f32>(0.176, 0.482, 0.804);
    let day_horizon = vec3<f32>(0.376, 0.686, 0.902);
    let storm_zenith = vec3<f32>(0.133, 0.200, 0.286);
    let storm_horizon = vec3<f32>(0.255, 0.349, 0.459);

    var col = mix(day_zenith, day_mid, smoothstep(0.0, 0.52, uv.y));
    col = mix(col, day_horizon, smoothstep(0.42, 1.0, uv.y));
    let storm_sky = mix(storm_zenith, storm_horizon, smoothstep(0.0, 1.0, uv.y));
    return mix(col, storm_sky, u.sky.x);
}

fn night_base(uv: vec2<f32>) -> vec3<f32> {
    let night_zenith = vec3<f32>(0.035, 0.063, 0.149);
    let night_mid = vec3<f32>(0.086, 0.145, 0.278);
    let night_horizon = vec3<f32>(0.145, 0.231, 0.396);
    let storm_zenith = vec3<f32>(0.133, 0.200, 0.286);

    var col = mix(night_zenith, night_mid, smoothstep(0.0, 0.58, uv.y));
    col = mix(col, night_horizon, smoothstep(0.48, 1.0, uv.y));
    return mix(col, storm_zenith * 0.68, clamp(u.state.z * 0.6, 0.0, 0.6));
}

fn add_sun(col: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    let aspect = u.frame.z;
    let t = u.frame.w;
    let sun_clear = u.sky.y;
    let sun_vec = vec2<f32>(uv.x * aspect, uv.y) - vec2<f32>(0.82 * aspect, 0.09);
    let sun_dist = length(sun_vec);
    let halo = exp(-sun_dist * 3.4) * 0.30 * sun_clear;
    let angle = atan2(sun_vec.y, sun_vec.x);
    let ray_base = max(0.0, sin(angle * 7.0 + t * 0.08) * 0.5 + 0.5);
    let r2 = ray_base * ray_base;
    let rays = (r2 * r2 * ray_base) * exp(-sun_dist * 2.1) * 0.10 * sun_clear;
    return col + vec3<f32>(1.0, 0.93, 0.78) * (halo + rays);
}

fn add_stars_and_moon(col_in: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    var col = col_in;
    let aspect = u.frame.z;
    let t = u.frame.w;
    if (u.state.y < 0.82 && uv.y < 0.85) {
        let star_vis = u.anim.z * (1.0 - smoothstep(0.35, 0.85, uv.y));
        let grid = vec2<f32>(uv.x * aspect * 72.0, uv.y * 72.0);
        let cell = floor(grid);
        let local = fract2(grid) - vec2<f32>(0.5, 0.5);
        let rnd = hash12(cell);
        if (rnd > 0.968) {
            let d = length(local);
            let twinkle = 0.65 + 0.35 * sin(t * (1.8 + rnd * 3.0) + rnd * 40.0);
            let spark = exp(-d * 18.0) * twinkle * star_vis;
            col = col + vec3<f32>(0.85, 0.90, 1.0) * spark * 0.85;
        }
    }
    let sun_vec = vec2<f32>(uv.x * aspect, uv.y) - vec2<f32>(0.82 * aspect, 0.09);
    let sun_dist = length(sun_vec);
    let moon_halo = exp(-sun_dist * 4.8) * 0.18 * u.sky.z;
    return col + vec3<f32>(0.68, 0.78, 0.98) * moon_halo;
}

fn add_clouds(col: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    // `vertical_mask = 1 - smoothstep(0.16, 0.80, uv.y)` is identically zero below 0.80.
    if (uv.y >= 0.80) {
        return col;
    }
    let aspect = u.frame.z;
    let threshold = u.sky.w;
    let cloud_uv1 = vec2<f32>(uv.x * aspect * 1.85 - u.anim.x, uv.y * 2.8);
    let n1 = fbm(cloud_uv1);
    // `fbm` is bounded above by `0.52 + 0.26 + 0.13 + 0.065 + 0.0325 = 1.0075`, so `n2 * 0.35`
    // can contribute at most `0.352625`. When even that cannot reach `threshold`, `density` is
    // identically zero and the second 5-octave `fbm` can be skipped.
    if (n1 * 0.65 + 0.352625 <= threshold) {
        return col;
    }
    let cloud_uv2 = vec2<f32>(uv.x * aspect * 3.10 - u.anim.y + 5.4, uv.y * 4.2 + 2.1);
    let n2 = fbm(cloud_uv2);
    let vertical_mask = 1.0 - smoothstep(0.16, 0.80, uv.y);
    let density = smoothstep(threshold, threshold + 0.38, n1 * 0.65 + n2 * 0.35) * vertical_mask;
    let lit = smoothstep(0.32, 0.80, n2 + (1.0 - uv.y) * 0.24);
    let cloud_col = mix(u.cloud_base.rgb, u.cloud_lit.rgb, lit);
    return mix(col, cloud_col, density * 0.56);
}

fn finish(col_in: vec3<f32>, uv: vec2<f32>, pos: vec2<f32>) -> vec4<f32> {
    var col = col_in * mix(1.0, 0.88, smoothstep(0.35, 1.0, uv.y));
    let dither = (hash12(pos) - 0.5) / 255.0;
    col = clamp(col + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(col, 1.0);
}

@fragment
fn fs_day_clear(in: VertexOut) -> @location(0) vec4<f32> {
    let col = add_sun(day_base(in.uv), in.uv);
    return finish(col, in.uv, in.position.xy);
}

@fragment
fn fs_day_clouds(in: VertexOut) -> @location(0) vec4<f32> {
    var col = add_sun(day_base(in.uv), in.uv);
    col = add_clouds(col, in.uv);
    return finish(col, in.uv, in.position.xy);
}

@fragment
fn fs_night_clear(in: VertexOut) -> @location(0) vec4<f32> {
    let col = add_stars_and_moon(night_base(in.uv), in.uv);
    return finish(col, in.uv, in.position.xy);
}

@fragment
fn fs_night_clouds(in: VertexOut) -> @location(0) vec4<f32> {
    var col = add_stars_and_moon(night_base(in.uv), in.uv);
    col = add_clouds(col, in.uv);
    return finish(col, in.uv, in.position.xy);
}

@fragment
fn fs_full(in: VertexOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let aspect = u.frame.z;
    let t = u.frame.w;

    var col = mix(night_base(uv), day_base(uv), clamp(u.state.x, 0.0, 1.0));
    if (u.state.x > 0.5) {
        col = add_sun(col, uv);
    } else {
        col = add_stars_and_moon(col, uv);
    }
    if (u.state.y > 0.04) {
        col = add_clouds(col, uv);
    }

    // Animated rain streaks or drifting snowflakes.
    if (u.state.z > 0.05) {
        if (u.state.w > 0.5) {
            for (var layer = 0; layer < 2; layer = layer + 1) {
                let lf = f32(layer);
                let scale = 26.0 + lf * 18.0;
                let snow_uv = vec2<f32>(
                    uv.x * aspect * scale + sin(t * 0.6 + uv.y * 4.0 + lf) * 0.35,
                    uv.y * scale - t * (1.4 + lf * 0.7)
                );
                let cell = floor(snow_uv);
                let local = fract2(snow_uv) - vec2<f32>(0.5, 0.5);
                let h = hash12(cell + vec2<f32>(lf * 19.0, lf * 7.0));
                if (h > 0.90) {
                    let flake = smoothstep(0.18, 0.04, length(local)) * u.state.z;
                    col = col + vec3<f32>(0.88, 0.94, 1.0) * flake * 0.55;
                }
            }
        } else {
            let tilt = uv.x * aspect + uv.y * 0.16;
            for (var layer = 0; layer < 2; layer = layer + 1) {
                let lf = f32(layer);
                let cols = 56.0 + lf * 34.0;
                let speed = 3.2 + lf * 1.6;
                let rx = tilt * cols;
                let col_id = floor(rx);
                let col_h = hash12(vec2<f32>(col_id + 200.0, lf * 31.0 + 11.0));
                let ry = fract1(uv.y * (2.5 + lf) - t * speed - col_h * 10.0 + 100.0);
                let x_dist = abs(fract1(rx) - 0.5);
                let streak = smoothstep(0.08, 0.01, x_dist)
                    * smoothstep(0.0, 0.12, ry)
                    * (1.0 - smoothstep(0.12, 0.40, ry))
                    * step(0.56, col_h);
                col = col + vec3<f32>(0.70, 0.83, 0.96) * streak * u.state.z * 0.22;
            }
        }
    }

    // Subtle distant sheet-lightning shimmer for thunderstorms (precomputed on CPU).
    if (u.anim.w > 0.0) {
        col = col + vec3<f32>(0.65, 0.76, 0.98) * (u.anim.w * (1.0 - uv.y));
    }

    return finish(col, uv, in.position.xy);
}
