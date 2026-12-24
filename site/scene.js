// Draws the demo shop: one block for each order. The same blocks lie on the floor, leave when a filter
// drops them, and stand on each other as the revenue of a country. WebGL 2, without a library.

import { JOINT, PART, lobster } from "./lobster.js";

const COLUMNS = 210, ROWS = 150; // 31,500 places on the floor
const HEIGHT = 0.0045; // the height of a block for each unit of money
const SIDE = 7; // a tower has 7 by 7 blocks on each level
const GAP = 10.5; // from tower to tower
const PAID = 1;
const COUNTRIES = ["BR", "DE", "ES", "FR", "JP", "SE", "UK", "US"];
const SIZE = 0.082; // the lobster, from units of its drawing

// One view for each step: the place of the camera, what it looks at, and the radius that gets shadows.
const VIEWS = [
  { from: [-6, 20, 96], to: [1.5, 17, 10], wide: 64, shadow: 72 },
  { from: [-40, 74, 108], to: [0, 0, -8], wide: 158, shadow: 125 },
  { from: [-40, 50, 84], to: [0, 0, 6], wide: 112, shadow: 105 },
  { from: [-26, 40, 104], to: [0, 14, 0], wide: 96, shadow: 66 },
  { from: [30, 32, 100], to: [0, 15, 0], wide: 96, shadow: 66 },
];

const COMMON = `#version 300 es
precision highp float;
precision highp sampler2DShadow;
uniform mat4 uView, uLight;
uniform vec3 uEye, uSun, uBase, uLow, uHigh, uHot, uLamp;
uniform float uGlow, uNight, uShade;
`;

const BLOCK_VERTEX = `
layout(location=0) in vec3 aCorner;
layout(location=1) in vec3 aNormal;
layout(location=2) in vec4 aFloor;
layout(location=3) in vec4 aTower;
uniform float uStep, uRise;
uniform vec4 uTowers[8];
uniform vec3 uTouch;
out vec3 vPlace, vNormal, vColor;
out float vHot, vFoot, vStacked;
float ease(float t) { t = clamp(t, 0., 1.); return t * t * (3. - 2. * t); }
void main() {
  float chance = fract(aFloor.x * 12.9898 + aFloor.y * 78.233 + aFloor.z * 37.7);
  float far = length(aFloor.xy - vec2(0., 22.)) / 150.;
  float up = ease(uRise * 2.1 - far * 1.1);
  bool paid = aTower.w >= 0.;
  int group = int(max(aTower.w, 0.));
  vec4 tower = uTowers[group];
  float gone = paid ? 0. : ease((uStep - 1.) * 1.7 - chance * .6);
  float fly = paid ? ease((uStep - 2.05) * 1.9 - aTower.z / 46. * .7 - chance * .08) : 0.;
  float move = ease(uStep - 3.);
  float hot = aTower.w == 7. ? ease((uStep - 3.55) * 2.6) : 0.;
  vec3 place = mix(vec3(aFloor.x, 0., aFloor.y),
    vec3(mix(tower.x, tower.y, move) + aTower.x, aTower.z, aTower.y), fly);
  place.y += sin(3.14159 * fly) * (9. + 12. * chance);
  place.z += fly * sin(3.14159 * move) * sign(tower.x - tower.y) * 9.;
  float near = uTouch.z * exp(-dot(aFloor.xy - uTouch.xy, aFloor.xy - uTouch.xy) / 60.) * (1. - fly);
  place.y += near * (1.2 + chance * 2.2);
  float height = max(aFloor.z, .05) * up * (1. - gone);
  float width = mix(.8, .93, fly) * step(gone, .995) * step(.001, up);
  vec3 at = place + aCorner * vec3(width, height, width);
  float tone = mix(clamp(aFloor.z / 3.6, 0., 1.), tower.z * .9 + chance * .12, fly);
  vColor = mix(mix(uLow, uHigh, clamp(tone + near * .35, 0., 1.)), uHot, hot);
  vHot = hot;
  vNormal = aNormal;
  vPlace = at;
  vFoot = at.y - place.y * (1. - fly);
  vStacked = fly;
  gl_Position = uView * vec4(at, 1.);
}`;

