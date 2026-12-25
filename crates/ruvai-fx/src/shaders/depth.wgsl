// Shared by the effects that know how far away things are.
@group(1) @binding(0) var depth_picture: texture_2d<f32>;

// Half the picture's height at distance 1, for Roblox's 70 degree view.
const VIEW: f32 = 0.7;
// Roblox's near plane, in studs.
const NEAR: f32 = 0.5;
const SKY: f32 = 5000.0;

/// Distance in studs, at a place in the window (pixels).
fn distance_at(at: vec2<f32>) -> f32 {
    let inside = vec2<f32>(at.x, at.y - p.top) / vec2<f32>(p.size.x, p.size.y - p.top);
    let t = vec2<i32>(clamp(inside, vec2<f32>(0.0), vec2<f32>(1.0)) * p.depth_area);
    let d = textureLoad(depth_picture, clamp(t, vec2<i32>(0), vec2<i32>(p.depth_area) - 1), 0).r;
    let near = select(1.0 - d, d, p.reversed > 0.5);
    return min(NEAR / max(near, 0.00001), SKY * 2.0);
}

fn place(at: vec2<f32>, z: f32) -> vec3<f32> {
    let h = p.size.y - p.top;
    let c = (at - vec2<f32>(p.size.x * 0.5, p.top + h * 0.5)) / (h * 0.5);
    return vec3<f32>(c * VIEW * z, z);
}

fn pixel(v: vec3<f32>) -> vec2<f32> {
    let h = p.size.y - p.top;
    return v.xy / (v.z * VIEW) * h * 0.5 + vec2<f32>(p.size.x * 0.5, p.top + h * 0.5);
}

/// The way a surface faces, from the nearer neighbour on each side so edges
/// don't bend it.
fn facing(at: vec2<f32>, here: vec3<f32>) -> vec3<f32> {
    let x = vec2<f32>(1.0, 0.0);
    let y = vec2<f32>(0.0, 1.0);
    let l = here - place(at - x, distance_at(at - x));
    let r = place(at + x, distance_at(at + x)) - here;
    let u = here - place(at - y, distance_at(at - y));
    let d = place(at + y, distance_at(at + y)) - here;
    let dx = select(r, l, abs(l.z) < abs(r.z));
    let dy = select(d, u, abs(u.z) < abs(d.z));
    return normalize(cross(dy, dx));
}

/// Changes from pixel to pixel in a 4x4 pattern, which `ao_apply` averages out.
fn pattern(at: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(at) % 4.0, vec2<f32>(0.06711056, 0.00583715)) * 16.0));
}
