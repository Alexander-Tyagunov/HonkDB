// The programs for the graphics processor that draw single records as spheres, with the light that
// they throw on the floor. The desktop app has the same picture in scene.wgsl, with a glow more.

const DOT_COMMON = `#version 300 es
precision highp float;
uniform mat4 view;
uniform vec3 right, up, fog;
uniform vec3 colors[4];
uniform vec2 size;
uniform float radius, near, floorAt, floorLight, group, isDark;
`;

const DOT_VERTEX = `${DOT_COMMON}
layout(location = 0) in vec2 corner;
layout(location = 1) in vec3 center;
layout(location = 2) in float kind;
uniform vec4 pointed;
out vec2 uv;
out vec3 color;
out vec2 look;
void main() {
  bool isQuiet = group >= 0.0 && group != kind;
  bool isPointed = pointed.w > 0.5 && distance(pointed.xyz, center) < 1e-6;
  float wide = radius * (isPointed ? 2.4 : isQuiet ? 0.55 : 1.0);
  gl_Position = view * vec4(center + (right * corner.x + up * corner.y) * wide, 1.0);
  uv = corner;
  color = colors[int(kind)];
  if (isQuiet) color = mix(fog, color, 0.12);
  look = vec2(clamp((gl_Position.w - near) / 3.4, 0.0, 1.0), isPointed ? 1.0 : 0.0);
}`;

const DOT_FRAGMENT = `${DOT_COMMON}
in vec2 uv;
in vec3 color;
in vec2 look;
out vec4 result;
void main() {
  float r = length(uv);
  float cover = 1.0 - smoothstep(1.0 - fwidth(r) * 1.4, 1.0, r);
  if (cover <= 0.0) discard;
  vec3 normal = vec3(uv, sqrt(max(0.0, 1.0 - r * r)));
  vec3 sun = normalize(vec3(-0.45, 0.75, 0.6));
  float shine = pow(max(dot(normal, normalize(sun + vec3(0.0, 0.0, 1.0))), 0.0), 36.0);
  float rim = pow(1.0 - normal.z, 3.0);
  vec3 lit = color * (0.42 + 0.72 * max(dot(normal, sun), 0.0)) + shine * 0.28 + color * rim * 0.35;
  lit = mix(lit, fog, look.x * 0.62) + color * look.y * 0.6;
  result = vec4(pow(clamp(lit, 0.0, 1.0), vec3(1.0 / 2.2)), cover);
}`;

const POOL_VERTEX = `${DOT_COMMON}
layout(location = 0) in vec2 corner;
layout(location = 1) in vec3 center;
layout(location = 2) in float kind;
out vec2 uv;
out vec4 color;
void main() {
  float height = center.y - floorAt;
  float wide = radius * 3.2 + height * 0.05;
  gl_Position = view * vec4(center.x + corner.x * wide, floorAt, center.z + corner.y * wide, 1.0);
  uv = corner;
  bool isQuiet = group >= 0.0 && group != kind;
  vec3 tint = isDark > 0.5 ? colors[int(kind)] : fog * 0.45;
  color = vec4(pow(tint, vec3(1.0 / 2.2)), floorLight * (isQuiet ? 0.1 : 1.0) / (1.0 + height * 1.5));
}`;

const POOL_FRAGMENT = `${DOT_COMMON}
in vec2 uv;
in vec4 color;
out vec4 result;
void main() {
  float fall = max(0.0, 1.0 - dot(uv, uv));
  float alpha = color.a * fall * fall;
  result = vec4(color.rgb * alpha, alpha);
}`;

const LINE_VERTEX = `${DOT_COMMON}
layout(location = 0) in vec2 corner;
layout(location = 1) in vec3 start;
layout(location = 2) in vec3 end;
layout(location = 3) in float strength;
out float alpha;
void main() {
  vec4 a = view * vec4(start, 1.0);
  vec4 b = view * vec4(end, 1.0);
  vec2 along = normalize((b.xy / b.w - a.xy / a.w) * size + vec2(1e-5, 0.0));
  vec2 across = vec2(-along.y, along.x) / size * 1.6;
  gl_Position = corner.x > 0.0 ? b : a;
  gl_Position.xy += across * corner.y * gl_Position.w;
  alpha = strength;
}`;