const LOBSTER_VERTEX = `
layout(location=0) in vec3 aCorner;
layout(location=1) in vec3 aNormal;
layout(location=2) in vec3 aColor;
layout(location=3) in float aPart;
uniform mat4 uModel, uParts[4];
uniform float uWave, uTime;
out vec3 vPlace, vNormal, vColor;
out float vHot, vFoot, vStacked;
void main() {
  mat4 part = uParts[int(aPart) % 4];
  vec3 at = (part * vec4(aCorner, 1.)).xyz;
  if (aPart == 3.) at.z += sin(uTime * 4. + at.x * .035) * (-84. - at.x) * .22 * uWave;
  vec4 place = uModel * vec4(at, 1.);
  vPlace = place.xyz;
  vNormal = normalize(mat3(uModel) * mat3(part) * aNormal);
  vColor = aColor;
  vHot = aPart == 4. ? .75 : 0.; vFoot = 9.; vStacked = 1.;
  gl_Position = uView * place;
}`;

const FLOOR_VERTEX = `
layout(location=0) in vec3 aCorner;
out vec3 vPlace;
void main() {
  vPlace = vec3(aCorner.x * 900., 0., aCorner.z * 900.);
  gl_Position = uView * vec4(vPlace, 1.);
}`;

const LIGHT = `
uniform sampler2DShadow uMap;
float sun(vec3 place) {
  if (uShade < .5) return 1.;
  vec4 p = uLight * vec4(place, 1.);
  vec3 q = p.xyz * .5 + .5;
  if (q.x < 0. || q.y < 0. || q.x > 1. || q.y > 1. || q.z > 1.) return 1.;
  float one = 1. / float(textureSize(uMap, 0).x), sum = 0.;
  for (int x = -1; x <= 1; x++) for (int y = -1; y <= 1; y++)
    sum += texture(uMap, vec3(q.xy + vec2(x, y) * one * 1.2, q.z - .0012));
  vec2 edge = smoothstep(1., .86, abs(p.xy));
  return mix(1., sum / 9., edge.x * edge.y);
}
vec3 lamp(vec3 place, vec3 normal) {
  vec3 to = uLamp - place;
  float d = dot(to, to);
  return uHot * uGlow * (.25 + max(dot(normal, to / sqrt(d)), 0.)) * 150. / (150. + d);
}
float haze(vec3 place) { return smoothstep(70., 135., length(place.xz - vec2(0., 5.))); }
vec3 screen(vec3 c) { return mix(c * 12.92, 1.055 * pow(max(c, .0031308), vec3(1. / 2.4)) - .055, step(.0031308, c)); }
`;

const SOLID_FRAGMENT = `
in vec3 vPlace, vNormal, vColor;
in float vHot, vFoot, vStacked;
out vec4 color;
${LIGHT}
void main() {
  vec3 n = normalize(vNormal);
  float direct = max(dot(n, uSun), 0.) * sun(vPlace + n * .12);
  float sky = .5 + .5 * n.y;
  float deep = mix(mix(.3, 1., smoothstep(0., 1.8, vFoot)), 1., vStacked);
  vec3 fill = mix(vec3(.5, .46, .52), vec3(.2, .17, .32), uNight) * (.55 + .75 * sky);
  vec3 c = vColor * (fill * deep + direct * mix(vec3(.72, .68, .6), vec3(1.28, 1.12, .96), uNight));
  vec3 back = reflect(normalize(vPlace - uEye), n);
  c += pow(max(dot(back, uSun), 0.), 24.) * .1 * direct;
  c += lamp(vPlace, n) * (vColor + .04) * (1. - vHot);
  c = mix(c, vColor * (.62 + .4 * direct + .18 * sky), vHot);
  color = vec4(screen(mix(c, uBase, haze(vPlace))), 1.);
}`;

