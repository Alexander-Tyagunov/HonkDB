// The 3D view of single records in an exported page. The places, the lines and the texts come from
// the app, so that both show the same.

const FLOOR_AT = -0.9;
const TARGET = [0, -0.08, 0];
/** The tangent of half the angle of view, as in the app. */
const LENS = 0.32;
const [CLOSE, WIDE] = [0.05, 40];
const NEARER = [2.2, 14];
const CLOUD_KEYS = {
  ArrowLeft: [-0.1, 0, 1], ArrowRight: [0.1, 0, 1], ArrowUp: [0, 0.1, 1], ArrowDown: [0, -0.1, 1],
  "+": [0, 0, 0.85], "=": [0, 0, 0.85], "-": [0, 0, 1.18],
};

const within = (value, [low, high]) => Math.min(Math.max(value, low), high);
const times = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];

/** A colour of the style sheet as light, without the gamma of the screen. */
function light(name) {
  const text = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  return [1, 3, 5].map((i) => (parseInt(text.slice(i, i + 2), 16) / 255) ** 2.2);
}

class Cloud {
  works = false;
  #abort = new AbortController();
  #frame = 0;
  #pointed = -1;
  #far = -1;

  /** `lines(i)` gives the texts of a point for its hint. */
  constructor(data, lines) {
    this.data = data;
    this.lines = lines;
    [this.turn, this.tilt, this.distance] = data.view;
    this.group = -1;
    this.canvas = make("canvas", { tabIndex: 0 });
    this.canvas.setAttribute("role", "img");
    this.canvas.setAttribute("aria-label", `${data.title}. The arrow keys turn the picture.`);
    this.labels = make("div", { className: "labels" });
    this.labels.setAttribute("aria-hidden", "true");
    this.element = make("div", { className: "stage3d" }, this.canvas, this.labels,
      make("p", { className: "note hint", textContent: "Drag to turn it. Pinch, or press + and -, to change the distance." }));
    try {
      this.#start();
    } catch {
      return;
    }
    this.watch = new ResizeObserver(() => this.#wake());
    this.watch.observe(this.element);
    const { signal } = this.#abort;
    matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => this.#wake(), { signal });
    this.#listen();
  }

  #start() {
    this.dots = new Dots(this.canvas);
    const { places, groups } = this.data;
    this.dots.fill(this.dots.points, new Float32Array(groups.flatMap((group, i) => (
      [places[i * 3], places[i * 3 + 1], places[i * 3 + 2], group]))));
    this.#far = -1;
    this.works = true;
  }

  #listen() {
    const { canvas } = this;
    let drag = null;
    canvas.addEventListener("pointerdown", (event) => {
      if (event.button !== 0) return;
      canvas.setPointerCapture(event.pointerId);
      drag = [event.clientX, event.clientY];
      this.#point(-1);
    });
    canvas.addEventListener("pointermove", (event) => {
      if (!drag) {
        this.#point(this.#find(event.offsetX, event.offsetY), event);
        return;
      }
      this.#move((drag[0] - event.clientX) * 0.007, (event.clientY - drag[1]) * 0.006, 1);
      drag = [event.clientX, event.clientY];
    });
    for (const name of ["pointerup", "pointercancel"]) canvas.addEventListener(name, () => (drag = null));
    canvas.addEventListener("pointerleave", () => this.#point(-1));
    // A pinch arrives as a wheel with this key. A plain wheel moves the page around the view.
    canvas.addEventListener("wheel", (event) => {
      if (!event.ctrlKey) return;
      event.preventDefault();
      this.#move(0, 0, Math.exp(event.deltaY * 0.01));
    }, { passive: false });
    canvas.addEventListener("keydown", (event) => {
      const step = CLOUD_KEYS[event.key];
      if (!step || event.ctrlKey || event.metaKey) return;
      event.preventDefault();
      this.#move(...step);
    });
    canvas.addEventListener("webglcontextlost", (event) => {
      event.preventDefault();
      this.works = false;
    });
    canvas.addEventListener("webglcontextrestored", () => {
      if (this.#abort.signal.aborted) return;
      this.#start();
      this.#wake();
    });
  }

  #move(turn, tilt, zoom) {
    this.turn += turn;
    this.tilt = within(this.tilt + tilt, [-0.05, 1.5]);
    this.distance = within(this.distance * zoom, NEARER);
    this.#wake();
  }

  /** Ends the view and gives its memory back. */
  stop() {
    this.#abort.abort();
    this.#point(-1);
    cancelAnimationFrame(this.#frame);
    this.watch?.disconnect();
    this.works = false;
    this.dots?.gl.getExtension("WEBGL_lose_context")?.loseContext();
  }

  /** Shows one group in its colour and the others quietly. -1 shows all. */
  select(group) {
    this.group = group;
    this.#point(-1);
    this.#wake();
  }

  #wake() {
    if (!this.#frame && this.works) this.#frame = requestAnimationFrame(() => this.#draw());
  }

  /** The directions and the scale of the camera for this size of the picture. */
  #look() {
    const { clientWidth: width, clientHeight: height } = this.canvas;
    const [ts, tc, ps, pc] = [Math.sin(this.turn), Math.cos(this.turn), Math.sin(this.tilt), Math.cos(this.tilt)];
    // A narrow picture needs a larger distance, so that the sides are not cut.
    const distance = this.distance * Math.max(1, (1.15 * height) / width);
    this.camera = {
      width, height, distance,
      right: [tc, 0, -ts], back: [ts * pc, ps, tc * pc], up: [-ts * ps, pc, -tc * ps],
    };
  }

