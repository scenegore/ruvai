fn noise(at: vec2<f32>) -> f32 {
    let q = fract(vec3<f32>(at.xyx) * 0.1031 + p.frame * 0.0137);
    let r = q + dot(q, q.yzx + 33.33);
    return fract((r.x + r.y) * r.z);
}

@fragment
fn fragment(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let src = texel(vec2<i32>(pos.xy));
    var c = src.rgb * vec3<f32>(1.0 + 0.15 * p.temperature, 1.0, 1.0 - 0.15 * p.temperature);
    c = (c - 0.5) * p.contrast + 0.5 + p.brightness;
    c = pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / p.gamma));

    let vivid = max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b));
    let amount = p.saturation * (1.0 + p.vibrance * (1.0 - clamp(vivid, 0.0, 1.0)));
    c = mix(vec3<f32>(luma(c)), c, amount);

    let off = (pos.xy / p.size - 0.5) * 1.41421356;
    c *= 1.0 - p.vignette * smoothstep(0.25, 1.0, dot(off, off));
    c += (noise(pos.xy) - 0.5) * 0.15 * p.grain;
    return vec4<f32>(decode(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0))), src.a);
}
