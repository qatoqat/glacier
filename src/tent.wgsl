// Shrinks a frame drawn larger than the window back to its size with a tent filter in one pass.
// Two neighbouring source pixels at once from one bilinear fetch placed between them by their
// weights, which gives exactly their weighted sum: at most 3 fetches along each axis.

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;
// Source pixels per output pixel across and down.
@group(0) @binding(2) var<uniform> scale: vec4<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn weight(s: f32, centre: f32, k: f32) -> f32 {
    return max(0.0, 1.0 - abs(s + 0.5 - centre) / k);
}

// The fetch positions (in source pixels) and weights for one axis.
struct Axis {
    at: vec3<f32>,
    w: vec3<f32>,
}

fn axis(centre: f32, k: f32) -> Axis {
    let first = floor(centre - k);
    var a: Axis;
    for (var i = 0; i < 3; i++) {
        let s = first + f32(2 * i);
        let w0 = weight(s, centre, k);
        let w1 = weight(s + 1.0, centre, k);
        let w = w0 + w1;
        a.w[i] = w;
        a.at[i] = s + 0.5 + select(0.0, w1 / w, w > 0.0);
    }
    return a;
}

// For a frame as large as the window.
@fragment
fn copy(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(src, vec2<i32>(pos.xy), 0);
}

// The same for a frame exactly twice as large: 2 fetches along each axis, weighted the same.
@fragment
fn tent_half(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let dims = vec2<f32>(textureDimensions(src));
    let centre = pos.xy * 2.0;
    let sum = textureSampleLevel(src, smp, (centre + vec2<f32>(-0.75, -0.75)) / dims, 0.0)
        + textureSampleLevel(src, smp, (centre + vec2<f32>(0.75, -0.75)) / dims, 0.0)
        + textureSampleLevel(src, smp, (centre + vec2<f32>(-0.75, 0.75)) / dims, 0.0)
        + textureSampleLevel(src, smp, (centre + vec2<f32>(0.75, 0.75)) / dims, 0.0);
    return sum * 0.25;
}

@fragment
fn tent(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let dims = vec2<f32>(textureDimensions(src));
    let x = axis(pos.x * scale.x, scale.x);
    let y = axis(pos.y * scale.y, scale.y);
    var sum = vec4<f32>(0.0);
    for (var j = 0; j < 3; j++) {
        for (var i = 0; i < 3; i++) {
            let w = x.w[i] * y.w[j];
            if w > 0.0 {
                sum += w * textureSampleLevel(src, smp, vec2<f32>(x.at[i], y.at[j]) / dims, 0.0);
            }
        }
    }
    let total = (x.w[0] + x.w[1] + x.w[2]) * (y.w[0] + y.w[1] + y.w[2]);
    return clamp(sum / total, vec4<f32>(0.0), vec4<f32>(1.0));
}

// Over a part just redrawn (F4): green, or red for the whole frame.
@fragment
fn redrawn() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.15, 0.0, 0.15);
}

@fragment
fn redrawn_whole() -> @location(0) vec4<f32> {
    return vec4<f32>(0.15, 0.0, 0.0, 0.15);
}

// Their outlines.
@fragment
fn outline() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 1.0, 0.0, 1.0);
}

@fragment
fn outline_whole() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}

// Around something that changed but is hidden, so it needed no redraw: yellow.
@fragment
fn outline_skipped() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.9, 0.0, 1.0);
}
