// Paints a picture that the server laid out: marks in their order, and places with numbers. The page
// has no layout and no rules of its own, so it cannot differ from the files and the desktop app.

import { hideTip, putTip } from "./draw.js";
import { make } from "./ui.js";

/** A heat is a part of the way between two colors. */
const MIX = { heat: ["--heat-low", "--heat-high"], above: ["--line", "--s0"], below: ["--line", "--s1"] };
const PLAIN = { ink: "--ink", quiet: "--muted", grid: "--line", surface: "--base" };
const STEPS = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 };

/** A color by its name from the server. */
export function color([name, part]) {
  const mix = MIX[name];
  if (!mix) return `var(${PLAIN[name] ?? `--${name}`})`;
  return `color-mix(in srgb, var(${mix[1]}) ${(part * 100).toFixed(1)}%, var(${mix[0]}))`;
}

function shape(name, values = {}, text) {
  const element = document.createElementNS(document.querySelector("#icons").namespaceURI, name);
  for (const [key, value] of Object.entries(values)) element.setAttribute(key, value);
  if (text !== undefined) element.textContent = text;
  return element;
}

const box = ([x, y, width, height]) => ({ x, y, width, height });

/** One mark as an element of SVG. */
function drawn([kind, paint, place, extra, text]) {
  const element = {
    rect: () => shape("rect", box(place)),
    line: () => shape("line", { x1: place[0], y1: place[1], x2: place[2], y2: place[3] }),
    curve: () => shape("path", { d: place }),
    band: () => shape("path", { d: place, "fill-opacity": extra }),
    slice: () => shape("path", { d: place }),
    dot: () => shape("circle", { cx: place[0], cy: place[1], r: place[2] }),
    speck: () => shape("circle", { cx: place[0], cy: place[1], r: place[2], "fill-opacity": extra }),
    text: () => shape("text", { x: place[0], y: place[1], "font-size": place[2], "text-anchor": extra }, text),
  }[kind]();
  element.setAttribute("class", `mark-${kind}`);
  element.style[kind === "line" || kind === "curve" ? "stroke" : "fill"] = color(paint);
  return element;
}

/** The sign at the place that a person looks at. */
function sign({ area, path, look }) {
  if (path) return shape("path", { class: "outline", d: path });
  const [x, y, width, height] = area;
  if (look === "dot") return shape("circle", { class: "outline", cx: x + width / 2, cy: y + height / 2, r: 6 });
  return shape("rect", { class: look === "strip" ? "strip" : "outline", ...box(area) });
}

/** The numbers of a place in a plot. With more than one series, each one has its color. */
function showNumbers(x, y, { group, values }, color) {
  const lines = values.map(([number, name, ink]) => {
    const text = make("strong", { textContent: number });
    if (!ink) return [text, ...(name ? [make("span", { textContent: name })] : [])];
    const dot = make("i", {});
    dot.style.background = color(ink);
    return [make("span", { className: "series" }, dot, make("span", { textContent: name ?? "" }), text)];
  });
  putTip(x, y, ...(group ? [make("span", { textContent: group })] : []), ...lines.flat());
}

/** The numbers of a place in one line, for a screen reader. */
function spoken({ group, values }) {
  const texts = values.map(([number, name]) => (name ? `${name}: ${number}` : number));
  return [group, ...texts].filter(Boolean).join(", ");
}

