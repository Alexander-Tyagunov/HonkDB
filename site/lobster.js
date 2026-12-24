// The mascot as a solid model. The shapes are those of assets/mascot/night-rider.svg: each one becomes
// a plate with a thickness and a cut edge, and the plates lie over each other.

const NIGHT = "#33264d", SHADE = "#231937", SAND = "#f3dfb8", STRAW = "#cfa76a";
const RED = "#ff4b2e", SHELL = "#c42a22", BLUE = "#4c7bf3", DEEP = "#2f55c4";

/** The parts that move on their own. The shader has one matrix for each, and the eyes move with the body and shine. */
export const PART = { body: 0, antennas: 1, claw: 2, scarf: 3, eyes: 4 };

const HAT = { turn: 7, about: [270, 200], move: [14, 4] };
const CLAW = { turn: -12, about: [0, 0], move: [494, 476], scale: [-0.84, 0.84] };

const circle = (x, y, r) =>
  `M${x - r},${y} C${x - r},${y - r * 0.55} ${x - r * 0.55},${y - r} ${x},${y - r} ` +
  `C${x + r * 0.55},${y - r} ${x + r},${y - r * 0.55} ${x + r},${y} ` +
  `C${x + r},${y + r * 0.55} ${x + r * 0.55},${y + r} ${x},${y + r} ` +
  `C${x - r * 0.55},${y + r} ${x - r},${y + r * 0.55} ${x - r},${y}Z`;

// [path, color, back, front, options]. Back and front are distances toward the viewer.
const PLATES = [
  ["M350,470 C400,512 460,510 490,470", RED, -16, 14, { width: 34 }],
  ["M250,190 C190,70 100,40 22,72", SHELL, -34, -22, { width: 12, part: PART.antennas }],
  ["M290,190 C240,40 130,-6 50,14", RED, -14, -2, { width: 12, part: PART.antennas }],
  ["M168,322 C120,300 80,330 24,306 C40,340 34,356 16,376 C80,392 122,372 172,346Z", DEEP, -30, -18, { part: PART.scarf }],
  ["M170,330 C130,350 110,392 62,408 C88,424 92,436 90,462 C140,446 168,400 186,350Z", BLUE, -12, 0, { part: PART.scarf }],
  ["M170,220 C160,300 190,400 292,460 C330,440 404,380 420,316 C424,280 400,240 384,216Z", SHELL, -40, 0],
  ["M156,226 H396 C410,250 420,276 424,304 L300,332 L156,306Z", NIGHT, -34, 12],
  ["M170,226 H396 L408,262 Q280,280 170,243Z", SHADE, 12, 14],
  ["M232,262 L304,284 C294,308 244,306 232,262Z", SAND, 10, 18, { part: PART.eyes }],
  ["M394,262 L344,284 C352,302 388,300 394,262Z", SAND, 10, 18, { part: PART.eyes }],
  ["M154,300 Q290,334 428,300 C428,372 392,438 312,488 C214,452 162,384 154,300Z", BLUE, -30, 30],
  ["M154,300 Q200,312 250,316 C240,390 270,450 312,488 C214,452 162,384 154,300Z", DEEP, 26, 34],
  ["M330,352 L337.8,372.2 L358,380 L337.8,387.8 L330,408 L322.2,387.8 L302,380 L322.2,372.2Z", SAND, 28, 37],
  [circle(276, 350, 8), SAND, 28, 36],
  [circle(386, 346, 7), SAND, 28, 36],
  [circle(284, 408, 7), SAND, 28, 36],
  [circle(318, 440, 7), SAND, 28, 36],
  [circle(204, 350, 8), SAND, 32, 40],
  [circle(228, 402, 7), SAND, 32, 40],
  ["M150,192 C142,110 160,44 206,34 C232,30 246,54 268,56 C290,56 306,40 326,46 C362,60 366,120 372,192Z", SAND, -40, 34, { at: HAT }],
  ["M150,192 C142,110 160,44 206,34 C190,80 196,140 206,192Z", STRAW, 30, 38, { at: HAT }],
  ["M148,156 Q256,182 370,154 L374,204 H150Z", NIGHT, -44, 42, { at: HAT }],
  ["M20,150 C22,124 48,124 68,144 C116,188 190,196 262,196 C340,196 410,192 462,172 C486,164 500,180 490,198 C450,246 360,260 262,258 C152,256 44,224 20,150Z", SAND, -62, 62, { at: HAT }],
  ["M20,150 C60,212 160,236 270,236 C360,236 440,226 494,184 C496,190 494,194 490,198 C450,246 360,260 262,258 C152,256 44,224 20,150Z", STRAW, 58, 67, { at: HAT }],
  ["M0,0 C-54,-18 -84,-76 -70,-142 C-62,-184 -34,-216 4,-228 C14,-196 6,-172 -6,-150 L18,-128 C22,-156 36,-176 58,-188 C88,-130 72,-38 0,0Z", RED, -20, 26, { at: CLAW, part: PART.claw }],
  ["M0,0 C-54,-18 -84,-76 -70,-142 C-62,-184 -34,-216 4,-228 C-44,-180 -46,-60 0,0Z", SHELL, 20, 33, { at: CLAW, part: PART.claw }],
];

