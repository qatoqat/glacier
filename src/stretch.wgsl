// The last frame, moved and scaled (see surface.rs).

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;
// Where in the frame the window begins (x, y), and how much of the frame it shows (z).
@group(0) @binding(2) var<uniform> place: vec4<f32>;

struct Corner {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Corner {
    let at = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return Corner(vec4<f32>(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, 0.0, 1.0), place.xy + at * place.z);
}

@fragment
fn fs(corner: Corner) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSampleLevel(src, smp, corner.uv, 0.0).rgb, 1.0);
}