/** The picture on the page. The pointer and the arrow keys show the numbers of each place. */
export function paint({ size: [width, height], marks, names, spots: all }, title) {
  const svg = shape("svg", { class: "plot", viewBox: `0 0 ${width} ${height}`, role: "img", "aria-label": title });
  const element = make("div", { className: "plot-box" }, svg);
  svg.append(...marks.map(drawn));
  if (!all.length) return element;
  // The answer has each name one time, and the places have only its number.
  const named = (at) => (at === null ? null : names[at]);
  const spots = all.map(({ group, values, ...place }) => (
    { ...place, group: named(group), values: values.map(([number, name, ink]) => [number, named(name), ink]) }));
  const light = shape("g");
  const places = shape("g", { class: "places" });
  // The last place is on top, so the browser finds the nearest one.
  places.append(...spots.map(({ area, path }, i) => {
    const place = path ? shape("path", { d: path }) : shape("rect", box(area));
    place.dataset.at = i;
    return place;
  }));
  const said = make("p", { className: "said" });
  said.setAttribute("role", "status");
  svg.append(light, places);
  element.append(said);
  svg.setAttribute("tabindex", "0");
  svg.setAttribute("aria-label", `${title}. The arrow keys go through the numbers.`);
  let at = -1;
  const leave = () => {
    at = -1;
    light.replaceChildren();
    hideTip();
  };
  const show = (next, x, y) => {
    if (next !== at) light.replaceChildren(sign(spots[next]));
    at = next;
    showNumbers(x, y, spots[next], color);
  };
  svg.addEventListener("pointermove", (event) => {
    const place = event.target.dataset?.at;
    if (place === undefined) leave();
    else show(Number(place), event.clientX, event.clientY);
  });
  svg.addEventListener("pointerleave", leave);
  svg.addEventListener("blur", leave);
  svg.addEventListener("keydown", (event) => {
    const last = spots.length - 1;
    const step = STEPS[event.key];
    let next = { Home: 0, End: last }[event.key];
    if (step) next = Math.min(Math.max(at + step, 0), last);
    if (event.key === "Escape") leave();
    if (next === undefined) return;
    event.preventDefault();
    const { left, top, width: wide, height: high } = places.children[next].getBoundingClientRect();
    show(next, left + wide / 2, top + Math.min(high / 2, 60));
    said.textContent = spoken(spots[next]);
  });
  return element;
}

/** Paints the same marks on a canvas, for a PNG file. The colors are those of the page now. */
export function onCanvas({ size: [width, height], marks }, scale = 2) {
  const canvas = make("canvas", { width: width * scale, height: height * scale });
  const pen = canvas.getContext("2d");
  const probe = make("span");
  document.body.append(probe);
  const { fontFamily } = getComputedStyle(probe);
  const known = new Map();
  // A canvas knows no variables of the page, so the browser reads each color first.
  const real = (paint) => {
    const text = color(paint);
    if (!known.has(text)) {
      probe.style.color = text;
      known.set(text, getComputedStyle(probe).color);
    }
    return known.get(text);
  };
  pen.scale(scale, scale);
  pen.lineJoin = pen.lineCap = "round";
  pen.fillStyle = real(["surface"]);
  pen.fillRect(0, 0, width, height);
  for (const [kind, paint, place, extra, text] of marks) {
    pen.fillStyle = pen.strokeStyle = real(paint);
    pen.lineWidth = kind === "curve" ? 2 : 1;
    if (kind === "rect") {
      pen.fillRect(...place);
    } else if (kind === "line") {
      const [x1, y1, x2, y2] = place;
      pen.stroke(new Path2D(`M${x1} ${y1}L${x2} ${y2}`));
    } else if (kind === "dot" || kind === "speck") {
      const [x, y, radius] = place;
      pen.beginPath();
      pen.arc(x, y, radius, 0, 2 * Math.PI);
      pen.globalAlpha = extra ?? 1;
      pen.fill();
      pen.globalAlpha = 1;
      pen.strokeStyle = real(["surface"]);
      if (kind === "dot") pen.stroke();
    } else if (kind === "curve") {
      pen.stroke(new Path2D(place));
    } else if (kind === "text") {
      const [x, y, size] = place;
      pen.font = `${size}px ${fontFamily}`;
      pen.textAlign = { start: "left", middle: "center", end: "right" }[extra];
      pen.fillText(text, x, y);
    } else {
      pen.globalAlpha = kind === "band" ? extra : 1;
      pen.fill(new Path2D(place));
      pen.globalAlpha = 1;
      pen.strokeStyle = real(["surface"]);
      // A thin line between two slices.
      if (kind === "slice") pen.stroke(new Path2D(place));
    }
  }
  probe.remove();
  return canvas;
}
