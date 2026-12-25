// After the effects: the shown picture again wherever a menu changed it.
@fragment
fn fragment(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let at = vec2<i32>(pos.xy);
    let now = textureLoad(shown, at, 0);
    if pos.y < p.top { return now; }
    let d = abs(now.rgb - world_at(at).rgb);
    let menu = smoothstep(0.002, 0.02, max(d.r, max(d.g, d.b)));
    return vec4<f32>(mix(textureLoad(picture, at, 0).rgb, now.rgb, menu), now.a);
}
