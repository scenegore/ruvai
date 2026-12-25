@group(1) @binding(1) var world: texture_2d<f32>;
@group(1) @binding(2) var shown: texture_2d<f32>;

/// The world without menus here, or the shown picture where there's none (a
/// title bar).
fn world_at(at: vec2<i32>) -> vec4<f32> {
    let y = at.y - i32(p.top + 0.5);
    let size = vec2<i32>(textureDimensions(world));
    if y < 0 || y >= size.y || at.x >= size.x { return textureLoad(shown, at, 0); }
    return textureLoad(world, vec2<i32>(at.x, y), 0);
}
