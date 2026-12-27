// The 3D view: records as lit spheres over a floor, with a soft glow.

struct Scene {
    view: mat4x4<f32>,
    // The directions of the camera in the world. `w` of `right` is the radius of a point.
    right: vec4<f32>,
    up: vec4<f32>,
    // x: progress of the movement, y: selected group or -1, z: record under the pointer or -1,
    // w: 1 on the dark theme.
    state: vec4<f32>,
    // The size of the picture in pixels, the height of the floor, and the strength of its light.
    frame: vec4<f32>,
    fog: vec4<f32>,
    colors: array<vec4<f32>, 4>,
};

@group(0) @binding(0) var<uniform> scene: Scene;

struct Point {
    @builtin(vertex_index) corner: u32,
    @builtin(instance_index) index: u32,
    @location(0) start: vec3<f32>,
    @location(1) end: vec3<f32>,
    // The group, and a random number that makes each point leave at its own time.
    @location(2) kind: vec2<f32>,
};

struct Dot {
    @builtin(position) at: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec3<f32>,
    // How far the point is (0 near, 1 far), and its own light.
    @location(2) look: vec2<f32>,
};

const STAGGER: f32 = 0.45;

// The same rule as `morph` in space.rs, which finds the point under the pointer.
fn morph(p: Point) -> vec3<f32> {
    let t = clamp(scene.state.x * (1.0 + STAGGER) - p.kind.y * STAGGER, 0.0, 1.0);
    let eased = t * t * (3.0 - 2.0 * t);
    return mix(p.start, p.end, eased);
}

fn corner_of(i: u32) -> vec2<f32> {
    var corners = array<vec2<f32>, 6>(
        vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0),
        vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0),
    );
    return corners[i];
}

@vertex
fn dot_vertex(p: Point) -> Dot {
    let uv = corner_of(p.corner);
    let is_pointed = scene.state.z >= 0.0 && u32(scene.state.z) == p.index;
    let is_quiet = scene.state.y >= 0.0 && scene.state.y != p.kind.x;
    var radius = scene.right.w;
    if is_pointed { radius *= 2.4; } else if is_quiet { radius *= 0.55; }
    let center = morph(p);
    let place = center + (scene.right.xyz * uv.x + scene.up.xyz * uv.y) * radius;
    var out: Dot;
    out.at = scene.view * vec4(place, 1.0);
    out.uv = uv;
    out.color = scene.colors[u32(p.kind.x)].rgb;
    if is_quiet { out.color = mix(scene.fog.rgb, out.color, 0.12); }
    let distance = clamp((out.at.w - scene.fog.w) / 3.4, 0.0, 1.0);
    out.look = vec2(distance, select(0.0, 1.0, is_pointed));
    return out;
}

@fragment
fn dot_fragment(in: Dot) -> @location(0) vec4<f32> {
    let r = length(in.uv);
    let edge = fwidth(r);
    // The share of the samples that the edge covers.
    let cover = 1.0 - smoothstep(1.0 - edge * 1.4, 1.0, r);
    if cover <= 0.0 { discard; }
    let normal = vec3(in.uv, sqrt(max(0.0, 1.0 - r * r)));
    let sun = normalize(vec3(-0.45, 0.75, 0.6));
    let diffuse = max(dot(normal, sun), 0.0);
    let shine = pow(max(dot(normal, normalize(sun + vec3(0.0, 0.0, 1.0))), 0.0), 36.0);
    let rim = pow(1.0 - normal.z, 3.0);
    var color = in.color * (0.42 + 0.72 * diffuse) + shine * 0.28 + in.color * rim * 0.35;
    color = mix(color, scene.fog.rgb, in.look.x * 0.62);
    color += in.color * in.look.y * 1.8;
    return vec4(color, cover);
}