const FLOOR_FRAGMENT = `
in vec3 vPlace;
out vec4 color;
${LIGHT}
void main() {
  float lit = sun(vPlace);
  vec3 c = uBase * mix(mix(.8, .42, uNight), 1., lit);
  c += uLow * uNight * .16 * lit;
  c += lamp(vPlace, vec3(0., 1., 0.)) * mix(.1, .2, uNight);
  color = vec4(screen(mix(c, uBase, haze(vPlace))), 1.);
}`;

const NOTHING = `
void main() {}`;

/** Makes the scene, or gives null when this computer cannot draw it well. */
export function makeScene(canvas, bytes) {
  const gl = canvas.getContext("webgl2", {
    alpha: false,
    antialias: true,
    failIfMajorPerformanceCaveat: true,
    powerPreference: "high-performance",
  });
  if (!gl) return null;

  const shop = readShop(bytes);
  const programs = {
    blocks: program(gl, BLOCK_VERTEX, SOLID_FRAGMENT),
    lobster: program(gl, LOBSTER_VERTEX, SOLID_FRAGMENT),
    floor: program(gl, FLOOR_VERTEX, FLOOR_FRAGMENT),
    blocksShadow: program(gl, BLOCK_VERTEX, NOTHING),
    lobsterShadow: program(gl, LOBSTER_VERTEX, NOTHING),
  };
  const model = lobster();
  const blocks = vertices(gl, [[box(), [3, 3], 0]]);
  attach(gl, blocks, shop.instances, [4, 4], 1, 2);
  const mascot = vertices(gl, [[model, [3, 3, 3, 1], 0]]);
  const floor = vertices(gl, [[new Float32Array([-1, 0, -1, -1, 0, 1, 1, 0, -1, 1, 0, 1]), [3], 0]]);
  let map = null, mapSize = 0;

  gl.enable(gl.DEPTH_TEST);

  function resizeMap(size) {
    if (size === mapSize) return;
    if (map) gl.deleteTexture(map.texture), gl.deleteFramebuffer(map.frame);
    map = size ? depthMap(gl, size) : null;
    mapSize = size;
  }

  function draw(state) {
    const { step, theme, width, height } = state;
    const view = between(step);
    const { matrix, eye } = camera(view, state);
    const sunDirection = normalize([-0.42, 0.78, 0.5]);
    const light = lightMatrix(view, sunDirection);
    const model = mascotMatrix(state);
    const parts = partMatrices(state);
    const glow = smooth((step - 3.55) * 2.6);

    const use = (program, viewMatrix) => {
      gl.useProgram(program.id);
      const set = (name, kind, ...value) => program[name] && gl[kind](program[name], ...value);
      set("uView", "uniformMatrix4fv", false, viewMatrix);
      set("uLight", "uniformMatrix4fv", false, light);
      set("uEye", "uniform3fv", eye);
      set("uSun", "uniform3fv", sunDirection);
      set("uBase", "uniform3fv", theme.base);
      set("uLow", "uniform3fv", theme.low);
      set("uHigh", "uniform3fv", theme.high);
      set("uHot", "uniform3fv", theme.hot);
      set("uNight", "uniform1f", theme.night ? 1 : 0);
      set("uLamp", "uniform3fv", [shop.towers[7 * 4 + 1], 16, 6]);
      set("uGlow", "uniform1f", glow * (theme.night ? 1.1 : 0.5));
      set("uShade", "uniform1f", mapSize ? 1 : 0);
      set("uMap", "uniform1i", 0);
      set("uStep", "uniform1f", step);
      set("uRise", "uniform1f", state.rise);
      set("uTowers", "uniform4fv", shop.towers);
      set("uTouch", "uniform3fv", state.touch);
      set("uModel", "uniformMatrix4fv", false, model);
      set("uParts", "uniformMatrix4fv", false, parts);
      set("uWave", "uniform1f", state.wave);
      set("uTime", "uniform1f", state.time);
    };
    const drawBlocks = () => {
      gl.bindVertexArray(blocks.id);
      gl.drawArraysInstanced(gl.TRIANGLES, 0, 36, shop.count);
    };
    const drawLobster = () => {
      gl.bindVertexArray(mascot.id);
      gl.drawArrays(gl.TRIANGLES, 0, mascot.count);
    };
    const visible = step < 0.98;

    gl.bindTexture(gl.TEXTURE_2D, null);
    if (map) {
      gl.bindFramebuffer(gl.FRAMEBUFFER, map.frame);
      gl.viewport(0, 0, mapSize, mapSize);
      gl.clear(gl.DEPTH_BUFFER_BIT);
      gl.enable(gl.POLYGON_OFFSET_FILL);
      gl.polygonOffset(1.5, 2);
      use(programs.blocksShadow, light);
      drawBlocks();
      if (visible) use(programs.lobsterShadow, light), drawLobster();
      gl.disable(gl.POLYGON_OFFSET_FILL);
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      gl.bindTexture(gl.TEXTURE_2D, map.texture);
    }
    gl.viewport(0, 0, width, height);
    gl.clearColor(...theme.base.map(toScreen), 1);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    use(programs.blocks, matrix);
    drawBlocks();
    if (visible) use(programs.lobster, matrix), drawLobster();
    use(programs.floor, matrix);
    gl.bindVertexArray(floor.id);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    return matrix;
  }

  /** The place on the floor under a point of the window, from -1 to 1. */
  function floorAt(x, y, state) {
    const { eye, right, up, forward, scale } = camera(between(state.step), state);
    const a = (x - scale[2]) / scale[0], b = (y - scale[3]) / scale[1];
    const way = [0, 1, 2].map((i) => forward[i] + right[i] * a + up[i] * b);
    if (way[1] > -0.02) return null;
    const t = -eye[1] / way[1];
    return [eye[0] + way[0] * t, eye[2] + way[2] * t];
  }

  /** The top of each tower, as a place in the window from 0 to 1. */
  function labels(matrix) {
    return shop.answer.map(({ country, revenue, top }, i) => {
      const p = [shop.towers[country * 4 + 1], top + 0.6, -SIDE / 2, 1];
      const at = [0, 1, 3].map((row) => p.reduce((sum, v, k) => sum + v * matrix[k * 4 + row], 0));
      return { name: COUNTRIES[country], revenue, first: i === 0, x: at[0] / at[2] / 2 + 0.5, y: 0.5 - at[1] / at[2] / 2 };
    });
  }

  return { gl, draw, resizeMap, floorAt, labels };
}

