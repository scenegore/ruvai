struct Params {
    size: vec2<f32>,
    // 1 when the picture's format converts to linear light by itself.
    srgb: f32,
    sharpen: f32,
    brightness: f32,
    contrast: f32,
    saturation: f32,
    gamma: f32,
    vibrance: f32,
    temperature: f32,
    vignette: f32,
    grain: f32,
    frame: f32,
    bloom: f32,
    ao: f32,
    reflect: f32,
    dof: f32,
    // Where the scene starts below a title bar, in pixels.
    top: f32,
    reversed: f32,
    // The part of the depth picture in use.
    depth_area: vec2<f32>,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;
var<push_constant> p: Params;

@vertex
fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    // One triangle that covers the whole picture.
    return vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, f32(i & 2u) * 2.0 - 1.0, 0.0, 1.0);
}

// Effects work on colours as the screen gets them, not on linear light.
fn encode(c: vec3<f32>) -> vec3<f32> {
    if p.srgb < 0.5 { return c; }
    let v = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(1.055 * pow(v, vec3<f32>(1.0 / 2.4)) - 0.055, v * 12.92, v <= vec3<f32>(0.0031308));
}

fn decode(c: vec3<f32>) -> vec3<f32> {
    if p.srgb < 0.5 { return c; }
    let v = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(pow((v + 0.055) / 1.055, vec3<f32>(2.4)), v / 12.92, v <= vec3<f32>(0.04045));
}

fn texel(at: vec2<i32>) -> vec4<f32> {
    let c = textureLoad(picture, clamp(at, vec2<i32>(0), vec2<i32>(p.size) - 1), 0);
    return vec4<f32>(encode(c.rgb), c.a);
}

fn between(at: vec2<f32>) -> vec3<f32> {
    return encode(textureSampleLevel(picture, smooth_sampler, at / p.size, 0.0).rgb);
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}
