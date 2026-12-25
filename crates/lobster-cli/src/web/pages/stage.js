// The first chart in 3D. The numbers are those of the flat chart, the heights start at zero, and the
// picture always fits: a new window size changes the scale and never the proportions.

import { orEmpty } from "./analysis.js";
import { hideTip, showTip } from "./draw.js";
import { Camera, lighting, limit } from "./camera.js";
import { Light } from "./light.js";
import { exact, short, ticks } from "./numbers.js";
import { make } from "./ui.js";

/** The first turn and tilt. The tilt is high, so that a row does not hide the next one. */
const START = { turn: 0.3, tilt: 0.74 };
/** From here, the picture looks almost like a flat table. */
const ABOVE = { turn: 0, tilt: 1.35 };
const TURN = [-0.55, 0.55];
/** Below the first number, the names of the rows would cover each other. */
const TILT = [0.6, 1.25];
const OPEN = 1100;
const TALL = 1.05;
/** The room for the texts above and below the blocks, in pixels. */
const PAD = { top: 76, bottom: 44 };
const KEYS = { ArrowLeft: [-0.1, 0], ArrowRight: [0.1, 0], ArrowUp: [0, 0.1], ArrowDown: [0, -0.1] };

/** Cuts a text as the page does it. */
export function cut(pen, text, room) {
  let letters = [...text];
  if (pen.measureText(text).width <= room + 1) return text;
  while (letters.length > 1 && pen.measureText(`${letters.join("")}…`).width > room) letters = letters.slice(0, -1);
  return `${letters.join("")}…`;
}

export class Stage {
  /** False when this browser cannot draw in 3D. */
  works = false;
  #abort = new AbortController();
  #frame = 0;
  /** The turn and the tilt that the person added, and how much of them the picture shows. */
  #added = { turn: 0, tilt: 0 };
  #shown = { turn: 0, tilt: 0 };
  #start = null;
  #last = 0;
  #pointed = null;

  /** `browse(filter)` opens the records of a block. An exported page has no records, so it gives `null`. */
  constructor(table, browse) {
    this.table = table;
    this.browse = browse;
    this.canvas = make("canvas", { tabIndex: 0 });
    this.canvas.setAttribute("role", "img");
    this.labels = make("div", { className: "labels" });
    this.labels.setAttribute("aria-hidden", "true");
    this.element = make("div", { className: "stage3d" }, this.canvas, this.labels,
      make("p", { className: "note hint", textContent: `Drag to turn it.${browse ? " Click a block to see its records." : ""}` }));
    try {
      this.light = new Light(this.canvas);
      this.works = true;
    } catch {
      return;
    }
    this.#makeLabels();
    const { signal } = this.#abort;
    this.dark = matchMedia("(prefers-color-scheme: dark)");
    this.still = matchMedia("(prefers-reduced-motion: reduce)");
    this.dark.addEventListener("change", () => this.#wake(), { signal });
    this.watch = new ResizeObserver(() => this.#wake());
    this.watch.observe(this.element);
    this.#listen(signal);
  }

  #listen(signal) {
    const { canvas } = this;
    let drag = null;
    const on = (name, work) => canvas.addEventListener(name, work, { signal });
    on("pointerdown", (event) => {
      if (event.button !== 0) return;
      canvas.setPointerCapture(event.pointerId);
      drag = { x: event.clientX, y: event.clientY, moved: 0 };
    });
    on("pointermove", (event) => {
      if (!drag) {
        this.#point(event);
        return;
      }
      const [x, y] = [event.clientX - drag.x, event.clientY - drag.y];
      drag = { x: event.clientX, y: event.clientY, moved: drag.moved + Math.abs(x) + Math.abs(y) };
      // A hand is never quite still during a click.
      if (drag.moved < 4) return;
      this.#pointed = null;
      hideTip();
      this.#turn(-x * 0.005, y * 0.004);
    });
    on("pointerup", (event) => {
      const place = drag && drag.moved < 4 ? this.#find(event) : null;
      drag = null;
      if (place && this.browse) this.browse(this.table.filter(...place));
    });
    on("pointercancel", () => (drag = null));
    on("pointerleave", () => {
      this.#pointed = null;
      hideTip();
      this.#wake();
    });
    on("keydown", (event) => {
      const step = KEYS[event.key];
      if (!step) return;
      event.preventDefault();
      this.#turn(...step);
    });
    on("webglcontextlost", (event) => {
      event.preventDefault();
      this.works = false;
    });
    on("webglcontextrestored", () => {
      this.light = new Light(canvas);
      this.works = true;
      this.#wake();
    });
  }

  #turn(turn, tilt) {
    this.#added.turn = limit(this.#added.turn + turn, TURN.map((end) => end - START.turn));
    this.#added.tilt = limit(this.#added.tilt + tilt, TILT.map((end) => end - START.tilt));
    this.#wake();
  }

