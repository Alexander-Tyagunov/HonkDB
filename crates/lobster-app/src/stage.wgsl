// The stage: a table of numbers as solid blocks, drawn by following light.
//
// There is no geometry. Each pixel sends a ray through the grid of blocks, and the ray goes on
// from what it hits. The mean of many frames has soft shadows, reflections, and the light of the
// glowing blocks on their neighbours.

struct Stage {
    // The directions of the camera. `w`: half the width, half the height of the view at distance 1,
    // the distance that is sharp, and the size of the lens.
    right: vec4<f32>,
    up: vec4<f32>,
    back: vec4<f32>,
    eye: vec4<f32>,
    // Columns, rows, half the width and half the depth of the grid.
    grid: vec4<f32>,
    // The part of a cell that its block fills, the height of the highest block, the radius of the
    // edges, and the strength of a glowing block.
    block: vec4<f32>,
    // The number of the frame, the rays for each pixel, 1 on the dark theme, the pointed cell or -1.
    state: vec4<f32>,
    // The distance between the lines of the scale, as a part of the highest block. 0 has no lines.
    scale: vec4<f32>,
    // The colors of a low, a high and a glowing block.
    low: vec4<f32>,
    high: vec4<f32>,
    hot: vec4<f32>,
    // The size of the picture.
    size: vec4<f32>,
};

@group(0) @binding(0) var<uniform> stage: Stage;
// For each cell: the height, the tone, and the part that glows. All from 0 to 1.
@group(0) @binding(1) var cells: texture_2d<f32>;

const FAR: f32 = 1e9;
const PI: f32 = 3.14159265;
const BOUNCES: i32 = 4;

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

var<private> seed: u32;

fn random() -> f32 {
    seed = seed * 747796405u + 2891336453u;
    let word = ((seed >> ((seed >> 28u) + 4u)) ^ seed) * 277803737u;
    return f32((word >> 22u) ^ word) / 4294967296.0;
}

struct Hit {
    far: f32,
    normal: vec3<f32>,
    // The column and the row, or -1 for the floor.
    cell: vec2<i32>,
};

fn cell_at(cell: vec2<i32>) -> vec4<f32> {
    return textureLoad(cells, cell, 0);
}

/// Goes from cell to cell along the ray, and stops at the first block.
fn hit(origin: vec3<f32>, dir_in: vec3<f32>, limit: f32) -> Hit {
    var out: Hit;
    out.far = limit;
    out.cell = vec2(-1);
    // A direction without a zero makes all divisions safe.
    let dir = select(dir_in, vec3(1e-6), abs(dir_in) < vec3(1e-6));
    let inverse = 1.0 / dir;
    if dir.y < 0.0 {
        let floor_far = -origin.y * inverse.y;
        if floor_far > 1e-4 && floor_far < out.far {
            out.far = floor_far;
            out.normal = vec3(0.0, 1.0, 0.0);
        }
    }
    let half_size = stage.grid.zw;
    let top = stage.block.y;
    let a = (vec3(-half_size.x, 0.0, -half_size.y) - origin) * inverse;
    let b = (vec3(half_size.x, top, half_size.y) - origin) * inverse;
    let near3 = min(a, b);
    let far3 = max(a, b);
    let start = max(max(near3.x, near3.y), max(near3.z, 0.0));
    let end = min(min(far3.x, far3.y), min(far3.z, out.far));
    if start >= end { return out; }

    let count = vec2<i32>(stage.grid.xy);
    let size = 2.0 * half_size / stage.grid.xy;
    let entry = origin + dir * (start + 1e-5);
    var cell = clamp(vec2<i32>(floor((entry.xz + half_size) / size)), vec2(0), count - 1);
    let step = select(vec2(-1), vec2(1), dir.xz > vec2(0.0));
    let across = size * abs(inverse.xz);
    let border = (vec2<f32>(cell) + select(vec2(0.0), vec2(1.0), dir.xz > vec2(0.0))) * size - half_size;
    var next = (border - origin.xz) * inverse.xz;
    for (var i = 0; i < 96; i++) {
        let height = cell_at(cell).x * top;
        if height > 0.0 {
            let center = (vec2<f32>(cell) + 0.5) * size - half_size;
            let half_block = size * 0.5 * stage.block.x;
            let low = (vec3(center.x - half_block.x, 0.0, center.y - half_block.y) - origin) * inverse;
            let high = (vec3(center.x + half_block.x, height, center.y + half_block.y) - origin) * inverse;
            let n = min(low, high);
            let f = max(low, high);
            let enter = max(max(n.x, n.y), n.z);
            if enter > 1e-4 && enter < min(min(f.x, f.y), min(f.z, out.far)) {
                out.far = enter;
                out.cell = cell;
                let place = origin + dir * enter;
                // The edges are round for the light, although the block is a box.
                let radius = min(stage.block.z, height * 0.5);
                let extent = vec3(half_block.x, height * 0.5, half_block.y);
                let local = place - vec3(center.x, height * 0.5, center.y);
                let inside = max(abs(local) - (extent - radius), vec3(0.0));
                out.normal = normalize(inside * sign(local) + vec3(0.0, 1e-6, 0.0));
                return out;
            }
        }
        if min(next.x, next.y) > end { break; }
        if next.x < next.y {
            next.x += across.x;
            cell.x += step.x;
        } else {
            next.y += across.y;
            cell.y += step.y;
        }
        if any(cell < vec2(0)) || any(cell >= count) { break; }
    }
    return out;
}

