// The programs for the graphics processor, and the meshes. stage.js decides what to draw and when.

const COMMON = `#version 300 es
precision highp float;
precision highp sampler2DShadow;
uniform mat4 view, light;
uniform vec3 half_, eye, sun, hotAt, low, high, hot, base;
uniform float isDark, mirror, hotOn;
uniform vec2 cells;
`;

const BLOCK_VERTEX = `${COMMON}
layout(location = 0) in vec3 corner;
layout(location = 1) in vec3 normal;
// Column, row, height from 0 to 1, and 1 for the highest block.
layout(location = 2) in vec4 cell;
out vec3 at, side, unit;
out vec2 state;
void main() {
  vec2 size = 2.0 * half_.xz / cells;
  vec2 middle = (cell.xy + 0.5) * size - half_.xz;
  vec2 wide = size * vec2(0.80, 0.62) * 0.5;
  float tall = max(cell.z, 0.006) * half_.y;
  at = vec3(middle.x + corner.x * wide.x, corner.y * tall, middle.y + corner.z * wide.y);
  unit = vec3(corner.x * wide.x, corner.y * tall, corner.z * wide.y);
  side = normal;
  state = vec2(cell.z, cell.w);
  gl_Position = view * vec4(at * vec3(1.0, mirror, 1.0), 1.0);
}`;

const SHADE = `
uniform sampler2DShadow shadows;
// How much of the sun reaches a place: 16 samples around it make a soft edge.
float sunAt(vec3 at, vec3 side) {
  vec4 seen = light * vec4(at + side * 0.012, 1.0);
  vec3 place = seen.xyz * 0.5 + 0.5;
  if (any(lessThan(place, vec3(0.0))) || any(greaterThan(place, vec3(1.0)))) return 1.0;
  float sum = 0.0;
  float turn = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715)))) * 6.2831853;
  for (int i = 0; i < 16; i++) {
    float r = sqrt((float(i) + 0.5) / 16.0) * 0.006;
    float a = float(i) * 2.3999632 + turn;
    sum += texture(shadows, vec3(place.xy + r * vec2(cos(a), sin(a)), place.z - 0.0012));
  }
  return sum / 16.0;
}
// The highest block shines on the things near it.
vec3 glow(vec3 at, vec3 side) {
  vec3 to = hotAt - at;
  float far = dot(to, to);
  float facing = max(dot(normalize(to), side) * 0.7 + 0.3, 0.0);
  return hot * hot * hotOn * facing * mix(0.16, 0.34, isDark) / (0.12 + far * 3.0);
}
vec3 show(vec3 color) { return pow(clamp(color, 0.0, 1.0), vec3(1.0 / 2.2)); }
`;

const BLOCK_FRAGMENT = `${COMMON}${SHADE}
in vec3 at, side, unit;
in vec2 state;
out vec4 result;
void main() {
  vec3 n = normalize(side);
  vec3 toEye = normalize(eye - at);
  vec3 paint = pow(mix(low, high, pow(state.x, 0.8)), vec3(2.2));
  vec2 size = 2.0 * half_.xz / cells * vec2(0.80, 0.62) * 0.5;
  // A thin light edge, as on a real block with a small bevel.
  vec3 inside = vec3(size.x - abs(unit.x), max(state.x, 0.006) * half_.y - unit.y, size.y - abs(unit.z)) + abs(n);
  float edge = 1.0 - smoothstep(0.0, 0.016, min(min(inside.x, inside.y), inside.z));
  float day = max(dot(n, sun), 0.0) * sunAt(at, n);
  float sky = 0.5 + 0.5 * n.y;
  // Less light comes between the blocks, near the floor.
  float open = n.y > 0.5 ? 1.0 : mix(0.45, 1.0, smoothstep(0.0, 0.5, at.y));
  float shine = pow(max(dot(n, normalize(sun + toEye)), 0.0), 40.0) * day;
  vec3 warm = mix(vec3(1.0, 0.98, 0.94), vec3(1.0, 0.90, 0.78), isDark);
  vec3 color = paint * (mix(0.55, 0.30, isDark) * mix(0.55, 1.0, sky) * open + warm * day * mix(0.62, 1.25, isDark));
  color += shine * 0.10 + edge * paint * mix(0.18, 0.5, isDark) * open + paint * glow(at, n) * 5.0;
  vec3 fire = hot * hot * (0.80 + 0.35 * day + 0.22 * edge) * mix(0.75, 1.0, open);
  color = mix(color, fire, state.y);
  result = vec4(show(color), 1.0);
}`;