/** Gives each order its place on the floor and, when it is paid, its place in the tower of its country. */
function readShop(bytes) {
  const count = bytes.length / 3;
  const instances = new Float32Array(count * 8);
  const groups = COUNTRIES.map(() => []);
  for (let i = 0; i < count; i++) {
    const total = (bytes[i * 3] | (bytes[i * 3 + 1] << 8)) / 10, kind = bytes[i * 3 + 2];
    const country = kind & 15, at = i * 8;
    instances[at] = (i % COLUMNS) - (COLUMNS - 1) / 2;
    instances[at + 1] = Math.floor(i / COLUMNS) - ROWS / 2 - 14;
    instances[at + 2] = total * HEIGHT;
    instances[at + 7] = -1;
    if (kind >> 4 === PAID) groups[country].push(at);
  }
  const cells = SIDE * SIDE;
  const sums = groups.map((group, country) => {
    // Always on the lowest cell, so the tower gets a level top and its volume is the revenue.
    const heights = new Float32Array(cells);
    group.sort((a, b) => instances[b + 2] - instances[a + 2]);
    for (const at of group) {
      let low = 0;
      for (let c = 1; c < cells; c++) if (heights[c] < heights[low]) low = c;
      instances[at + 4] = (low % SIDE) - (SIDE - 1) / 2;
      instances[at + 5] = Math.floor(low / SIDE) - (SIDE - 1) / 2;
      instances[at + 6] = heights[low];
      instances[at + 7] = country;
      heights[low] += instances[at + 2];
    }
    return { country, revenue: group.reduce((sum, at) => sum + instances[at + 2], 0) / HEIGHT, top: Math.max(...heights) };
  });
  const answer = [...sums].sort((a, b) => b.revenue - a.revenue);
  const towers = new Float32Array(COUNTRIES.length * 4);
  const middle = (COUNTRIES.length - 1) / 2;
  answer.forEach(({ country, revenue }, rank) => {
    towers.set([(country - middle) * GAP, (rank - middle) * GAP, revenue / answer[0].revenue], country * 4);
  });
  return { count, instances, towers, answer };
}

