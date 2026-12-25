struct P { screen: vec2<f32>, srgb: f32 }
var<push_constant> p: P;
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;

struct V {
    @builtin(position) at: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
}

@vertex
fn vertex(@location(0) at: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) colour: vec4<f32>) -> V {
    return V(vec4<f32>(at / p.screen * 2.0 - 1.0, 0.0, 1.0), uv, colour);
}

@fragment
fn fragment(v: V) -> @location(0) vec4<f32> {
    let c = v.colour * textureSample(picture, smooth_sampler, v.uv);
    if p.srgb < 0.5 { return c; }
    let l = select(pow((c.rgb + 0.055) / 1.055, vec3<f32>(2.4)), c.rgb / 12.92, c.rgb <= vec3<f32>(0.04045));
    return vec4<f32>(l, c.a);
}
