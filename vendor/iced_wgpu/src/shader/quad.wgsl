struct Globals {
    transform: mat4x4<f32>,
    scale: f32,
}

@group(0) @binding(0) var<uniform> globals: Globals;

// Homeview: corners follow Apple's continuous curve instead of a quarter circle.
//
// A quarter circle meets the straight edge abruptly. Apple's corner starts further back (up to
// 1.528 radii from the corner along each edge) and bends in gradually, so no point shows where
// the edge ends. The curve used here is a superellipse over that longer stretch, with the
// exponent chosen so its middle sits exactly where the circle's would. Where there is no room
// for the longer stretch (pills, circles) the exponent falls back to 2: a true circle.
fn distance_alg(
    frag_coord: vec2<f32>,
    position: vec2<f32>,
    size: vec2<f32>,
    radius: f32
) -> f32 {
    if radius <= 0.0 {
        let half_size = size / 2.0;
        return rounded_box_sdf(frag_coord - position - half_size, half_size, 0.0);
    }
    let extent = clamp(min(size.x, size.y) / 2.0, radius, radius * 1.528);
    let inner_half_size = (size - vec2<f32>(extent, extent) * 2.0) / 2.0;
    let top_left = position + vec2<f32>(extent, extent);
    let corner = max(
        abs(frag_coord - top_left - inner_half_size) - inner_half_size,
        vec2<f32>(0.0, 0.0)
    );
    // Homeview: away from the corners and edges (most of every panel) both parts are exactly
    // 0, and so is the curve below, so skip its three powers and the logarithm. The answer is
    // the same: (0 - extent) + radius, which every caller turns into "fully inside".
    if corner.x == 0.0 && corner.y == 0.0 {
        return 0.0 - extent + radius;
    }
    let power = -0.6931472 / log(1.0 - 0.2928932 * radius / extent);
    let along = pow(pow(corner.x, power) + pow(corner.y, power), 1.0 / power);
    // Callers compare the result with `radius`: the edge of the shape is where they are equal.
    return along - extent + radius;
}

// Given a vector from a point to the center of a rounded rectangle of the given `size` and
// border `radius`, determines the point's distance from the nearest edge of the rounded rectangle
fn rounded_box_sdf(to_center: vec2<f32>, size: vec2<f32>, radius: f32) -> f32 {
    return length(max(abs(to_center) - size + vec2<f32>(radius, radius), vec2<f32>(0.0, 0.0))) - radius;
}

// Based on the fragment position and the center of the quad, select one of the 4 radii.
// Order matches CSS border radius attribute:
// radii.x = top-left, radii.y = top-right, radii.z = bottom-right, radii.w = bottom-left
fn select_border_radius(radii: vec4<f32>, position: vec2<f32>, center: vec2<f32>) -> f32 {
    var rx = radii.x;
    var ry = radii.y;
    rx = select(radii.x, radii.y, position.x > center.x);
    ry = select(radii.w, radii.z, position.x > center.x);
    rx = select(rx, ry, position.y > center.y);
    return rx;
}