const LAMP: vec3<f32> = vec3<f32>(-3.2, 4.6, 1.4);
const LAMP_SIZE: f32 = 1.5;

/// The light that comes from outside of the stage.
fn sky(dir: vec3<f32>, is_mirror: bool) -> vec3<f32> {
    let is_dark = stage.state.z > 0.5;
    let up = clamp(dir.y, 0.0, 1.0);
    var light = select(vec3(0.62, 0.66, 0.72) + 0.38 * up, (vec3(0.012, 0.014, 0.018) + 0.06 * up * up) * vec3(0.72, 0.88, 1.25), is_dark);
    if is_mirror {
        // The lamp, and a long light at the back that draws the edges.
        let lamp = smoothstep(0.93, 0.97, dot(dir, normalize(LAMP)));
        let strip = smoothstep(0.10, 0.02, abs(dir.y - 0.42)) * smoothstep(0.0, 0.4, -dir.z);
        light += select(1.2, 5.0, is_dark) * lamp + select(0.2, 1.1, is_dark) * strip;
    }
    return light;
}

/// A direction over the surface, more often near the normal.
fn scatter(normal: vec3<f32>) -> vec3<f32> {
    let z = random() * 2.0 - 1.0;
    let angle = random() * 2.0 * PI;
    let r = sqrt(max(0.0, 1.0 - z * z));
    return normalize(normal + vec3(r * cos(angle), r * sin(angle), z) * 0.999);
}

/// The lines of the scale are on a wall behind the blocks, so that the blocks hide them.
fn is_on_scale(origin: vec3<f32>, dir: vec3<f32>, far: f32) -> bool {
    if stage.scale.x <= 0.0 || dir.z >= 0.0 { return false; }
    let away = (-stage.grid.w - 0.12 - origin.z) / dir.z;
    if away <= 0.0 || away >= far { return false; }
    let place = origin + dir * away;
    let step = stage.scale.x * stage.block.y;
    let line = round(place.y / step);
    let pixel = 2.0 * stage.up.w * stage.back.w / stage.size.y;
    return abs(place.x) < stage.grid.z && line >= 1.0 && line * step <= stage.block.y * 1.001
        && abs(place.y - line * step) < pixel;
}

