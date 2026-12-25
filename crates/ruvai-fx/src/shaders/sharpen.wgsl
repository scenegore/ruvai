// Contrast-adaptive sharpening, after AMD's CAS: less where contrast is
// already high, so edges don't get halos.
@fragment
fn fragment(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let at = vec2<i32>(pos.xy);
    let e = texel(at);
    let b = texel(at + vec2<i32>(0, -1)).rgb;
    let d = texel(at + vec2<i32>(-1, 0)).rgb;
    let f = texel(at + vec2<i32>(1, 0)).rgb;
    let h = texel(at + vec2<i32>(0, 1)).rgb;
    let lo = min(e.rgb, min(min(b, d), min(f, h)));
    let hi = max(e.rgb, max(max(b, d), max(f, h)));
    let room = clamp(min(lo, 1.0 - hi) / max(hi, vec3<f32>(0.0001)), vec3<f32>(0.0), vec3<f32>(1.0));
    let w = -sqrt(room) * mix(0.0, 0.2, p.sharpen);
    let c = (e.rgb + (b + d + f + h) * w) / (1.0 + 4.0 * w);
    return vec4<f32>(decode(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0))), e.a);
}
