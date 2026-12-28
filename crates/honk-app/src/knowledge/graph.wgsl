// The knowledge as many small dots on black.

struct Stage {
    view: mat4x4<f32>,
    // The size of the picture in pixels, the pixels of a length of 1 at the distance 1, and how far
    // the dots are on the way to their places.
    frame: vec4<f32>,
    // The distance where the dots begin to get dark, where they are the darkest, and the radius of the
    // largest dot in pixels: a sphere stays a cloud of small dots also when it is near.
    fog: vec4<f32>,
};

@group(0) @binding(0) var<uniform> stage: Stage;
// Two texels for each part. First: its color and its light. Second: how far its bright color
// reaches along it, how much larger its dots are, and its bright light.
@group(0) @binding(1) var looks: texture_2d<f32>;

const HOT: vec3<f32> = vec3(0.945, 0.416, 0.318);

struct Dot {
    @location(0) place: vec3<f32>,
    @location(1) size: f32,
    // The part, the own light of the dot, its place along the part, and a random number.
    @location(2) look: vec4<f32>,
};

struct Shown {
    @builtin(position) at: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) pixels: f32,
};

fn texel(i: u32) -> vec4<f32> {
    let width = textureDimensions(looks).x;
    return textureLoad(looks, vec2(i % width, i / width), 0);
}

@vertex
fn dot_vertex(@builtin(vertex_index) corner: u32, dot: Dot) -> Shown {
    var corners = array<vec2<f32>, 6>(
        vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0),
        vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0),
    );
    let uv = corners[corner];
    let part = u32(dot.look.x);
    let look = texel(part * 2u);
    let more = texel(part * 2u + 1u);
    let is_hot = dot.look.z <= more.x;
    let color = select(look.rgb, HOT, is_hot);
    let light = select(look.a, more.z, is_hot);

    // The dots come together from the space around them.
    let late = clamp(stage.frame.w * 1.5 - dot.look.w * 0.5, 0.0, 1.0);
    let far = pow(1.0 - late, 3.0);
    let a = dot.look.w * 6.2832;
    let b = fract(dot.look.w * 57.31) * 2.0 - 1.0;
    let away = vec3(cos(a) * sqrt(1.0 - b * b), b, sin(a) * sqrt(1.0 - b * b));
    let place = dot.place + away * far * 0.9;

    var out: Shown;
    var at = stage.view * vec4(place, 1.0);
    let pixels = dot.size * more.y * stage.frame.z / max(at.w, 0.01);
    // A dot is never smaller than a pixel. It gets darker in place of that.
    let shown = clamp(pixels, 0.85, stage.fog.z * more.y);
    let depth = clamp((at.w - stage.fog.x) / (stage.fog.y - stage.fog.x), 0.0, 1.0);
    // A dot directly before the eye must not cover the picture.
    let near = clamp((at.w - 0.05) / 0.12, 0.0, 1.0);
    let small = clamp(pixels / shown, 0.4, 1.0);
    let alpha = clamp(light * dot.look.y * small * near * (1.0 - 0.72 * depth) * late, 0.0, 1.0);
    let rim = shown + 0.75;
    at = vec4(at.xy + uv * rim * 2.0 / stage.frame.xy * at.w, at.zw);
    out.at = at;
    out.uv = uv * rim;
    out.pixels = shown;
    out.color = vec4(color, alpha);
    return out;
}

@fragment
fn dot_fragment(in: Shown) -> @location(0) vec4<f32> {
    let cover = clamp(in.pixels + 0.5 - length(in.uv), 0.0, 1.0);
    let alpha = in.color.a * cover;
    if alpha <= 0.002 { discard; }
    return vec4(in.color.rgb * alpha, alpha);
}