/** Where the claw meets the arm, and the antennas and the scarf meet the head. */
export const JOINT = { antennas: [270, 190], claw: [492, 474], scarf: [172, 334] };

const EDGE = 2.6; // the width of the cut edge
const STEPS = 12; // points on each curve

/** The points of a path with the commands M L H V C Q Z in absolute numbers. */
function points(path) {
  const out = [];
  let x = 0, y = 0;
  for (const [, command, list] of path.matchAll(/([MLHVCQZ])([^MLHVCQZ]*)/g)) {
    const n = (list.match(/-?[\d.]+/g) ?? []).map(Number);
    if (command === "H") out.push([(x = n[0]), y]);
    else if (command === "V") out.push([x, (y = n[0])]);
    else if (command === "M" || command === "L") out.push([(x = n[0]), (y = n[1])]);
    for (let i = 0; command === "C" && i < n.length; i += 6) {
      const [a, b, c, d, e, f] = n.slice(i, i + 6);
      for (let s = 1; s <= STEPS; s++) {
        const t = s / STEPS, u = 1 - t;
        out.push([
          u * u * u * x + 3 * u * u * t * a + 3 * u * t * t * c + t * t * t * e,
          u * u * u * y + 3 * u * u * t * b + 3 * u * t * t * d + t * t * t * f,
        ]);
      }
      [x, y] = [e, f];
    }
    if (command === "Q") {
      const [a, b, c, d] = n;
      for (let s = 1; s <= STEPS; s++) {
        const t = s / STEPS, u = 1 - t;
        out.push([u * u * x + 2 * u * t * a + t * t * c, u * u * y + 2 * u * t * b + t * t * d]);
      }
      [x, y] = [c, d];
    }
  }
  return out;
}

/** The outline of a line with round ends. */
function outline(line, width) {
  const r = width / 2, left = [], right = [];
  const direction = (i) => {
    const a = line[Math.max(i - 1, 0)], b = line[Math.min(i + 1, line.length - 1)];
    const length = Math.hypot(b[0] - a[0], b[1] - a[1]);
    return [(b[0] - a[0]) / length, (b[1] - a[1]) / length];
  };
  line.forEach(([x, y], i) => {
    const [dx, dy] = direction(i);
    left.push([x + dy * r, y - dx * r]);
    right.unshift([x - dy * r, y + dx * r]);
  });
  const cap = ([x, y], [dx, dy]) =>
    Array.from({ length: 7 }, (_, i) => {
      const a = ((i + 1) / 8) * Math.PI;
      return [x + (dy * Math.cos(a) + dx * Math.sin(a)) * r, y + (-dx * Math.cos(a) + dy * Math.sin(a)) * r];
    });
  const [dx, dy] = direction(0);
  return [...left, ...cap(line.at(-1), direction(line.length - 1)), ...right, ...cap(line[0], [-dx, -dy])];
}

function place([x, y], { turn, about, move, scale = [1, 1] }) {
  const a = (turn * Math.PI) / 180, dx = x * Math.abs(scale[0]) - about[0], dy = y * scale[1] - about[1];
  const px = about[0] + dx * Math.cos(a) - dy * Math.sin(a), py = about[1] + dx * Math.sin(a) + dy * Math.cos(a);
  return [(scale[0] < 0 ? -px : px) + move[0], py + move[1]];
}

