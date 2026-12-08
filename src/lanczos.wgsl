// Shrinks a frame drawn larger than the window back to the window's size: one pass across (into
// a float texture as wide as the window), one pass down (into the window). The filter is
// Lanczos with `lobes` lobes (3 or 2), or a tent (bilinear) with `lobes` = 1.

struct Pass {
    // Source pixels per output pixel along this pass's axis.
    scale: f32,
    lobes: f32,
    // WebGL takes only multiples of 16 bytes.
    pad: vec2<f32>,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<uniform> pass_: Pass;

const PI: f32 = 3.14159265;

fn kernel(x: f32) -> f32 {
    let a = abs(x);
    if a >= pass_.lobes {
        return 0.0;
    }
    if pass_.lobes < 1.5 {
        return 1.0 - a;
    }
    if a < 1e-5 {
        return 1.0;
    }
    let px = PI * x;
    return pass_.lobes * sin(px) * sin(px / pass_.lobes) / (px * px);
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// Along x if `across`, else along y; `pos` is the output pixel's centre.
fn resample(pos: vec2<f32>, across: bool) -> vec4<f32> {
    let dims = vec2<i32>(textureDimensions(src));
    let k = pass_.scale;
    let centre = select(pos.y, pos.x, across) * k;
    let reach = pass_.lobes * k;
    let first = i32(floor(centre - reach));
    let last = i32(ceil(centre + reach));
    var p = vec2<i32>(pos);
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var s = first; s <= last; s++) {
        let w = kernel((f32(s) + 0.5 - centre) / k);
        if across {
            p.x = clamp(s, 0, dims.x - 1);
        } else {
            p.y = clamp(s, 0, dims.y - 1);
        }
        sum += w * textureLoad(src, p, 0);
        total += w;
    }
    return sum / total;
}

@fragment
fn across(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return resample(pos.xy, true);
}

@fragment
fn down(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return clamp(resample(pos.xy, false), vec4<f32>(0.0), vec4<f32>(1.0));
}