const FLOOR_VERTEX = `${COMMON}
layout(location = 0) in vec3 corner;
out vec3 at;
void main() {
  at = vec3(corner.x * (half_.x + 2.2), 0.0, corner.z * (half_.z + 2.2));
  gl_Position = view * vec4(at, 1.0);
}`;

const FLOOR_FRAGMENT = `${COMMON}${SHADE}
in vec3 at;
out vec4 result;
void main() {
  // The floor ends softly, so it needs no edge and no frame.
  vec2 past = max(abs(at.xz) - half_.xz * 0.92, 0.0);
  float fade = 1.0 - smoothstep(0.0, 1.7, length(past));
  vec3 ground = pow(base, vec3(2.2));
  float day = sunAt(at, vec3(0.0, 1.0, 0.0));
  vec3 pool = mix(vec3(0.0), vec3(0.030, 0.021, 0.055), isDark) * fade * fade;
  vec3 color = (ground + pool) * mix(mix(0.80, 0.35, isDark), 1.0, day);
  color += glow(at, vec3(0.0, 1.0, 0.0)) * mix(0.5, 0.9, isDark);
  // Some of the mirrored blocks shine through.
  float alpha = fade * mix(0.90, 0.82, isDark);
  result = vec4(show(color) * alpha, alpha);
}`;

const SHADOW_VERTEX = BLOCK_VERTEX.replace("view * vec4(at * vec3(1.0, mirror, 1.0), 1.0)", "light * vec4(at, 1.0)");
const SHADOW_FRAGMENT = "#version 300 es\nprecision highp float;\nvoid main() {}";
const SHADOW_SIZE = 2048;

/** The corners and directions of a block without its lower side: 5 sides with 2 triangles. */
function block() {
  const sides = [
    [[0, 1, 0], [[-1, 1, -1], [-1, 1, 1], [1, 1, 1], [1, 1, -1]]],
    [[0, 0, 1], [[-1, 0, 1], [1, 0, 1], [1, 1, 1], [-1, 1, 1]]],
    [[0, 0, -1], [[1, 0, -1], [-1, 0, -1], [-1, 1, -1], [1, 1, -1]]],
    [[1, 0, 0], [[1, 0, 1], [1, 0, -1], [1, 1, -1], [1, 1, 1]]],
    [[-1, 0, 0], [[-1, 0, -1], [-1, 0, 1], [-1, 1, 1], [-1, 1, -1]]],
  ];
  return new Float32Array(sides.flatMap(([normal, corners]) => (
    [0, 1, 2, 0, 2, 3].flatMap((i) => [...corners[i], ...normal]))));
}