const cross = (a, b, c) => (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);

function clean(ring) {
  const out = ring.filter((p, i) => {
    const q = ring[(i + 1) % ring.length];
    return Math.hypot(p[0] - q[0], p[1] - q[1]) > 0.05;
  });
  const area = out.reduce((sum, p, i) => {
    const q = out[(i + 1) % out.length];
    return sum + p[0] * q[1] - q[0] * p[1];
  }, 0);
  return area < 0 ? out.reverse() : out;
}

/** Cuts a simple polygon into triangles, one ear after the other. */
function triangles(ring) {
  const left = ring.map((_, i) => i), out = [];
  const inside = (p, a, b, c) => cross(a, b, p) >= 0 && cross(b, c, p) >= 0 && cross(c, a, p) >= 0;
  while (left.length > 3) {
    const at = left.findIndex((_, k) => {
      const i = left.at(k - 1), j = left[k], l = left[(k + 1) % left.length];
      const [a, b, c] = [ring[i], ring[j], ring[l]];
      return cross(a, b, c) > 0 && !left.some((m) => m !== i && m !== j && m !== l && inside(ring[m], a, b, c));
    });
    const k = Math.max(at, 0); // a flat remainder has no ear, and any cut of it is good
    out.push(left.at(k - 1), left[k], left[(k + 1) % left.length]);
    left.splice(k, 1);
  }
  return [...out, ...left];
}

/** Moves each corner to the inside. */
function inset(ring, by) {
  return ring.map((p, i) => {
    const a = ring.at(i - 1), b = ring[(i + 1) % ring.length];
    const n = normal(a, p), m = normal(p, b);
    const x = n[0] + m[0], y = n[1] + m[1], length = Math.max(Math.hypot(x, y), 0.7);
    return [p[0] - (x / length) * by, p[1] - (y / length) * by];
  });
}

/** The direction from an edge to the outside, in a ring that `clean` has turned. */
function normal(a, b) {
  const x = b[1] - a[1], y = a[0] - b[0], length = Math.hypot(x, y) || 1;
  return [x / length, y / length];
}

const linear = (hex) =>
  [1, 3, 5].map((i) => (parseInt(hex.slice(i, i + 2), 16) / 255) ** 2.2);

/** Position, normal, color and part of each corner: 10 numbers. The middle is 0, and y goes up. */
export function lobster() {
  const out = [];
  for (const [path, hex, back, front, { width, part = PART.body, at } = {}] of PLATES) {
    let ring = points(path);
    if (width) ring = outline(ring, width);
    if (at) ring = ring.map((p) => place(p, at));
    ring = clean(ring);
    const color = linear(hex), face = inset(ring, EDGE);
    const put = ([x, y], z, [nx, ny, nz]) => out.push(x - 256, 256 - y, z, nx, -ny, nz, ...color, part);
    const quad = (a, b, za, c, d, zc, n, m) => {
      put(a, za, n), put(b, za, m), put(d, zc, m);
      put(a, za, n), put(d, zc, m), put(c, zc, n);
    };
    for (const i of triangles(face)) put(face[i], front, [0, 0, 1]);
    // An edge between two short pieces of a curve gets one soft normal, and a corner stays sharp.
    const soft = (i, n) => {
      const other = normal(ring.at(i - 1), ring[i % ring.length]);
      const next = normal(ring[i % ring.length], ring[(i + 1) % ring.length]);
      if (other[0] * next[0] + other[1] * next[1] < 0.7) return n;
      const x = other[0] + next[0], y = other[1] + next[1], length = Math.hypot(x, y);
      return [x / length, y / length];
    };
    ring.forEach((a, i) => {
      const j = (i + 1) % ring.length, b = ring[j], n = normal(a, b);
      const na = soft(i, n), nb = soft(j, n);
      quad(a, b, back, a, b, front - EDGE, [...na, 0], [...nb, 0]);
      const up = ([x, y]) => [x * 0.7, y * 0.7, 0.7];
      quad(a, b, front - EDGE, face[i], face[j], front, up(na), up(nb));
    });
  }
  return new Float32Array(out);
}
