// Draws the demo shop: one dot for each order. The same dots are the lobster and the mountains, leave when a filter
// drops them, and stand as columns for the revenue of each country. WebGL 2, without a library.

import { JOINT, PART, SHAPE, lobster } from "./lobster.js";

const COLUMNS = 210, ROWS = 150; // 31,500 places on the floor
const HEIGHT = 0.045; // the height of a dot for each unit of money
const TALL = 34; // the height of the first column
const WIDE = 3.7; // the radius of a column
const GAP = 11; // from column to column
const PAID = 1;
const COUNTRIES = ["BR", "DE", "ES", "FR", "JP", "SE", "UK", "US"];
const SIZE = 0.082; // the lobster, from units of its drawing
const APART = 4.2; // from dot to dot in the lobster, in the same units

// One view for each step: the place of the camera, and what it looks at.
const VIEWS = [
  { from: [-6, 15, 96], to: [1.5, 17, 10], wide: 64 },
  { from: [-34, 52, 118], to: [0, 6, -12], wide: 178 },
  { from: [-30, 44, 104], to: [0, 5, -12], wide: 160 },
  { from: [-26, 34, 104], to: [0, 14, 0], wide: 98 },
  { from: [24, 26, 100], to: [0, 15, 0], wide: 98 },
];

const COMMON = `#version 300 es
precision highp float;
`;

const VERTEX = `
layout(location=0) in vec4 aFloor;
layout(location=1) in vec4 aColumn;
layout(location=2) in vec4 aHero;
layout(location=3) in vec4 aTint;
uniform mat4 uView, uModel, uParts[4];
uniform vec4 uColumns[8];
uniform vec3 uDark, uLit, uHot, uTouch;
uniform float uStep, uRise, uWave, uTime, uDots, uNight;
uniform vec3 uEye;
uniform sampler2D uShape;
out vec4 vColor;
float ease(float t) { t = clamp(t, 0., 1.); return t * t * (3. - 2. * t); }
void main() {
  float chance = fract(sin(dot(aFloor.xz, vec2(12.9898, 78.233))) * 43758.5453);
  float far = length(aFloor.xz - vec2(0., 22.)) / 150.;
  float up = ease(uRise * 2.1 - far * 1.1);
  vec3 place = vec3(aFloor.x, aFloor.y * up, aFloor.z);
  float shade = aFloor.w;
  float near = uTouch.z * exp(-dot(aFloor.xz - uTouch.xy, aFloor.xz - uTouch.xy) / 70.);
  place.y += near * (1. + chance * 3.);
  vec3 color = mix(uDark, uLit, clamp(shade + near * .5, 0., 1.));
  float seen = up;

  // The lobster falls apart into the orders that it is made of.
  if (aTint.w >= 0.) {
    vec3 at = (uParts[int(aTint.w) % 4] * vec4(aHero.xyz, 1.)).xyz;
    if (aTint.w == 3.) at.z += sin(uTime * 4. + at.x * .035) * (-84. - at.x) * .22 * uWave;
    vec3 body = (uModel * vec4(at, 1.)).xyz;
    float fall = ease(uStep * 1.9 - .15 - chance * .5);
    place = mix(body, place, fall);
    place += vec3(chance - .5, .6 - chance, chance * .6) * 16. * sin(3.14159 * fall);
    color = mix(aTint.rgb * mix(.62, 1., uNight), color, fall);
    seen = mix(ease(uRise * 2.4 - chance * .7), up, fall);
  }

  // Nothing shines through the lobster: a dot behind it goes away until the lobster has fallen apart.
  if (aTint.w < 0. && place.z < 26. && uStep < 1.) {
    vec3 through = mix(uEye, place, (26. - uEye.z) / (place.z - uEye.z));
    vec2 at = (inverse(uModel) * vec4(through, 1.)).xy / ${SHAPE.toFixed(1)} + .5;
    if (at == clamp(at, 0., 1.)) seen *= 1. - texture(uShape, at).r * ease(uRise * 2. - .6) * (1. - ease(uStep * 1.9 - .3));
  }

  bool paid = aColumn.w >= 0.;
  float gone = paid ? 0. : ease((uStep - 1.) * 1.7 - chance * .6);
  place.y += gone * (4. + 14. * chance);
  seen *= 1. - gone;
  if (paid) {
    vec4 column = uColumns[int(aColumn.w)];
    float fly = ease((uStep - 2.05) * 1.9 - aColumn.y / 46. * .7 - chance * .08), move = ease(uStep - 3.);
    vec3 there = vec3(mix(column.x, column.y, move) + aColumn.x, aColumn.y, aColumn.z);
    place = mix(place, there, fly);
    place.y += sin(3.14159 * fly) * (6. + 12. * chance);
    // The light comes from the left, and the edge of a round column is brighter, as on a ball of dots.
    float light = .52 - .4 * aColumn.x / ${WIDE.toFixed(1)} + .22 * chance;
    color = mix(color, mix(uDark, uLit, clamp(light, 0., 1.)), fly);
    float hot = aColumn.w == 7. ? ease((uStep - 3.55) * 2.6) : 0.;
    color = mix(color, uHot * mix(.7, mix(1.05, 1.5, uNight), clamp(light, 0., 1.)), hot);
    seen *= mix(1., .3 + .7 * step(0., aColumn.z), fly);
  }

  gl_Position = uView * vec4(place, 1.);
  float haze = smoothstep(75., 125., length(place.xz - vec2(0., 5.)));
  gl_PointSize = max(uDots * (.8 + .5 * chance) / gl_Position.w, 1.);
  vColor = vec4(color, seen * (1. - haze) * mix(.85, 1., uNight));
}`;

