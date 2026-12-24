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
    // The size of the picture, and the part of it in the image: 0 is only the quick drawing.
    size: vec4<f32>,
    // The place and the size of the area in the window, in pixels.
    place: vec4<f32>,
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
    var light = select(vec3(0.62, 0.66, 0.72) + 0.38 * up, (vec3(0.012, 0.014, 0.018) + 0.06 * up * up) * vec3(0.90, 0.72, 1.60), is_dark);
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
            color = select(vec3(0.86, 0.80, 0.70), vec3(0.026, 0.016, 0.056), is_dark);
            rough = 0.045;
            shine = select(0.03, 0.11, is_dark);
        } else {
            let cell = cell_at(found.cell);
            color = mix(stage.low.rgb, stage.high.rgb, cell.y);
            color = mix(color, stage.hot.rgb, cell.z);
            // A glowing block is brighter to its top.
            let rise = place.y / max(cell.x * stage.block.y, 1e-3);
            let glow = stage.hot.rgb * stage.block.w * cell.z * (0.35 + 0.65 * rise * rise);
            light += part * min(glow, vec3(12.0));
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

// The quick drawing: the same scene without chance, so that it has no grain. The window shows it
// while something moves, until the mean of the frames is clean.

/// The light at a place, with a fixed set of places on the lamp.
fn lit(place: vec3<f32>, normal: vec3<f32>, turn: f32) -> vec3<f32> {
    let is_dark = stage.state.z > 0.5;
    let power = select(17.0, 26.0, is_dark);
    var sum = 0.0;
    for (var i = 0; i < 6; i++) {
        let angle = f32(i) * 2.39996 + turn;
        let r = sqrt((f32(i) + 0.5) / 6.0) * LAMP_SIZE;
        let to_lamp = LAMP + vec3(cos(angle) * r, 0.0, sin(angle) * r) - place;
        let distance = length(to_lamp);
        let sun = to_lamp / distance;
        let reach = dot(normal, sun);
        if reach > 0.0 && hit(place, sun, distance).far >= distance {
            sum += power * reach * sun.y / (distance * distance);
        }
    }
    // Less of the sky reaches a low place.
    let open = mix(0.45, 1.0, clamp(place.y / stage.block.y * 2.0, 0.0, 1.0)) * (0.6 + 0.4 * normal.y);
    let around = select(vec3(0.70, 0.73, 0.78), vec3(0.060, 0.050, 0.105), is_dark);
    return vec3(1.06, 0.97, 0.86) * sum / 6.0 + around * open;
}

/// The color of what a ray hit, and its own light.
fn surface(found: Hit, place: vec3<f32>, turn: f32) -> vec3<f32> {
    let is_dark = stage.state.z > 0.5;
    let origin = place + found.normal * 1e-3;
    if found.cell.x < 0 {
        let color = select(vec3(0.86, 0.80, 0.70), vec3(0.026, 0.016, 0.056), is_dark);
        return color * lit(origin, found.normal, turn);
    }
    let cell = cell_at(found.cell);
    let color = mix(mix(stage.low.rgb, stage.high.rgb, cell.y), stage.hot.rgb, cell.z);
    let rise = place.y / max(cell.x * stage.block.y, 1e-3);
    let glow = stage.hot.rgb * stage.block.w * cell.z * (0.35 + 0.65 * rise * rise);
    return color * lit(origin, found.normal, turn) + glow;
}

fn quick(at: vec2<f32>, turn: f32) -> vec4<f32> {
    let is_dark = stage.state.z > 0.5;
    let origin = stage.eye.xyz;
    let dir = ray_at(at);
    let found = hit(origin, dir, FAR);
    if is_on_scale(origin, dir, found.far) { return vec4(select(vec3(0.42), vec3(0.16), is_dark) * 0.5, 0.5); }
    if found.far >= FAR { return vec4(0.0); }
    let place = origin + dir * found.far;
    var cover = 1.0;
    var shine = 0.04;
    if found.cell.x < 0 {
        let away = max(abs(place.xz) - stage.grid.zw, vec2(0.0)) / vec2(1.5, 1.3);
        cover = 1.0 - smoothstep(0.0, 1.0, length(away));
        if cover <= 0.0 { return vec4(0.0); }
        shine = select(0.03, 0.11, is_dark);
    }
    let facing = clamp(-dot(found.normal, dir), 0.0, 1.0);
    let mirror = shine + (1.0 - shine) * pow(1.0 - facing, 5.0) * 0.8;
    let back = reflect(dir, found.normal);
    let seen = hit(place + found.normal * 1e-3, back, FAR);
    var image = sky(back, false);
    if seen.far < FAR { image = surface(seen, place + back * seen.far, turn); }
    return vec4(mix(surface(found, place, turn), image, mirror), 1.0) * cover;
}

fn ray_at(at: vec2<f32>) -> vec3<f32> {
    let side = at * 2.0 - 1.0;
    return normalize(stage.right.xyz * side.x * stage.right.w - stage.up.xyz * side.y * stage.up.w - stage.back.xyz);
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
    // The place in the area comes from the window. The part of the area outside of the window must
    // not change it.
    let uv = (in.at.xy - stage.place.xy) / stage.place.zw;
    // The floor goes into the page before the edge of the picture.
    let away = min(uv, 1.0 - uv) * stage.place.zw / stage.place.w;
    let edge = smoothstep(0.0, 0.16, away.y) * smoothstep(0.0, 0.12, away.x);
    var base = vec4(0.0);
    var out = vec3(0.0);
    let clean = stage.size.z;
    if clean > 0.0 {
        base = textureSampleLevel(picture, soft, uv, 0.0);
        out = display(base.rgb / max(base.a, 1e-4)) * base.a;
    }
    if clean < 1.0 {
        // Two places in each pixel make the edges smooth.
        let pixel = 1.0 / stage.place.zw;
        let a = quick(uv + vec2(0.25, 0.25) * pixel, 0.0);
        let b = quick(uv - vec2(0.25, 0.25) * pixel, 1.2);
        let cover = (a.a + b.a) * 0.5;
        let color = (display(a.rgb / max(a.a, 1e-4)) * a.a + display(b.rgb / max(b.a, 1e-4)) * b.a) * 0.5;
        base = mix(vec4(0.0, 0.0, 0.0, cover), base, clean);
        out = mix(color, out, clean);
    }
    if stage.state.w >= 0.0 {
        let found = hit(stage.eye.xyz, ray_at(uv), FAR);
        if found.cell.x >= 0 && found.cell.y * i32(stage.grid.x) + found.cell.x == i32(stage.state.w) {
            out = mix(out, vec3(1.0), 0.22);
        }
    }
    if stage.state.z > 0.5 {
        // A bright place shines over its neighbours, as in a camera.
        var halo = vec3(0.0);
        for (var i = 1; i <= 40; i++) {
            let r = sqrt(f32(i) / 40.0);
            let angle = f32(i) * 2.39996;
            let offset = vec2(cos(angle), sin(angle)) * r * 0.10 * vec2(stage.place.w / stage.place.z, 1.0);
            let near = textureSampleLevel(picture, soft, uv + offset, 0.0).rgb;
            halo += clean * max(near - 0.9, vec3(0.0)) * (1.0 - r) * (1.0 - r);
        }
        out += (1.0 - exp(-halo * 0.035)) * (1.0 - out * 0.5);
    }
    return vec4(out, base.a) * edge;
}
