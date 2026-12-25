// Ambient shadows: how much of what's around a point covers it. Kept in alpha
// for `ao_apply` to smooth.
@fragment
fn fragment(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let src = textureLoad(picture, vec2<i32>(pos.xy), 0).rgb;
    if pos.y < p.top { return vec4<f32>(src, 1.0); }
    let z = distance_at(pos.xy);
    if z > 600.0 { return vec4<f32>(src, 1.0); }
    let here = place(pos.xy, z);
    let n = facing(pos.xy, here);
    let radius = 2.5;
    let reach = clamp(radius / (z * VIEW) * (p.size.y - p.top) * 0.5, 3.0, 160.0);
    let turn = pattern(pos.xy) * 6.2831853;
    var covered = 0.0;
    for (var i = 0; i < 14; i++) {
        let f = (f32(i) + 0.5) / 14.0;
        let a = turn + f * 6.2831853 * 5.0;
        let at = pos.xy + vec2<f32>(cos(a), sin(a)) * reach * f;
        if at.x < 0.0 || at.x >= p.size.x || at.y < p.top || at.y >= p.size.y { continue; }
        let v = place(at, distance_at(at)) - here;
        let dd = dot(v, v);
        // Nothing further than the radius counts, so near things don't cast
        // a dark outline on the background.
        let range = max(0.0, 1.0 - dd / (radius * radius));
        covered += range * max(0.0, dot(v, n) / sqrt(dd + 0.0001) - 0.08);
    }
    let open = clamp(1.0 - covered / 14.0 * 3.2, 0.0, 1.0);
    return vec4<f32>(src, mix(open, 1.0, smoothstep(300.0, 600.0, z)));
}
