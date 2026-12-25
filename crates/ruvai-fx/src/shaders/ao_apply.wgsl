@fragment
fn fragment(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let at = vec2<i32>(pos.xy);
    let src = texel(at).rgb;
    if pos.y < p.top { return vec4<f32>(decode(src), 1.0); }
    let z = distance_at(pos.xy);
    var sum = 0.0;
    var weight = 0.0001;
    for (var y = -2; y < 2; y++) {
        for (var x = -2; x < 2; x++) {
            let o = vec2<i32>(x, y);
            let w = max(0.0, 1.0 - abs(distance_at(pos.xy + vec2<f32>(o)) - z) / (0.03 * z + 0.05));
            sum += texel(at + o).a * w;
            weight += w;
        }
    }
    let open = select(1.0, sum / weight, weight > 0.5);
    // Bright places are lit directly; ambient shadow shows less there.
    let amount = p.ao * (1.0 - 0.5 * luma(src));
    return vec4<f32>(decode(src * mix(1.0, open, amount)), 1.0);
}
