// Bright places glow: smaller and smaller copies of the picture, added up.
fn glow(at: vec2<f32>, level: f32) -> vec3<f32> {
    let o = exp2(level) * 0.75;
    var c = vec3<f32>(0.0);
    for (var i = 0; i < 4; i++) {
        let d = vec2<f32>(f32(i & 1) * 2.0 - 1.0, f32(i >> 1u) * 2.0 - 1.0) * o;
        c += encode(textureSampleLevel(picture, smooth_sampler, (at + d) / p.size, level).rgb);
    }
    c *= 0.25;
    let l = max(c.r, max(c.g, c.b));
    return c * smoothstep(0.55, 1.0, l);
}

@fragment
fn fragment(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let src = texel(vec2<i32>(pos.xy));
    let g = (glow(pos.xy, 2.0) + glow(pos.xy, 3.0) + glow(pos.xy, 4.0) + glow(pos.xy, 5.0) * 1.2) / 4.2 * p.bloom;
    // Screen blending: brightens without blowing out what's already bright.
    return vec4<f32>(decode(1.0 - (1.0 - src.rgb) * (1.0 - clamp(g, vec3<f32>(0.0), vec3<f32>(1.0)))), src.a);
}