// The light of each point on the floor. Many points in one place make a bright place.
struct Pool {
    @builtin(position) at: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn pool_vertex(p: Point) -> Pool {
    let uv = corner_of(p.corner);
    let center = morph(p);
    let height = center.y - scene.frame.z;
    let radius = scene.right.w * 3.2 + height * 0.05;
    let place = vec3(center.x + uv.x * radius, scene.frame.z, center.z + uv.y * radius);
    var out: Pool;
    out.at = scene.view * vec4(place, 1.0);
    out.uv = uv;
    let is_quiet = scene.state.y >= 0.0 && scene.state.y != p.kind.x;
    let strength = scene.frame.w * select(1.0, 0.1, is_quiet) / (1.0 + height * 1.5);
    let tint = select(scene.fog.rgb * 0.45, scene.colors[u32(p.kind.x)].rgb, scene.state.w > 0.5);
    out.color = vec4(tint, strength);
    return out;
}

@fragment
fn pool_fragment(in: Pool) -> @location(0) vec4<f32> {
    let fall = max(0.0, 1.0 - dot(in.uv, in.uv));
    let alpha = in.color.a * fall * fall;
    return vec4(in.color.rgb * alpha, alpha);
}

struct Line {
    @builtin(vertex_index) corner: u32,
    @location(0) start: vec3<f32>,
    @location(1) end: vec3<f32>,
    @location(2) color: vec4<f32>,
};

struct Stroke {
    @builtin(position) at: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn line_vertex(line: Line) -> Stroke {
    let a = scene.view * vec4(line.start, 1.0);
    let b = scene.view * vec4(line.end, 1.0);
    let uv = corner_of(line.corner);
    let size = scene.frame.xy;
    let along = normalize((b.xy / b.w - a.xy / a.w) * size + vec2(1e-5, 0.0));
    let across = vec2(-along.y, along.x) / size * 1.6;
    var out: Stroke;
    out.at = select(a, b, uv.x > 0.0);
    out.at = vec4(out.at.xy + across * uv.y * out.at.w, out.at.zw);
    out.color = line.color;
    return out;
}

@fragment
fn line_fragment(in: Stroke) -> @location(0) vec4<f32> {
    return vec4(in.color.rgb * in.color.a, in.color.a);
}

// Passes over the full picture.

@group(1) @binding(0) var near: texture_2d<f32>;
@group(1) @binding(1) var smooth_sampler: sampler;
@group(1) @binding(2) var glow_1: texture_2d<f32>;
@group(1) @binding(3) var glow_2: texture_2d<f32>;
@group(1) @binding(4) var glow_3: texture_2d<f32>;

struct Screen {
    @builtin(position) at: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn screen_vertex(@builtin(vertex_index) i: u32) -> Screen {
    let uv = vec2(f32((i << 1u) & 2u), f32(i & 2u));
    var out: Screen;
    out.at = vec4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

// Half the size, with a wide and soft filter.
@fragment
fn shrink_fragment(in: Screen) -> @location(0) vec4<f32> {
    let step = 1.0 / vec2<f32>(textureDimensions(near));
    var sum = vec4(0.0);
    var weights = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let offset = vec2(f32(x), f32(y));
            let weight = exp(-dot(offset, offset) * 0.32);
            sum += textureSampleLevel(near, smooth_sampler, in.uv + offset * step * 1.5, 0.0) * weight;
            weights += weight;
        }
    }
    return sum / weights;
}

@fragment
fn join_fragment(in: Screen) -> @location(0) vec4<f32> {
    let base = textureSampleLevel(near, smooth_sampler, in.uv, 0.0);
    var color = base.rgb;
    if scene.state.w > 0.5 {
        let glow = textureSampleLevel(glow_1, smooth_sampler, in.uv, 0.0).rgb * 0.30
            + textureSampleLevel(glow_2, smooth_sampler, in.uv, 0.0).rgb * 0.26
            + textureSampleLevel(glow_3, smooth_sampler, in.uv, 0.0).rgb * 0.24;
        color += glow * 0.12;
        // Bright places keep their color and do not become white.
        color = color / (1.0 + max(max(color.r, max(color.g, color.b)) - 0.85, 0.0));
    }
    // egui mixes colors in gamma space.
    if scene.state.w < 0.5 {
        // Without this, a weak shadow on a light background becomes a light.
        let alpha = max(base.a, 1e-4);
        return vec4(pow(max(color / alpha, vec3(0.0)), vec3(1.0 / 2.2)) * base.a, base.a);
    }
    return vec4(pow(max(color, vec3(0.0)), vec3(1.0 / 2.2)), base.a);
}
