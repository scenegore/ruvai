// Before the effects: take the menus away.
@fragment
fn fragment(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return world_at(vec2<i32>(pos.xy));
}