const LINE_FRAGMENT = `${DOT_COMMON}
in float alpha;
out vec4 result;
void main() { result = vec4(pow(colors[3], vec3(1.0 / 2.2)) * alpha, alpha); }`;

/** Draws the points and the lines of one view. */
class Dots {
  constructor(canvas) {
    const gl = canvas.getContext("webgl2", { alpha: false, antialias: true, powerPreference: "low-power" });
    if (!gl) throw new Error("no WebGL2");
    this.gl = gl;
    this.dot = this.#program(DOT_VERTEX, DOT_FRAGMENT);
    this.pool = this.#program(POOL_VERTEX, POOL_FRAGMENT);
    this.line = this.#program(LINE_VERTEX, LINE_FRAGMENT);
    this.corners = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, this.corners);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, 1, 1, -1, -1, 1, 1, -1, 1]), gl.STATIC_DRAW);
    this.points = this.#mesh([3, 1]);
    this.lines = this.#mesh([3, 3, 1]);
  }

  #program(vertex, fragment) {
    const { gl } = this;
    const program = gl.createProgram();
    for (const [kind, source] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]]) {
      const shader = gl.createShader(kind);
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program) ?? "lost");
    return program;
  }

  /** One square for each group of numbers. `parts` are the sizes of its values. */
  #mesh(parts) {
    const { gl } = this;
    const [array, buffer] = [gl.createVertexArray(), gl.createBuffer()];
    const width = parts.reduce((sum, part) => sum + part, 0);
    gl.bindVertexArray(array);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
    let from = 0;
    parts.forEach((part, i) => {
      gl.enableVertexAttribArray(i + 1);
      gl.vertexAttribPointer(i + 1, part, gl.FLOAT, false, width * 4, from * 4);
      gl.vertexAttribDivisor(i + 1, 1);
      from += part;
    });
    gl.bindBuffer(gl.ARRAY_BUFFER, this.corners);
    return { array, buffer, width, count: 0 };
  }

  /** Sends new numbers to the graphics processor. */
  fill(mesh, numbers) {
    const { gl } = this;
    gl.bindBuffer(gl.ARRAY_BUFFER, mesh.buffer);
    gl.bufferData(gl.ARRAY_BUFFER, numbers, gl.STATIC_DRAW);
    mesh.count = numbers.length / mesh.width;
  }

  #run(program, mesh, values) {
    const { gl } = this;
    gl.useProgram(program);
    for (const [name, value] of Object.entries(values)) {
      const place = gl.getUniformLocation(program, name);
      if (typeof value === "number") gl.uniform1f(place, value);
      else if (value.length === 16) gl.uniformMatrix4fv(place, false, value);
      else gl[`uniform${name === "colors" ? 3 : value.length}fv`](place, value);
    }
    gl.bindVertexArray(mesh.array);
    gl.drawArraysInstanced(gl.TRIANGLES, 0, 6, mesh.count);
  }

  draw(values, width, height) {
    const { gl } = this;
    gl.viewport(0, 0, width, height);
    gl.clearColor(...values.fog.map((part) => part ** (1 / 2.2)), 1);
    gl.depthMask(true);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.enable(gl.DEPTH_TEST);
    gl.disable(gl.BLEND);
    gl.enable(gl.SAMPLE_ALPHA_TO_COVERAGE);
    this.#run(this.dot, this.points, values);
    gl.disable(gl.SAMPLE_ALPHA_TO_COVERAGE);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    gl.depthMask(false);
    if (values.floorLight > 0) this.#run(this.pool, this.points, values);
    this.#run(this.line, this.lines, values);
  }
}
