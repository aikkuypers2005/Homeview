fn interpolate_color(from_: vec4<f32>, to_: vec4<f32>, factor: f32) -> vec4<f32> {
    return mix(from_, to_, factor);
}

// Homeview: vertex-stage stop preparation for fast 2-stop gradients (no-op in linear RGB).
fn prepare_stop(c: vec4<f32>) -> vec4<f32> {
    return c;
}

fn interpolate_prepared(a: vec4<f32>, b: vec4<f32>, factor: f32) -> vec4<f32> {
    return mix(a, b, factor);
}