const FRAGMENT = `
in vec4 vColor;
out vec4 color;
vec3 screen(vec3 c) { return mix(c * 12.92, 1.055 * pow(max(c, .0031308), vec3(1. / 2.4)) - .055, step(.0031308, c)); }
void main() {
  float d = length(gl_PointCoord - .5) * 2.;
  float edge = fwidth(d);
  float a = vColor.a * (1. - smoothstep(1. - edge, 1., d));
  if (a < .01) discard;
  color = vec4(screen(vColor.rgb), a);
}`;

/** Makes the scene, or gives null when this computer cannot draw it well. */
export async function makeScene(canvas, bytes) {
  const gl = canvas.getContext("webgl2", {
    alpha: false,
    antialias: false,
    failIfMajorPerformanceCaveat: true,
    powerPreference: "high-performance",
  });
  if (!gl) return null;

  const { dots: body, shape } = lobster(APART);
  const shop = await readShop(bytes, body);
  const dots = program(gl, VERTEX, FRAGMENT);
  const orders = vertices(gl, shop.dots, [4, 4, 4, 4]);
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
  gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8, SHAPE, SHAPE, 0, gl.RED, gl.UNSIGNED_BYTE, shape);
  for (const name of ["MIN", "MAG"]) gl.texParameteri(gl.TEXTURE_2D, gl[`TEXTURE_${name}_FILTER`], gl.LINEAR);
  gl.enable(gl.BLEND);
  gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);

  function draw(state) {
    const { step, theme, width, height } = state;
    const { matrix, away, eye } = camera(between(step), state);
    const set = (name, kind, ...value) => gl[kind](dots[name], ...value);
    gl.viewport(0, 0, width, height);
    gl.clearColor(...theme.base.map(toScreen), 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.useProgram(dots.id);
    set("uView", "uniformMatrix4fv", false, matrix);
    set("uModel", "uniformMatrix4fv", false, mascotMatrix(state));
    set("uParts", "uniformMatrix4fv", false, partMatrices(state));
    set("uColumns", "uniform4fv", shop.columns);
    set("uEye", "uniform3fv", eye);
    set("uShape", "uniform1i", 0);
    set("uDark", "uniform3fv", theme.low);
    set("uLit", "uniform3fv", theme.high);
    set("uHot", "uniform3fv", theme.hot);
    set("uTouch", "uniform3fv", state.touch);
    set("uStep", "uniform1f", step);
    set("uRise", "uniform1f", state.rise);
    set("uWave", "uniform1f", state.wave);
    set("uTime", "uniform1f", state.time);
    set("uNight", "uniform1f", theme.night ? 1 : 0);
    // A dot keeps its size in the window when the camera moves away.
    set("uDots", "uniform1f", away * Math.max(height, width * 0.55) * 0.0033);
    gl.bindVertexArray(orders.id);
    gl.drawArrays(gl.POINTS, 0, shop.count);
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

  /** The top of each column, as a place in the window from 0 to 1. */
  function labels(matrix) {
    return shop.answer.map(({ country, revenue, top }, i) => {
      const p = [shop.columns[country * 4 + 1], top + 1.2, 0, 1];
      const at = [0, 1, 3].map((row) => p.reduce((sum, v, k) => sum + v * matrix[k * 4 + row], 0));
      return { name: COUNTRIES[country], revenue, first: i === 0, x: at[0] / at[2] / 2 + 0.5, y: 0.5 - at[1] / at[2] / 2 };
    });
  }

  return { gl, draw, floorAt, labels };
}

/** How high the land wants to be at a place. Only the order of these numbers counts, see `readShop`. */
function land(x, z) {
  const peak = (px, pz, wide, high) => high * Math.exp(-Math.sqrt((x - px) ** 2 + ((z - pz) * 1.25) ** 2) / wide);
  const rough = Math.abs(noise(x / 19 + 40, z / 19)) * 0.34 + Math.abs(noise(x / 8, z / 8 + 9)) * 0.13;
  const near = Math.min(Math.max((z - 4) / 40, 0), 1); // low ground in front, so the lobster stands free
  return (
    peak(47, -34, 25, 1.55) + peak(-58, -38, 21, 1.3) + peak(4, -74, 24, 1) + peak(88, -8, 15, 0.75) +
    peak(-94, 4, 15, 0.8) - rough - near * 0.35
  );
}

// The land asks for the same few corners again and again, so noise() keeps those from -128 to 127.
const corners = new Float64Array(256 * 256).fill(2);

/** Smooth chance between -1 and 1. */
function noise(x, y) {
  const at = (i, j) => {
    const keep = i >= -128 && i < 128 && j >= -128 && j < 128, place = (i + 128) * 256 + j + 128;
    if (keep && corners[place] < 2) return corners[place];
    const s = Math.sin(i * 127.1 + j * 311.7) * 43758.5453, chance = (s - Math.floor(s)) * 2 - 1;
    if (keep) corners[place] = chance;
    return chance;
  };
  const i = Math.floor(x), j = Math.floor(y), u = smooth(x - i), v = smooth(y - j);
  const mix = (a, b, t) => a + (b - a) * t;
  return mix(mix(at(i, j), at(i + 1, j), u), mix(at(i, j + 1), at(i + 1, j + 1), u), v);
}

/** Lets the browser answer a click or a scroll between two parts of the work. */
const pause = () => new Promise((go) => setTimeout(go));

/** Gives each order its place in the mountains, in the lobster and, when it is paid, in the column of its country. */
async function readShop(bytes, body) {
  const count = bytes.length / 3, dots = new Float32Array(count * 16);
  const orders = Array.from({ length: count }, (_, i) => ({
    total: (bytes[i * 3] | (bytes[i * 3 + 1] << 8)) / 10, status: bytes[i * 3 + 2] >> 4, country: bytes[i * 3 + 2] & 15,
  }));

  // The height of a dot is the total of its order. The largest orders get the places where the land is high.
  orders.sort((a, b) => a.total - b.total);
  await pause();
  const places = orders.map((_, i) => {
    const jump = (k) => noise(i * 0.37 + k, i * 0.91) * 0.6;
    const x = (i % COLUMNS) - (COLUMNS - 1) / 2 + jump(3), z = Math.floor(i / COLUMNS) - ROWS / 2 - 14 + jump(7);
    return { x, z, high: land(x, z) };
  });
  places.sort((a, b) => a.high - b.high);
  const highs = places.map(({ high }) => high);
  const height = (x, z) => orders[Math.min(rank(highs, land(x, z)), count - 1)].total * HEIGHT;
  for (const [i, { x, z }] of places.entries()) {
    if (i % 4000 === 0) await pause();
    const y = orders[i].total * HEIGHT;
    // The light comes from the left, low over the land.
    const slope = (height(x + 1.6, z) - height(x - 1.6, z)) / 3.2, rise = (height(x, z + 1.6) - height(x, z - 1.6)) / 3.2;
    const light = (0.95 * slope - 0.3 * rise + 0.2) / Math.hypot(slope, rise, 1);
    dots.set([x, y, z, Math.min(Math.max(light, 0.03) + y * 0.008, 1), 0, 0, 0, -1, 0, 0, 0, 0, 0, 0, 0, -1], i * 16);
  }

  // The lobster takes orders from everywhere, so the mountains only get a little thinner.
  const used = body.length / 7;
  for (let i = 0; i < used; i++) {
    const at = ((i * 7919) % count) * 16;
    dots.set(body.subarray(i * 7, i * 7 + 3), at + 8);
    dots.set(body.subarray(i * 7 + 3, i * 7 + 7), at + 12);
  }

  const groups = COUNTRIES.map(() => []);
  orders.forEach(({ status, country }, i) => status === PAID && groups[country].push(i));
  const answer = groups
    .map((group, country) => ({ country, revenue: group.reduce((sum, i) => sum + orders[i].total, 0) }))
    .sort((a, b) => b.revenue - a.revenue);
  const columns = new Float32Array(COUNTRIES.length * 4), middle = (COUNTRIES.length - 1) / 2;
  answer.forEach((one, place) => {
    one.top = (one.revenue / answer[0].revenue) * TALL;
    columns.set([(one.country - middle) * GAP, (place - middle) * GAP], one.country * 4);
    const group = groups[one.country], lid = Math.round(group.length * (WIDE / (WIDE + 2 * one.top)));
    // The dots cover the side and the lid of the column evenly, in the turn of a sunflower.
    group.forEach((order, i) => {
      const angle = i * 2.399963, onLid = i < lid;
      const r = WIDE * (onLid ? Math.sqrt((i + 0.5) / lid) : 1);
      const y = onLid ? one.top : (one.top * (i - lid + 0.5)) / (group.length - lid);
      dots.set([Math.cos(angle) * r, y, Math.sin(angle) * r, one.country], order * 16 + 4);
    });
  });
  return { count, dots, columns, answer };
}

/** How many of the sorted numbers are below this one. */
function rank(sorted, value) {
  let low = 0, high = sorted.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (sorted[middle] < value) low = middle + 1;
    else high = middle;
  }
  return low;
}

function mascotMatrix({ surface, turn }) {
  const s = SIZE, y = 17.5 - (1 - surface) * 6;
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
  return { matrix: new Float32Array(columns.flat()), eye, away, right, up, forward, scale: [sx, sy, ...shift] };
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

function vertices(gl, data, sizes) {
  const id = gl.createVertexArray();
  gl.bindVertexArray(id);
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
  const stride = sizes.reduce((a, b) => a + b) * 4;
  sizes.reduce((offset, size, i) => {
    gl.enableVertexAttribArray(i);
    gl.vertexAttribPointer(i, size, gl.FLOAT, false, stride, offset);
    return offset + size * 4;
  }, 0);
  return { id };
}
