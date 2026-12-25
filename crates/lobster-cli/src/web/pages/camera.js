// The place of the eye and of the sun, and the colours, for all pictures in 3D.

const DISTANCE = 6.5;
const [NEAR, FAR] = [1, 20];

const COLORS = {
  dark: { low: "#4B3A7C", high: "#F3DFB8", hot: "#FF4B2E", base: "#150F20" },
  light: { low: "#EAD3A4", high: "#A8712B", hot: "#E63A1E", base: "#FFFCF6" },
};

export const limit = (value, [low, high]) => Math.min(Math.max(value, low), high);
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const rgb = (text) => [1, 3, 5].map((i) => parseInt(text.slice(i, i + 2), 16) / 255);
/** The graphics processor reads a matrix column by column. */
const byColumn = (rows) => new Float32Array([0, 1, 2, 3].flatMap((column) => rows.map((line) => line[column])));

function unit(a) {
  const size = Math.hypot(...a);
  return a.map((part) => part / size);
}

const SUN = unit([-0.45, 0.8, 0.42]);

/** The place of the eye, and how a point becomes a place on the screen. */
export class Camera {
  /** `points` are the places that must be inside the area. */
  constructor({ turn, tilt }, half, points, width, height, pad) {
    const back = [Math.sin(turn) * Math.cos(tilt), Math.sin(tilt), Math.cos(turn) * Math.cos(tilt)];
    this.eye = back.map((part, i) => part * DISTANCE + (i === 1 ? half[1] * 0.3 : 0));
    this.forward = back.map((part) => -part);
    this.right = [Math.cos(turn), 0, -Math.sin(turn)];
    this.up = cross(this.right, this.forward);
    // The scale is the same for both directions, so the proportions stay.
    const places = points.map((point) => this.#flat(point));
    const [xs, ys] = [places.map(([x]) => x), places.map(([, y]) => y)];
    const [left, right, low, high] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
    const [free, tall] = [width - 2 * pad.side, height - pad.top - pad.bottom];
    this.scale = Math.min(free / (right - left), tall / (high - low));
    this.x = width / 2 - ((left + right) / 2) * this.scale;
    this.y = pad.top + tall / 2 + ((low + high) / 2) * this.scale;
    this.size = [width, height];
  }

  #flat(point) {
    const to = point.map((part, i) => part - this.eye[i]);
    const depth = dot(to, this.forward);
    return [dot(to, this.right) / depth, dot(to, this.up) / depth];
  }

  project(point) {
    const [x, y] = this.#flat(point);
    return [this.x + x * this.scale, this.y - y * this.scale];
  }

  /** The direction from the eye through a place on the screen. */
  ray(x, y) {
    const [a, b] = [(x - this.x) / this.scale, (this.y - y) / this.scale];
    return this.forward.map((part, i) => part + a * this.right[i] + b * this.up[i]);
  }

  /** The same picture as `project`, as a matrix. */
  matrix() {
    const [width, height] = this.size;
    const row = (axis, scale, more) => {
      const line = axis.map((part, i) => part * scale + this.forward[i] * more);
      return [...line, -dot(line, this.eye)];
    };
    const rows = [
      row(this.right, (2 * this.scale) / width, (2 * this.x) / width - 1),
      row(this.up, (2 * this.scale) / height, 1 - (2 * this.y) / height),
      row(this.forward, (FAR + NEAR) / (FAR - NEAR), 0),
      row(this.forward, 1, 0),
    ];
    rows[2][3] -= (2 * FAR * NEAR) / (FAR - NEAR);
    return byColumn(rows);
  }
}

/** Looks from the sun at all blocks. */
function sunMatrix(half) {
  const right = unit(cross([0, 1, 0], SUN));
  const up = cross(SUN, right);
  const size = Math.hypot(half[0], half[2]) + 0.4;
  const line = (axis, scale) => [...axis.map((part) => part * scale), 0];
  return byColumn([line(right, 1 / size), line(up, 1 / size), line(SUN, -1 / (size + 1)), [0, 0, 0, 1]]);
}

/** The numbers for `Light.draw`. `cells` is the number of columns and rows, and `hotOn` goes from 0 to 1. */
export function lighting({ camera, half, isDark, cells, hotAt, hotOn }) {
  const { low, high, hot, base } = COLORS[isDark ? "dark" : "light"];
  return {
    view: camera.matrix(), light: sunMatrix(half), half_: half, eye: camera.eye, sun: SUN, mirror: 1,
    hotAt, hotOn, isDark: Number(isDark), cells,
    low: rgb(low), high: rgb(high), hot: rgb(hot), base: rgb(base),
  };
}