  #project(x, y, z) {
    const { width, height, distance, right, up, back } = this.camera;
    const from = [x - TARGET[0], y - TARGET[1], z - TARGET[2]];
    const depth = Math.max(distance - times(from, back), 0.01);
    const scale = height / 2 / LENS / depth;
    return [width / 2 + times(from, right) * scale, height / 2 - times(from, up) * scale, depth, scale];
  }

  #matrix() {
    const { width, height, distance, right, up, back } = this.camera;
    const y = 1 / LENS;
    const x = (y * height) / width;
    const [k, more] = [(WIDE + CLOSE) / (CLOSE - WIDE), (2 * WIDE * CLOSE) / (CLOSE - WIDE)];
    const z = -times(back, TARGET) - distance;
    return new Float32Array([
      ...[0, 1, 2].flatMap((i) => [right[i] * x, up[i] * y, back[i] * k, -back[i]]),
      -times(right, TARGET) * x, -times(up, TARGET) * y, z * k + more, -z,
    ]);
  }

  /** The two walls behind the points change with the turn, and the lines and texts with them. */
  #walls() {
    const far = (Math.sin(this.turn) >= 0 ? 0 : 2) + (Math.cos(this.turn) >= 0 ? 0 : 1);
    if (far === this.#far) return;
    this.#far = far;
    const { lines, labels } = this.data.walls[far];
    this.dots.fill(this.dots.lines, new Float32Array(lines));
    // The names come first. A number that touches a name is not shown.
    this.texts = labels.map(([x, y, z, text, isName]) => (
      { at: [x, y, z], isName, element: make("span", { textContent: text, className: isName ? "name" : "" }) }
    )).sort((a, b) => b.isName - a.isName);
    this.labels.replaceChildren(...this.texts.map(({ element }) => element));
    for (const text of this.texts) [text.wide, text.high] = [text.element.offsetWidth, text.element.offsetHeight];
  }

  #draw() {
    this.#frame = 0;
    const { canvas, data } = this;
    if (!this.works || canvas.clientWidth < 80 || !canvas.clientHeight) return;
    this.#look();
    this.#walls();
    const scale = Math.min(devicePixelRatio, 2);
    const size = [canvas.clientWidth, canvas.clientHeight].map((side) => Math.round(side * scale));
    if (canvas.width !== size[0] || canvas.height !== size[1]) Object.assign(canvas, { width: size[0], height: size[1] });
    const i = this.#pointed;
    const pointed = i < 0 ? [0, 0, 0, 0] : [...data.places.slice(i * 3, i * 3 + 3), 1];
    const isDark = Number(matchMedia("(prefers-color-scheme: dark)").matches);
    this.dots.draw({
      view: this.#matrix(), right: this.camera.right, up: this.camera.up, fog: light("--page"),
      colors: this.#colors(), size, radius: data.radius,
      near: this.camera.distance - 1.7, floorAt: FLOOR_AT, floorLight: data.floorLight,
      group: this.group, isDark, pointed,
    }, ...size);
    this.#place();
  }

  /** One colour for each group, and the last one for the lines. */
  #colors() {
    const all = ["--k0", "--k1", "--k2", "--muted"];
    return [0, 1, 2, 3].flatMap((i) => light(all[Math.min(i + this.data.first, 3)]));
  }

  /** Puts the texts next to their things. They stay upright and keep their size. */
  #place() {
    const names = [];
    for (const { at, isName, element, wide, high } of this.texts) {
      const [x, y] = this.#project(...at);
      // A text at the edge moves in, so that it is not cut.
      const left = Math.max(Math.min(x - wide / 2, this.camera.width - wide - 6), 6);
      const top = y - high / 2;
      const touches = (box) => left < box[0] + box[2] && box[0] < left + wide && top < box[1] + box[3] && box[1] < top + high;
      element.hidden = !isName && names.some(touches);
      if (isName) names.push([left, top, wide, high]);
      element.style.transform = `translate(${left.toFixed(1)}px, ${top.toFixed(1)}px)`;
    }
  }

  /** The nearest point under the pointer, or -1. */
  #find(x, y) {
    if (!this.camera) return -1;
    const { places, groups, radius } = this.data;
    let [best, near] = [-1, Infinity];
    for (let i = 0; i < groups.length; i++) {
      if (this.group >= 0 && groups[i] !== this.group) continue;
      const [left, top, depth, scale] = this.#project(places[i * 3], places[i * 3 + 1], places[i * 3 + 2]);
      // A small point is easier to hit than it looks.
      const reach = Math.max(radius * scale, 4);
      if (depth < near && (left - x) ** 2 + (top - y) ** 2 < reach * reach) [best, near] = [i, depth];
    }
    return best;
  }

  #point(i, event) {
    if (i !== this.#pointed) {
      this.#pointed = i;
      this.#wake();
    }
    if (i < 0) hideTip();
    else showTip(event.clientX, event.clientY, ...this.lines(i));
  }
}
