// Fast approximate anti-aliasing: finds edges by brightness and blends along them.
@fragment
fn fragment(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let at = vec2<i32>(pos.xy);
    let here = texel(at);
    let nw = luma(texel(at + vec2<i32>(-1, -1)).rgb);
    let ne = luma(texel(at + vec2<i32>(1, -1)).rgb);
    let sw = luma(texel(at + vec2<i32>(-1, 1)).rgb);
    let se = luma(texel(at + vec2<i32>(1, 1)).rgb);
    let m = luma(here.rgb);
    let lo = min(m, min(min(nw, ne), min(sw, se)));
    let hi = max(m, max(max(nw, ne), max(sw, se)));
    if hi - lo < max(0.0312, hi * 0.125) { return vec4<f32>(decode(here.rgb), here.a); }

    var dir = vec2<f32>(-((nw + ne) - (sw + se)), (nw + sw) - (ne + se));
    let reduce = max((nw + ne + sw + se) * 0.03125, 0.0078125);
    let scale = 1.0 / (min(abs(dir.x), abs(dir.y)) + reduce);
    dir = clamp(dir * scale, vec2<f32>(-8.0), vec2<f32>(8.0));

    let near = 0.5 * (between(pos.xy - dir / 6.0) + between(pos.xy + dir / 6.0));
    let far = near * 0.5 + 0.25 * (between(pos.xy - dir * 0.5) + between(pos.xy + dir * 0.5));
    let l = luma(far);
    // Reaching past the edge picked up something else: stay near.
    let c = select(far, near, l < lo || l > hi);
    return vec4<f32>(decode(c), here.a);
}