/// The light along one ray, and in `w` how much of it is not the page.
fn follow(origin_in: vec3<f32>, dir_in: vec3<f32>) -> vec4<f32> {
    let is_dark = stage.state.z > 0.5;
    var origin = origin_in;
    var dir = dir_in;
    var part = vec3(1.0);
    var light = vec3(0.0);
    var is_mirror = true;
    var cover = 1.0;
    for (var bounce = 0; bounce < BOUNCES; bounce++) {
        let found = hit(origin, dir, FAR);
        if bounce == 0 && is_on_scale(origin, dir, found.far) && random() < 0.5 {
            return vec4(select(vec3(0.42), vec3(0.16), is_dark), 1.0);
        }
        if found.far >= FAR {
            if bounce == 0 { return vec4(0.0); }
            light += part * sky(dir, is_mirror);
            break;
        }
        let place = origin + dir * found.far;
        var color: vec3<f32>;
        var rough = 0.22;
        var shine = 0.04;
        if found.cell.x < 0 {
            // The floor goes into the page at some distance from the blocks.
            let away = max(abs(place.xz) - stage.grid.zw, vec2(0.0)) / vec2(1.5, 1.3);
            let fade = 1.0 - smoothstep(0.0, 1.0, length(away));
            if bounce == 0 {
                cover = fade;
                if fade <= 0.0 { return vec4(0.0); }
            }
            color = select(vec3(0.80, 0.785, 0.76), vec3(0.026, 0.027, 0.030), is_dark);
            rough = 0.045;
            shine = select(0.03, 0.11, is_dark);
        } else {
            let cell = cell_at(found.cell);
            let index = found.cell.y * i32(stage.grid.x) + found.cell.x;
            let is_pointed = index == i32(stage.state.w);
            color = mix(stage.low.rgb, stage.high.rgb, cell.y);
            color = mix(color, stage.hot.rgb, cell.z);
            // A glowing block is brighter to its top.
            let rise = place.y / max(cell.x * stage.block.y, 1e-3);
            let glow = stage.hot.rgb * stage.block.w * cell.z * (0.35 + 0.65 * rise * rise);
            light += part * min(glow, vec3(12.0));
            if is_pointed { light += part * stage.high.rgb * select(0.12, 0.5, is_dark); }
        }
        let facing = clamp(-dot(found.normal, dir), 0.0, 1.0);
        let mirror = shine + (1.0 - shine) * pow(1.0 - facing, 5.0) * (1.0 - rough);
        origin = place + found.normal * 1e-3;
        if random() < mirror {
            dir = normalize(reflect(dir, found.normal) + (scatter(found.normal) - found.normal) * rough);
            if dot(dir, found.normal) <= 0.0 { dir = scatter(found.normal); }
            is_mirror = true;
            continue;
        }
        part *= color;
        // The lamp is a disk, so that the shadows are soft.
        let angle = random() * 2.0 * PI;
        let r = sqrt(random()) * LAMP_SIZE;
        let lamp = LAMP + vec3(cos(angle) * r, 0.0, sin(angle) * r);
        let to_lamp = lamp - origin;
        let distance = length(to_lamp);
        let sun = to_lamp / distance;
        let reach = dot(found.normal, sun);
        if reach > 0.0 && hit(origin, sun, distance).far >= distance {
            let power = select(17.0, 26.0, is_dark);
            // The lamp is warm and the sky is cool, so that the sides of a block differ.
            light += part * vec3(1.06, 0.97, 0.86) * power * reach * sun.y / (distance * distance);
        }
        dir = scatter(found.normal);
        is_mirror = false;
        // Dark rays stop early.
        let left = max(part.x, max(part.y, part.z));
        if bounce > 0 {
            if random() > left { break; }
            part /= max(left, 1e-3);
        }
    }
    // One very bright ray must not leave a white pixel.
    let peak = max(light.x, max(light.y, light.z));
    return vec4(light * min(1.0, 14.0 / max(peak, 1e-3)) * cover, cover);
}

@fragment
fn trace_fragment(in: Screen) -> @location(0) vec4<f32> {
    let pixel = vec2<u32>(in.at.xy);
    seed = pixel.x * 1973u + pixel.y * 9277u + u32(stage.state.x) * 26699u + 1u;
    _ = random();
    let rays = i32(stage.state.y);
    var sum = vec4(0.0);
    for (var i = 0; i < rays; i++) {
        let at = (in.at.xy + vec2(random(), random()) - 0.5) / stage.size.xy * 2.0 - 1.0;
        let dir = stage.right.xyz * at.x * stage.right.w - stage.up.xyz * at.y * stage.up.w - stage.back.xyz;
        // A lens with a size: only one distance is sharp.
        let angle = random() * 2.0 * PI;
        let r = sqrt(random()) * stage.eye.w;
        let lens = stage.right.xyz * cos(angle) * r + stage.up.xyz * sin(angle) * r;
        sum += follow(stage.eye.xyz + lens, normalize(dir * stage.back.w - lens));
    }
    return sum / f32(rays);
}

// The last step: the sum of all frames as a picture.

@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var soft: sampler;

fn display(color: vec3<f32>) -> vec3<f32> {
    let film = 1.0 - exp(-color * select(1.0, 1.35, stage.state.z > 0.5));
    return pow(max(film, vec3(0.0)), vec3(1.0 / 2.2));
}

@fragment
fn show_fragment(in: Screen) -> @location(0) vec4<f32> {
    // The floor goes into the page before the edge of the picture.
    let away = min(in.uv, 1.0 - in.uv) * stage.size.xy / stage.size.y;
    let edge = smoothstep(0.0, 0.16, away.y) * smoothstep(0.0, 0.12, away.x);
    let base = textureSampleLevel(picture, soft, in.uv, 0.0);
    var out = display(base.rgb / max(base.a, 1e-4)) * base.a;
    if stage.state.z > 0.5 {
        // A bright place shines over its neighbours, as in a camera.
        var halo = vec3(0.0);
        for (var i = 1; i <= 40; i++) {
            let r = sqrt(f32(i) / 40.0);
            let angle = f32(i) * 2.39996;
            let offset = vec2(cos(angle), sin(angle)) * r * 0.10 * vec2(stage.size.y / stage.size.x, 1.0);
            let near = textureSampleLevel(picture, soft, in.uv + offset, 0.0).rgb;
            halo += max(near - 0.9, vec3(0.0)) * (1.0 - r) * (1.0 - r);
        }
        out += (1.0 - exp(-halo * 0.035)) * (1.0 - out * 0.5);
    }
    return vec4(out, base.a) * edge;
}
