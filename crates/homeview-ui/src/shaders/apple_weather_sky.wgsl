struct WeatherSkyUniforms {
    resolution: vec2<f32>,
    time: f32,
    is_day: f32,
    cloud_cover: f32,
    precip_intensity: f32,
    is_snow: f32,
    is_storm: f32,
    reduce_motion: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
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
    let a = hash12(i);
    let b = hash12(i + vec2<f32>(1.0, 0.0));
    let c = hash12(i + vec2<f32>(0.0, 1.0));
    let d = hash12(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, s.x), mix(c, d, s.x), s.y);
}

fn fbm(mut_p: vec2<f32>) -> f32 {
    var p = mut_p + vec2<f32>(100.0, 100.0);
    var val = 0.0;
    var amp = 0.52;
    let rot = mat2x2<f32>(0.80, -0.60, 0.60, 0.80);
    for (var i = 0; i < 5; i = i + 1) {
        val = val + amp * value_noise(p);
        p = rot * p * 2.02 + vec2<f32>(17.3, 29.1);
        amp = amp * 0.50;
    }
    return val;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let aspect = max(u.resolution.x / max(u.resolution.y, 1.0), 1.0);
    let anim = 1.0 - clamp(u.reduce_motion, 0.0, 1.0);
    let t = u.time * anim;

    // 1. Base Apple Weather Sky Gradient (Day Cerulean vs Overcast Slate vs Midnight Night)
    let day_zenith  = vec3<f32>(0.078, 0.318, 0.600); // #145199 Apple Weather deep cerulean
    let day_mid     = vec3<f32>(0.176, 0.482, 0.804); // #2D7BCD
    let day_horizon = vec3<f32>(0.376, 0.686, 0.902); // #60AFE6

    let storm_zenith  = vec3<f32>(0.133, 0.200, 0.286); // #223349
    let storm_horizon = vec3<f32>(0.255, 0.349, 0.459); // #415975

    let night_zenith  = vec3<f32>(0.035, 0.063, 0.149); // #091026
    let night_mid     = vec3<f32>(0.086, 0.145, 0.278); // #162547
    let night_horizon = vec3<f32>(0.145, 0.231, 0.396); // #253B65

    var day_sky = mix(day_zenith, day_mid, smoothstep(0.0, 0.52, uv.y));
    day_sky = mix(day_sky, day_horizon, smoothstep(0.42, 1.0, uv.y));

    let storm_mix = clamp(u.cloud_cover * 0.55 + u.precip_intensity * 0.65, 0.0, 1.0);
    let storm_sky = mix(storm_zenith, storm_horizon, smoothstep(0.0, 1.0, uv.y));
    day_sky = mix(day_sky, storm_sky, storm_mix);

    var night_sky = mix(night_zenith, night_mid, smoothstep(0.0, 0.58, uv.y));
    night_sky = mix(night_sky, night_horizon, smoothstep(0.48, 1.0, uv.y));
    night_sky = mix(night_sky, storm_zenith * 0.68, clamp(u.precip_intensity * 0.6, 0.0, 0.6));

    var col = mix(night_sky, day_sky, clamp(u.is_day, 0.0, 1.0));

    // 2. Twinkling Starfield on Clear / Partly Cloudy Nights
    if (u.is_day < 0.5 && u.cloud_cover < 0.82) {
        let star_vis = (1.0 - smoothstep(0.35, 0.85, u.cloud_cover)) * (1.0 - smoothstep(0.35, 0.85, uv.y));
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

    // 3. Upper-Right Solar Corona & Subtle Sunbeams (Day) or Lunar Glow (Night)
    let sun_pos = vec2<f32>(0.82 * aspect, 0.09);
    let frag_aspect = vec2<f32>(uv.x * aspect, uv.y);
    let sun_vec = frag_aspect - sun_pos;
    let sun_dist = length(sun_vec);

    if (u.is_day > 0.5) {
        let sun_clear = 1.0 - clamp(u.cloud_cover * 0.72 + u.precip_intensity * 0.5, 0.0, 0.92);
        let halo = exp(-sun_dist * 3.4) * 0.30 * sun_clear;
        let angle = atan2(sun_vec.y, sun_vec.x);
        let rays = pow(max(0.0, sin(angle * 7.0 + t * 0.08) * 0.5 + 0.5), 5.0)
            * exp(-sun_dist * 2.1)
            * 0.10
            * sun_clear;
        col = col + vec3<f32>(1.0, 0.93, 0.78) * (halo + rays);
    } else {
        let moon_clear = 1.0 - clamp(u.cloud_cover * 0.75, 0.0, 0.88);
        let moon_halo = exp(-sun_dist * 4.8) * 0.18 * moon_clear;
        col = col + vec3<f32>(0.68, 0.78, 0.98) * moon_halo;
    }

    // 4. Silky Quintic-Interpolated Volumetric Apple Weather Cumulus Clouds
    if (u.cloud_cover > 0.04) {
        let cloud_uv1 = vec2<f32>(uv.x * aspect * 1.85 - t * 0.015, uv.y * 2.8);
        let cloud_uv2 = vec2<f32>(uv.x * aspect * 3.10 - t * 0.024 + 5.4, uv.y * 4.2 + 2.1);

        let n1 = fbm(cloud_uv1);
        let n2 = fbm(cloud_uv2);
        let vertical_mask = 1.0 - smoothstep(0.16, 0.80, uv.y);
        let threshold = mix(0.66, 0.30, clamp(u.cloud_cover, 0.0, 1.0));
        let density = smoothstep(threshold, threshold + 0.38, n1 * 0.65 + n2 * 0.35) * vertical_mask;

        let lit = smoothstep(0.32, 0.80, n2 + (1.0 - uv.y) * 0.24);
        let day_cloud_lit  = mix(vec3<f32>(0.93, 0.97, 1.0), vec3<f32>(0.60, 0.68, 0.77), storm_mix);
        let day_cloud_base = mix(vec3<f32>(0.46, 0.65, 0.86), vec3<f32>(0.25, 0.33, 0.44), storm_mix);
        let night_cloud_lit  = vec3<f32>(0.24, 0.33, 0.49);
        let night_cloud_base = vec3<f32>(0.10, 0.15, 0.26);

        let cloud_lit = mix(night_cloud_lit, day_cloud_lit, u.is_day);
        let cloud_base = mix(night_cloud_base, day_cloud_base, u.is_day);
        let cloud_col = mix(cloud_base, cloud_lit, lit);

        col = mix(col, cloud_col, density * 0.56);
    }

    // 5. Animated Rain Streaks or Drifting Snowflakes
    if (u.precip_intensity > 0.05) {
        if (u.is_snow > 0.5) {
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
                    let flake = smoothstep(0.18, 0.04, length(local)) * u.precip_intensity;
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
                col = col + vec3<f32>(0.70, 0.83, 0.96) * streak * u.precip_intensity * 0.22;
            }
        }
    }

    // 6. Subtle Distant Sheet-Lightning Shimmer for Thunderstorms
    if (u.is_storm > 0.5 && u.reduce_motion < 0.5) {
        let flash = pow(max(0.0, sin(t * 2.3) * sin(t * 7.1)), 16.0) * (1.0 - uv.y);
        col = col + vec3<f32>(0.65, 0.76, 0.98) * flash * 0.35;
    }

    col = col * mix(1.0, 0.88, smoothstep(0.35, 1.0, uv.y));

    let dither = (hash12(in.position.xy) - 0.5) / 255.0;
    col = clamp(col + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(col, 1.0);
}