/** Draws blocks on a floor with one sun, a mirror picture and the light of the highest block. */
export class Light {
  constructor(canvas) {
    const gl = canvas.getContext("webgl2", { alpha: true, antialias: true, powerPreference: "low-power" });
    if (!gl) throw new Error("no WebGL2");
    this.gl = gl;
    this.programs = {
      block: this.#program(BLOCK_VERTEX, BLOCK_FRAGMENT),
      floor: this.#program(FLOOR_VERTEX, FLOOR_FRAGMENT),
      shadow: this.#program(SHADOW_VERTEX, SHADOW_FRAGMENT),
    };
    this.cells = gl.createBuffer();
    this.blocks = this.#mesh(block(), 6, true);
    this.floor = this.#mesh(new Float32Array([-1, 0, -1, -1, 0, 1, 1, 0, 1, -1, 0, -1, 1, 0, 1, 1, 0, -1]), 3, false);
    this.shadows = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, this.shadows);
    gl.texStorage2D(gl.TEXTURE_2D, 1, gl.DEPTH_COMPONENT24, SHADOW_SIZE, SHADOW_SIZE);
    const settings = [
      [gl.TEXTURE_COMPARE_MODE, gl.COMPARE_REF_TO_TEXTURE],
      [gl.TEXTURE_MIN_FILTER, gl.LINEAR],
      [gl.TEXTURE_MAG_FILTER, gl.LINEAR],
      [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE],
      [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE],
    ];
    for (const [name, value] of settings) gl.texParameteri(gl.TEXTURE_2D, name, value);
    this.target = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, this.target);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.TEXTURE_2D, this.shadows, 0);
    gl.drawBuffers([gl.NONE]);
    if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE) throw new Error("no shadows");
  }

  #program(vertex, fragment) {
    const { gl } = this;
    const program = gl.createProgram();
    for (const [kind, source] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]]) {
      const shader = gl.createShader(kind);
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(shader) ?? "lost");
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program) ?? "lost");
    const places = {};
    for (let i = 0; i < gl.getProgramParameter(program, gl.ACTIVE_UNIFORMS); i++) {
      const { name, type } = gl.getActiveUniform(program, i);
      places[name] = { type, place: gl.getUniformLocation(program, name) };
    }
    return { program, places };
  }

  #mesh(numbers, size, hasCells) {
    const { gl } = this;
    const mesh = gl.createVertexArray();
    gl.bindVertexArray(mesh);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, numbers, gl.STATIC_DRAW);
    for (let i = 0; i < size / 3; i++) {
      gl.enableVertexAttribArray(i);
      gl.vertexAttribPointer(i, 3, gl.FLOAT, false, size * 4, i * 12);
    }
    if (hasCells) {
      gl.bindBuffer(gl.ARRAY_BUFFER, this.cells);
      gl.enableVertexAttribArray(2);
      gl.vertexAttribPointer(2, 4, gl.FLOAT, false, 0, 0);
      gl.vertexAttribDivisor(2, 1);
    }
    return mesh;
  }

  #use({ program, places }, values) {
    const { gl } = this;
    gl.useProgram(program);
    for (const [name, { type, place }] of Object.entries(places)) {
      const value = values[name];
      if (type === gl.FLOAT_MAT4) gl.uniformMatrix4fv(place, false, value);
      else if (type === gl.FLOAT_VEC3) gl.uniform3fv(place, value);
      else if (type === gl.FLOAT_VEC2) gl.uniform2fv(place, value);
      else if (type === gl.FLOAT) gl.uniform1f(place, value);
      else gl.uniform1i(place, 0);
    }
  }

  /** `cells` has four numbers for each block. `values` are the numbers of the programs. */
  draw(cells, values, width, height) {
    const { gl, programs } = this;
    const count = cells.length / 4;
    gl.bindBuffer(gl.ARRAY_BUFFER, this.cells);
    gl.bufferData(gl.ARRAY_BUFFER, cells, gl.DYNAMIC_DRAW);
    gl.enable(gl.DEPTH_TEST);
    gl.disable(gl.BLEND);

    // A texture cannot be read while it is the target.
    gl.bindTexture(gl.TEXTURE_2D, null);
    gl.bindFramebuffer(gl.FRAMEBUFFER, this.target);
    gl.viewport(0, 0, SHADOW_SIZE, SHADOW_SIZE);
    gl.clear(gl.DEPTH_BUFFER_BIT);
    this.#use(programs.shadow, values);
    gl.bindVertexArray(this.blocks);
    gl.drawArraysInstanced(gl.TRIANGLES, 0, 30, count);

    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.bindTexture(gl.TEXTURE_2D, this.shadows);
    gl.viewport(0, 0, width, height);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    this.#use(programs.block, { ...values, mirror: -1 });
    gl.drawArraysInstanced(gl.TRIANGLES, 0, 30, count);
    gl.clear(gl.DEPTH_BUFFER_BIT);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    this.#use(programs.floor, values);
    gl.bindVertexArray(this.floor);
    gl.drawArrays(gl.TRIANGLES, 0, 6);
    gl.disable(gl.BLEND);
    this.#use(programs.block, values);
    gl.bindVertexArray(this.blocks);
    gl.drawArraysInstanced(gl.TRIANGLES, 0, 30, count);
  }

  /** Gives the memory back now. A browser permits only a few of these at the same time. */
  free() {
    this.gl.getExtension("WEBGL_lose_context")?.loseContext();
  }
}