function mascotMatrix({ surface, turn, step }) {
  const dive = smooth(step * 1.25), s = SIZE;
  const y = 13.4 - (1 - surface) * 50 - dive * 52;
  const [a, b] = [turn[0] - 0.12, turn[1]];
  const [ca, sa, cb, sb] = [Math.cos(a), Math.sin(a), Math.cos(b), Math.sin(b)];
  return new Float32Array([
    ca * s, 0, -sa * s, 0,
    sa * sb * s, cb * s, ca * sb * s, 0,
    sa * cb * s, -sb * s, ca * cb * s, 0,
    0, y, 26, 1,
  ]);
}

/** Turns the antennas and the claw around the place where they are attached. */
function partMatrices({ wave, claw, time }) {
  const out = new Float32Array(64);
  const turn = (part, [x, y], angle) => {
    const c = Math.cos(angle), s = Math.sin(angle), px = x - 256, py = 256 - y;
    out.set([c, s, 0, 0, -s, c, 0, 0, 0, 0, 1, 0, px - c * px + s * py, py - s * px - c * py, 0, 1], part * 16);
  };
  turn(PART.body, [0, 0], 0);
  turn(PART.scarf, JOINT.scarf, 0);
  turn(PART.antennas, JOINT.antennas, Math.sin(time * 2.6) * 0.07 * wave);
  turn(PART.claw, JOINT.claw, claw);
  return out;
}

const smooth = (t) => ((t = Math.min(Math.max(t, 0), 1)), t * t * (3 - 2 * t));
const toScreen = (c) => (c < 0.0031308 ? c * 12.92 : 1.055 * c ** (1 / 2.4) - 0.055);
const normalize = (v) => v.map((x) => x / Math.hypot(...v));
const minus = (a, b) => a.map((x, i) => x - b[i]);
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const crossed = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];

function between(step) {
  const i = Math.min(Math.floor(step), VIEWS.length - 2), t = smooth(step - i);
  const a = VIEWS[i], b = VIEWS[i + 1], mix = (x, y) => x + (y - x) * t;
  return {
    from: a.from.map((x, k) => mix(x, b.from[k])),
    to: a.to.map((x, k) => mix(x, b.to[k])),
    wide: mix(a.wide, b.wide),
    shadow: mix(a.shadow, b.shadow),
  };
}

/** `wide` units at the target fit into `room` of the window, so a phone sees the same towers. */
function camera({ from, to, wide }, { width, height, room, shift, look }) {
  const tan = 0.32, aspect = width / height;
  const back = normalize(minus(from, to));
  const away = Math.max(wide / (2 * tan * aspect * room), Math.hypot(...minus(from, to)) * 0.8);
  const side = normalize(crossed([0, 1, 0], back));
  const eye = to.map((x, i) => x + back[i] * away + side[i] * look[0] * away * 0.08);
  eye[1] += look[1] * away * 0.04;
  const forward = normalize(minus(to, eye)), right = normalize(crossed(forward, [0, 1, 0]));
  const up = crossed(right, forward);
  const sx = 1 / (tan * aspect), sy = 1 / tan, near = away * 0.1, far = away + 400;
  const [fx, fy, fz] = [dot(right, eye), dot(up, eye), dot(forward, eye)];
  const a = (far + near) / (far - near), b = (-2 * far * near) / (far - near);
  const row = (r, u, f, w) => [r, u, f, w];
  const columns = [0, 1, 2].map((i) =>
    row(right[i] * sx + forward[i] * shift[0], up[i] * sy + forward[i] * shift[1], forward[i] * a, forward[i]),
  );
  columns.push(row(-fx * sx - fz * shift[0], -fy * sy - fz * shift[1], -fz * a + b, -fz));
  return { matrix: new Float32Array(columns.flat()), eye, right, up, forward, scale: [sx, sy, ...shift] };
}

