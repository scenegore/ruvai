// Depth of field: sharp at the distance of what's in the middle of the view.
fn blur_at(z: f32, focus: f32) -> f32 {
    return clamp(abs(1.0 / focus - 1.0 / z) * focus * 1.4 - 0.25, 0.0, 1.0);
}

@fragment
fn fragment(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let src = texel(vec2<i32>(pos.xy)).rgb;
    if pos.y < p.top { return vec4<f32>(decode(src), 1.0); }
    let middle = vec2<f32>(p.size.x, p.size.y + p.top) * 0.5;
    var focus = 0.0;
    for (var i = 0; i < 9; i++) {
        let o = vec2<f32>(f32(i % 3) - 1.0, f32(i / 3) - 1.0) * p.size.y * 0.03;
        focus += 1.0 / distance_at(middle + o);
    }
    // The player's own character stands near the middle: focus no closer.
    focus = max(9.0 / focus, 12.0);
    let z = distance_at(pos.xy);
    let b = blur_at(z, focus) * p.dof;
    let radius = b * p.size.y * 0.012;
    if radius < 0.6 { return vec4<f32>(decode(src), 1.0); }
    var sum = src;
    var weight = 1.0;
    for (var i = 1; i < 22; i++) {
        let r = sqrt(f32(i) / 22.0) * radius;
        let a = f32(i) * 2.3999632;
        let at = pos.xy + vec2<f32>(cos(a), sin(a)) * r;
        let there = distance_at(at);
        // Sharp things in front keep their edges.
        let w = select(1.0, blur_at(there, focus) * p.dof, there < z);
        sum += encode(textureSampleLevel(picture, smooth_sampler, at / p.size, log2(max(radius * 0.35, 1.0))).rgb) * w;
        weight += w;
    }
    return vec4<f32>(decode(sum / weight), 1.0);
}
