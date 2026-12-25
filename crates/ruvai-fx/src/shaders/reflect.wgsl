// Reflections of what's on screen. The picture doesn't say what is shiny, so
// surfaces reflect as polished ones do: more the flatter they're looked along.
@fragment
fn fragment(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let src = texel(vec2<i32>(pos.xy)).rgb;
    let plain = vec4<f32>(decode(src), 1.0);
    if pos.y < p.top { return plain; }
    let z = distance_at(pos.xy);
    if z > 800.0 { return plain; }
    let here = place(pos.xy, z);
    let n = facing(pos.xy, here);
    let look = normalize(here);
    let dir = reflect(look, n);
    let flat_on = clamp(-dot(look, n), 0.0, 1.0);
    let shine = 0.04 + 0.96 * pow(1.0 - flat_on, 3.0);
    let strength = p.reflect * shine * smoothstep(800.0, 400.0, z);
    // Straight back at the viewer there is nothing on screen to show.
    if strength < 0.01 || dir.z < -0.2 { return plain; }

    let jitter = pattern(pos.xy);
    var step = 0.02 * z + 0.05;
    var t = step * (0.5 + jitter);
    var before = 0.0;
    var hit = -1.0;
    for (var i = 0; i < 36; i++) {
        let v = here + n * 0.01 * z + dir * t;
        if v.z < NEAR { break; }
        let at = pixel(v);
        if at.x < 0.0 || at.x >= p.size.x || at.y < p.top || at.y >= p.size.y { break; }
        let behind = v.z - distance_at(at);
        if behind > 0.0 && behind < step * 2.0 + 0.5 {
            hit = t;
            break;
        }
        before = t;
        step *= 1.16;
        t += step;
    }
    if hit < 0.0 { return plain; }
    // Halve in on the exact place.
    var lo = before;
    for (var i = 0; i < 5; i++) {
        let mid = (lo + hit) * 0.5;
        let v = here + n * 0.01 * z + dir * mid;
        if v.z > distance_at(pixel(v)) { hit = mid; } else { lo = mid; }
    }
    let at = pixel(here + n * 0.01 * z + dir * hit);
    let seen = encode(textureSampleLevel(picture, smooth_sampler, at / p.size, clamp(hit / z * 2.0, 0.0, 2.5)).rgb);
    // Fade out towards the picture's edges, where reflections run out.
    let e = abs((at - vec2<f32>(0.0, p.top)) / vec2<f32>(p.size.x, p.size.y - p.top) - 0.5) * 2.0;
    let edge = (1.0 - smoothstep(0.75, 1.0, e.x)) * (1.0 - smoothstep(0.75, 1.0, e.y));
    return vec4<f32>(decode(mix(src, seen, clamp(strength * edge, 0.0, 0.85))), 1.0);
}