function lightMatrix({ to, shadow }, sun) {
  const right = normalize(crossed([0, 1, 0], sun)), up = crossed(sun, right), depth = 170;
  const columns = [0, 1, 2].map((i) => [right[i] / shadow, up[i] / shadow, -sun[i] / depth, 0]);
  columns.push([-dot(right, to) / shadow, -dot(up, to) / shadow, dot(sun, to) / depth, 1]);
  return new Float32Array(columns.flat());
}

function program(gl, vertex, fragment) {
  const id = gl.createProgram();
  for (const [kind, source] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]]) {
    const shader = gl.createShader(kind);
    gl.shaderSource(shader, COMMON + source);
    gl.compileShader(shader);
    gl.attachShader(id, shader);
  }
  gl.linkProgram(id);
  if (!gl.getProgramParameter(id, gl.LINK_STATUS)) {
    const logs = gl.getAttachedShaders(id).map((shader) => gl.getShaderInfoLog(shader));
    throw new Error(`a shader does not work here: ${gl.getProgramInfoLog(id)} ${logs.join(" ")}`);
  }
  const out = { id };
  for (let i = 0; i < gl.getProgramParameter(id, gl.ACTIVE_UNIFORMS); i++) {
    const name = gl.getActiveUniform(id, i).name;
    out[name.replace("[0]", "")] = gl.getUniformLocation(id, name);
  }
  return out;
}

function vertices(gl, buffers) {
  const id = gl.createVertexArray(), out = { id, count: 0 };
  for (const [data, sizes, step] of buffers) {
    attach(gl, out, data, sizes, step, 0);
    out.count = data.length / sizes.reduce((a, b) => a + b);
  }
  return out;
}

function attach(gl, { id }, data, sizes, divisor, first) {
  gl.bindVertexArray(id);
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
  const stride = sizes.reduce((a, b) => a + b) * 4;
  sizes.reduce((offset, size, i) => {
    gl.enableVertexAttribArray(first + i);
    gl.vertexAttribPointer(first + i, size, gl.FLOAT, false, stride, offset);
    gl.vertexAttribDivisor(first + i, divisor);
    return offset + size * 4;
  }, 0);
}

/** A box with its bottom at 0 and a height of 1. */
function box() {
  const out = [];
  for (const axis of [0, 1, 2]) {
    for (const side of [-1, 1]) {
      const n = [0, 0, 0];
      n[axis] = side;
      for (const [a, b] of [[-1, -1], [1, -1], [1, 1], [-1, -1], [1, 1], [-1, 1]]) {
        const p = [0, 0, 0];
        p[axis] = side, p[(axis + 1) % 3] = a, p[(axis + 2) % 3] = b;
        out.push(p[0] / 2, p[1] / 2 + 0.5, p[2] / 2, ...n);
      }
    }
  }
  return new Float32Array(out);
}

function depthMap(gl, size) {
  const texture = gl.createTexture(), frame = gl.createFramebuffer();
  gl.bindTexture(gl.TEXTURE_2D, texture);
  gl.texStorage2D(gl.TEXTURE_2D, 1, gl.DEPTH_COMPONENT24, size, size);
  for (const name of ["MIN", "MAG"]) gl.texParameteri(gl.TEXTURE_2D, gl[`TEXTURE_${name}_FILTER`], gl.LINEAR);
  for (const name of ["S", "T"]) gl.texParameteri(gl.TEXTURE_2D, gl[`TEXTURE_WRAP_${name}`], gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_COMPARE_MODE, gl.COMPARE_REF_TO_TEXTURE);
  gl.bindFramebuffer(gl.FRAMEBUFFER, frame);
  gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.TEXTURE_2D, texture, 0);
  gl.drawBuffers([gl.NONE]);
  gl.bindFramebuffer(gl.FRAMEBUFFER, null);
  return { texture, frame };
}