  /** Shows other numbers. The canvas stays, so a hand that turns the picture keeps it. */
  show(table) {
    this.table = table;
    this.measured = null;
    this.#pointed = null;
    this.labels.replaceChildren();
    this.#makeLabels();
    this.#wake();
  }

  #makeLabels() {
    this.canvas.setAttribute("aria-label", `${this.table.title}. The arrow keys turn the picture.`);
    const { names, highest: [row, column], values, columnName, max } = this.table;
    const add = (text, className = "") => {
      const element = make("span", { textContent: text, className });
      this.labels.append(element);
      return element;
    };
    this.names = names.map((name) => add(orEmpty(name), "row"));
    this.levels = ticks(0, max, 4).map((at) => ({ at: at / max, element: add(short(at)) }));
    this.marks = [];
    this.top = make("span", { className: "top" }, make("strong", { textContent: short(values[row][column]) }),
      `${orEmpty(names[row])}, ${columnName(column)}`);
    this.labels.append(this.top);
  }

  /** Draws one frame. A picture that does not move needs no more of them. */
  #wake() {
    if (!this.#frame && this.works) this.#frame = requestAnimationFrame((now) => this.#draw(now));
  }

  /** The picture of this moment with its texts, on a canvas of its own. */
  picture() {
    cancelAnimationFrame(this.#frame);
    this.#start = -OPEN;
    this.#draw(performance.now());
    const { canvas } = this;
    const { clientWidth: width, clientHeight: height } = canvas;
    const copy = make("canvas", { width: canvas.width, height: canvas.height });
    const pen = copy.getContext("2d");
    pen.fillStyle = getComputedStyle(document.body).backgroundColor;
    pen.fillRect(0, 0, copy.width, copy.height);
    // The browser keeps the pixels of WebGL only until the end of this task.
    pen.drawImage(canvas, 0, 0);
    pen.scale(copy.width / width, copy.height / height);
    pen.textBaseline = "middle";
    const area = canvas.getBoundingClientRect();
    const texts = document.createTreeWalker(this.labels, NodeFilter.SHOW_TEXT);
    while (texts.nextNode()) {
      const { textContent, parentElement } = texts.currentNode;
      if (parentElement.closest("[hidden]")) continue;
      const range = document.createRange();
      range.selectNode(texts.currentNode);
      const text = range.getBoundingClientRect();
      const { color, fontStyle, fontWeight, fontSize, fontFamily, maxWidth } = getComputedStyle(parentElement);
      pen.fillStyle = color;
      pen.font = `${fontStyle} ${fontWeight} ${fontSize} ${fontFamily}`;
      pen.fillText(cut(pen, textContent, parseFloat(maxWidth) || Infinity), text.left - area.left, text.top - area.top + text.height / 2);
    }
    return copy;
  }

  /** Half of the size of the stage. It has the shape of the free area, so the rows never get too close. */
  #half(width, height) {
    const shape = limit((width - 2 * this.side) / (height - PAD.top - PAD.bottom), [0.5, 2.6]);
    return [1.05 * shape, TALL, limit(this.table.names.length * 0.26, [0.7, 1.9])];
  }

  #draw(now) {
    this.#frame = 0;
    const { clientWidth: width, clientHeight: height } = this.canvas;
    if (!this.works || width < 80 || !height) return;
    const isStill = this.still.matches;
    this.#start ??= now;
    const open = isStill ? 1 : Math.min((now - this.#start) / OPEN, 1);
    // The picture follows the hand with a small delay, which hides the steps of a mouse.
    const follow = isStill ? 1 : 1 - Math.exp(-Math.min(now - this.#last, 50) / 60);
    this.#last = now;
    let isMoving = open < 1;
    for (const part of ["turn", "tilt"]) {
      const rest = this.#added[part] - this.#shown[part];
      const isNear = Math.abs(rest) < 0.0005;
      this.#shown[part] += isNear ? rest : rest * follow;
      if (!isNear) isMoving = true;
    }
    const swing = 1 - (1 - open) ** 3;
    const from = (part) => ABOVE[part] + (START[part] - ABOVE[part]) * swing + this.#shown[part];
    const view = { turn: from("turn"), tilt: Math.min(from("tilt"), 1.45) };

    const scale = Math.min(devicePixelRatio, 2);
    const [w, h] = [Math.round(width * scale), Math.round(height * scale)];
    if (this.canvas.width !== w || this.canvas.height !== h) Object.assign(this.canvas, { width: w, height: h });
    this.#measure(width);
    this.half = this.#half(width, height);
    this.camera = new Camera(view, this.half, this.#corners(), width, height, { ...PAD, side: this.side });
    this.light.draw(this.#cells(open), this.#values(open), w, h);
    this.#place(width, open);
    if (isMoving) this.#wake();
  }

  /** The corners of the floor, and the upper corners of all blocks at their full height. */
  #corners() {
    const { values, max } = this.table;
    const [x, height, z] = this.half;
    const floor = [[-x, 0, -z], [x, 0, -z], [-x, 0, z], [x, 0, z]];
    return [...floor, ...values.flatMap((row, r) => row.flatMap((value, c) => (
      [[0, 0], [0, 1], [1, 0], [1, 1]].map(([down, right]) => this.#at(r + down, c + right, (value / max) * height)))))];
  }

  #cells(open) {
    const { values, max, highest } = this.table;
    const columns = values[0].length;
    return new Float32Array(values.flatMap((row, r) => row.flatMap((value, c) => {
      // A frame has no number for a small group.
      if (value === null) return [];
      // The blocks come up from the left to the right.
      const up = limit(open * 1.5 - (c / columns) * 0.5, [0, 1]) ** 2;
      const isHighest = r === highest[0] && c === highest[1];
      return [c, r, (value / max) * up, Number(isHighest)];
    })));
  }

  #values(open) {
    const { half, camera, table: { values, names, highest: [row, column] } } = this;
    return lighting({
      camera, half, isDark: this.dark.matches, cells: [values[0].length, names.length],
      hotAt: this.#at(row + 0.5, column + 0.5, half[1] * 0.55 * open), hotOn: open,
    });
  }

  /** A place on the stage, from a row, a column and a height. */
  #at(row, column, height) {
    const [columns, rows] = [this.table.values[0].length, this.table.names.length];
    return [((column / columns) * 2 - 1) * this.half[0], height, ((row / rows) * 2 - 1) * this.half[2]];
  }

  /** The room at both sides for the longest name, so that a turn never cuts a text. */
  #measure(width) {
    if (this.measured === width) return;
    this.measured = width;
    for (const name of this.names) name.style.maxWidth = `${Math.max(60, width * 0.2)}px`;
    this.side = Math.max(48, ...this.names.map(({ offsetWidth }) => offsetWidth)) + 28;
    this.line = Math.max(0, ...this.names.map(({ offsetHeight }) => offsetHeight));
    for (const { element } of this.marks) element.remove();
    this.marks = this.table.marks(Math.floor((width - 2 * this.side) / 80)).map(([column, text]) => {
      const element = make("span", { textContent: text });
      this.labels.append(element);
      return { column, element, wide: element.offsetWidth };
    });
  }

  /** The place next to the blocks at one side. A tall block leans over the edge of the stage. */
  #beside(side, [x, y]) {
    const { camera, half, table: { values, max } } = this;
    let far = side * x;
    values.forEach((row, r) => {
      const [edge, , z] = this.#at(r + 1, side > 0 ? row.length : 0, 0);
      const [low, high] = [0, (row.at(side > 0 ? -1 : 0) / max) * half[1]].map((height) => camera.project([edge, height, z]));
      if (y > low[1] + 8 || y < high[1] - 8) return;
      const part = limit((low[1] - y) / (low[1] - high[1] || 1), [0, 1]);
      far = Math.max(far, side * (low[0] + (high[0] - low[0]) * part));
    });
    return [side * far + side * 14, y];
  }

  /** Puts the texts next to their things. They stay upright and keep their size. */
  #place(width, open) {
    const { camera, half } = this;
    const put = (element, [x, y], shiftX, shiftY = -50) => {
      element.style.transform = `translate(${x.toFixed(1)}px, ${y.toFixed(1)}px) translate(${shiftX}%, ${shiftY}%)`;
    };
    this.labels.style.opacity = limit(open * 3 - 2, [0, 1]);
    // All texts are at the side near the eye. At the other side, blocks can stand in front of them.
    const side = this.#shown.turn + START.turn >= 0 ? 1 : -1;
    const shift = side < 0 ? -100 : 0;
    // In a small window the rows are closer together than two lines of text.
    let lowest = -Infinity;
    this.names.forEach((name, r) => {
      const [, , z] = this.#at(r + 0.5, 0, 0);
      const [x, y] = this.#beside(side, camera.project([side * half[0], 0, z]));
      lowest = Math.max(y, lowest + this.line);
      put(name, [x, lowest], shift);
      name.classList.toggle("on", this.#pointed?.[0] === r);
    });
    // Seen from above, the heights are close together, and a text must not cover another one.
    let [, last] = camera.project([side * half[0], 0, -half[2]]);
    for (const { at, element } of this.levels) {
      const [x, y] = camera.project([side * half[0], at * half[1], -half[2]]);
      element.hidden = last - y < 16;
      if (element.hidden) continue;
      last = y;
      put(element, this.#beside(side, [x, y]), shift);
    }
    let free = -Infinity;
    for (const { column, element, wide } of this.marks) {
      const [x] = this.#at(0, column, 0);
      const [left, top] = camera.project([x, 0, half[2]]);
      element.hidden = left - wide / 2 < free;
      if (element.hidden) continue;
      free = left + wide / 2 + 10;
      put(element, [left, top + 18], -50);
    }
    const [row, column] = this.table.highest;
    const [x, y] = camera.project(this.#at(row + 0.5, column + 0.5, half[1]));
    const isRight = x > width / 2;
    this.top.classList.toggle("right", isRight);
    put(this.top, [x, y - 10], isRight ? -100 : 0, -100);
  }

  /** The nearest block at the pointer, as a row and a column. */
  #find({ offsetX, offsetY }) {
    if (!this.camera) return null;
    const { camera, table: { values, max }, half } = this;
    const ray = camera.ray(offsetX, offsetY);
    const [wide, deep] = [(half[0] / values[0].length) * 0.8, (half[2] / values.length) * 0.62];
    let [best, near] = [null, Infinity];
    values.forEach((row, r) => row.forEach((value, c) => {
      if (value === null) return;
      const [x, , z] = this.#at(r + 0.5, c + 0.5, 0);
      const box = [[x - wide, x + wide], [0, Math.max(value / max, 0.006) * half[1]], [z - deep, z + deep]];
      let [from, to] = [0, near];
      box.forEach((ends, i) => {
        const [a, b] = ends.map((end) => (end - camera.eye[i]) / (ray[i] || 1e-9));
        from = Math.max(from, Math.min(a, b));
        to = Math.min(to, Math.max(a, b));
      });
      if (from < to) [best, near] = [[r, c], from];
    }));
    return best;
  }

  #point(event) {
    const place = this.#find(event);
    this.canvas.style.cursor = place && this.browse ? "pointer" : "grab";
    if (String(place) !== String(this.#pointed)) {
      this.#pointed = place;
      this.#wake();
    }
    if (!place) {
      hideTip();
      return;
    }
    const [r, c] = place;
    const { names, values, columnName } = this.table;
    const lines = [`${orEmpty(names[r])}, ${columnName(c)}`];
    if (this.browse) lines.push("Click to see these records");
    showTip(event.clientX, event.clientY, exact(values[r][c]), ...lines);
  }

  stop() {
    this.#abort.abort();
    cancelAnimationFrame(this.#frame);
    this.watch?.disconnect();
    this.works = false;
    this.light?.free();
    this.labels.replaceChildren();
    // A canvas without a size has no picture.
    this.canvas.width = 0;
  }
}
