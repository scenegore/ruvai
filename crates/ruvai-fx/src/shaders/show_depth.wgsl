// For setting up: near is white. The strip on the right shows which way
// surfaces face.
@fragment
fn fragment(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    if pos.y < p.top { return vec4<f32>(1.0, 0.0, 0.0, 1.0); }
    let z = distance_at(pos.xy);
    if pos.x > p.size.x * 0.5 {
        return vec4<f32>(decode(facing(pos.xy, place(pos.xy, z)) * 0.5 + 0.5), 1.0);
    }
    return vec4<f32>(decode(vec3<f32>(1.0 - log2(1.0 + z) / 12.3)), 1.0);
}
