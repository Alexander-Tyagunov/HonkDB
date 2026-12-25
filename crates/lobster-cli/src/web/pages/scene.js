// The small picture of the pages without data: blocks that come up behind the lobster. It shows no
// numbers of a database. It draws only while the blocks move, and then it stands still.

import { Camera, lighting, limit } from "./camera.js";
import { Light } from "./light.js";
import { make } from "./ui.js";

const HEIGHTS = [
  [0.42, 0.66, 0.50, 0.30, 0.46, 0.74, 0.58],
  [0.24, 0.34, 0.20, 0.16, 0.22, 0.38, 1.00],
  [0.10, 0.18, 0.08, 0.05, 0.07, 0.14, 0.26],
];
const [ROWS, COLUMNS] = [HEIGHTS.length, HEIGHTS[0].length];
/** The place of the block with the light. */
const HOT = [1, 6];
const HALF = [1.7, 0.95, 0.75];
const PAD = { top: 8, bottom: 26, side: 26 };
const RISE = 1000;

export class Scene {
  #frame = 0;
  #start = null;

  constructor() {
    this.canvas = make("canvas", {});
    this.element = make("div", { className: "scene" }, this.canvas, make("img", { src: "/mascot.svg", alt: "" }));
    this.element.setAttribute("aria-hidden", "true");
    try {
      this.light = new Light(this.canvas);
    } catch {
      // Without 3D, the page has only the lobster.
      this.canvas.remove();
      return;
    }
    this.dark = matchMedia("(prefers-color-scheme: dark)");
    this.still = matchMedia("(prefers-reduced-motion: reduce)");
    this.dark.addEventListener("change", this.#wake);
    this.watch = new ResizeObserver(this.#wake);
    this.watch.observe(this.canvas);
  }

  #wake = () => {
    if (!this.#frame && this.light) this.#frame = requestAnimationFrame((now) => this.#draw(now));
  };

  #draw(now) {
    this.#frame = 0;
    const { clientWidth: width, clientHeight: height } = this.canvas;
    if (!width || !height) return;
    this.#start ??= now;
    const open = this.still.matches ? 1 : Math.min((now - this.#start) / RISE, 1);
    const scale = Math.min(devicePixelRatio, 2);
    const [w, h] = [Math.round(width * scale), Math.round(height * scale)];
    if (this.canvas.width !== w || this.canvas.height !== h) Object.assign(this.canvas, { width: w, height: h });

    const [x, y, z] = HALF;
    const corners = [-x, x].flatMap((a) => [0, y].flatMap((b) => [-z, z].map((c) => [a, b, c])));
    const swing = (1 - open) ** 3;
    const camera = new Camera({ turn: -0.22 - swing * 0.3, tilt: 0.36 + swing * 0.25 }, HALF, corners, width, height, PAD);
    const cells = HEIGHTS.flatMap((row, r) => row.flatMap((value, c) => {
      const up = 1 - (1 - limit(open * 1.6 - (c / COLUMNS) * 0.6, [0, 1])) ** 3;
      return [c, r, value * up, Number(r === HOT[0] && c === HOT[1])];
    }));
    const hotAt = [((HOT[1] + 0.5) / COLUMNS * 2 - 1) * x, y * 0.55 * open, ((HOT[0] + 0.5) / ROWS * 2 - 1) * z];
    const values = lighting({
      camera, half: HALF, isDark: this.dark.matches, cells: [COLUMNS, ROWS], hotAt, hotOn: open,
    });
    this.light.draw(new Float32Array(cells), values, w, h);
    if (open < 1) this.#wake();
  }

  stop() {
    cancelAnimationFrame(this.#frame);
    this.dark?.removeEventListener("change", this.#wake);
    this.watch?.disconnect();
    this.light?.free();
    this.light = null;
  }
}
