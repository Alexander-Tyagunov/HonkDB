// Draws the flat charts. Each one draws itself again for a new width, so nothing becomes stretched.
// All bars start at zero, and all rows of a chart have one scale.

import { at as heightAt, orEmpty } from "./analysis.js";
import { make } from "./ui.js";
import { exact, monthName, percent, short, signed, ticks } from "./numbers.js";
import { monthMarks, stepMarks } from "./table.js";

const TOP = 20;
const BOTTOM = 26;

function shape(name, values, text) {
  const element = document.createElementNS(document.querySelector("#icons").namespaceURI, name);
  for (const [key, value] of Object.entries(values)) element.setAttribute(key, value);
  if (text !== undefined) element.textContent = text;
  return element;
}

/** The small window at the pointer. */
const tip = make("div", { className: "tip", hidden: true });

export function hideTip() {
  tip.hidden = true;
  // The numbers must not stay on a page without a session.
  tip.replaceChildren();
}
// The person comes back to a page without its pointer at this place.
addEventListener("lobster-cover", hideTip);

export function showTip(x, y, value, ...lines) {
  putTip(x, y, make("strong", { textContent: value }),
    ...lines.filter(Boolean).map((text) => make("span", { textContent: text })));
}

/** The numbers of a place in a plot. With more than one series, each one has its color. */
export function showNumbers(x, y, { group, values }, color) {
  const lines = values.map(([number, name, ink]) => {
    const text = make("strong", { textContent: number });
    if (!ink) return [text, ...(name ? [make("span", { textContent: name })] : [])];
    const dot = make("i", {});
    dot.style.background = color(ink);
    return [make("span", { className: "series" }, dot, make("span", { textContent: name ?? "" }), text)];
  });
  putTip(x, y, ...(group ? [make("span", { textContent: group })] : []), ...lines.flat());
}

function putTip(x, y, ...content) {
  tip.replaceChildren(...content);
  if (!tip.isConnected) document.body.append(tip);
  tip.hidden = false;
  const { offsetWidth: width, offsetHeight: height } = tip;
  const left = x + 16 + width > innerWidth ? x - width - 12 : x + 16;
  const top = y + 16 + height > innerHeight ? y - height - 12 : y + 16;
  tip.style.transform = `translate(${Math.max(left, 4)}px, ${Math.max(top, 4)}px)`;
}

/** A picture that `paint(svg, width)` draws for each new width. The first one lets the bars grow. */
function picture(title, height, paint) {
  const svg = shape("svg", { class: "chart grow", height, role: "img", "aria-label": title });
  let drawn = 0;
  new ResizeObserver(([{ contentRect }]) => {
    const width = Math.floor(contentRect.width);
    if (width === drawn || width < 80) return;
    if (drawn) svg.setAttribute("class", "chart");
    drawn = width;
    svg.setAttribute("viewBox", `0 0 ${width} ${height}`);
    svg.replaceChildren();
    paint(svg, width);
  }).observe(svg);
  svg.addEventListener("pointerleave", hideTip);
  return svg;
}

/**
 * Rows of columns with one scale. `rows` have a name and values. `marks(count)` gives the texts under
 * the columns, and `tell(row, column)` the lines of the small window.
 */
function lanes(title, { rows, height, names = 0, totals = 0, highest, quiet = [], marks, tell, open }) {
  const count = rows[0].values.length;
  const all = rows.flatMap(({ values }) => values);
  const [low, high] = [Math.min(0, ...all), Math.max(0, ...all)];
  return picture(title, height, (svg, width) => {
    // A narrow window has no room for long names.
    const nameWidth = names && Math.min(names, width * 0.26);
    const left = nameWidth + 44;
    const right = width - totals - 2;
    const lane = (height - TOP - BOTTOM) / rows.length;
    const full = lane - (rows.length > 1 ? 14 : 6);
    const size = (right - left) / count;
    const gap = Math.min(Math.max(size * 0.16, size > 4 ? 1 : 0), 5);
    const y = (row, value) => TOP + lane * (row + 1) - ((value - low) / (high - low || 1)) * full;
    const band = shape("rect", { class: "band", x: 0, y: TOP - 14, width: size, height: height - TOP - BOTTOM + 14, visibility: "hidden" });
    svg.append(band);
    const numbers = [];
    rows.forEach(({ name, values }, r) => {
      const levels = ticks(low, high, rows.length > 1 ? 4 : 5);
      // One line for each of many rows is enough, at the highest round number.
      for (const tick of rows.length > 1 ? levels.slice(-1) : levels) {
        svg.append(shape("line", { class: "level", x1: left, x2: right, y1: y(r, tick), y2: y(r, tick) }),
          shape("text", { class: "small", x: left - 8, y: y(r, tick) + 4, "text-anchor": "end" }, short(tick)));
      }
      values.forEach((value, c) => {
        const [from, to] = [y(r, Math.max(value, 0)), y(r, Math.min(value, 0))];
        const isHighest = highest && highest[0] === r && highest[1] === c;
        const kind = isHighest ? "bar hot" : quiet.includes(c) ? "bar part" : "bar";
        if (to - from > 0.2) {
          svg.append(shape("rect", { class: kind, x: left + size * c + gap / 2, y: from,
            width: Math.max(size - gap, 0.5), height: to - from, rx: Math.min(3, (size - gap) / 3, (to - from) / 2) }));
        }
      });
      svg.append(shape("line", { class: "floor", x1: left, x2: right, y1: y(r, 0), y2: y(r, 0) }));
      if (names) {
        const text = shape("text", { class: "name", x: 0, y: y(r, 0) - 5 }, orEmpty(name));
        svg.append(text);
        shorten(text, nameWidth - 4);
      }
      if (totals) {
        const sum = values.reduce((a, b) => a + b, 0);
        svg.append(shape("text", { class: "value", x: width, y: y(r, 0) - 5, "text-anchor": "end" }, short(sum)));
      }
      const number = shape("text", { class: "value", "text-anchor": "middle" });
      numbers.push(number);
      svg.append(number);
    });
    if (totals) svg.append(shape("text", { class: "small", x: width, y: 12, "text-anchor": "end" }, "Total"));
    let free = -Infinity;
    for (const [place, text] of marks(Math.floor((right - left) / 84))) {
      const mark = shape("text", { class: "small", x: left + size * place, y: height - 8, "text-anchor": "middle" }, text);
      svg.append(mark);
      const half = mark.getComputedTextLength() / 2;
      const x = Math.max(half, Math.min(left + size * place, width - half));
      mark.setAttribute("x", x);
      if (x - half < free) mark.remove();
      else free = x + half + 8;
    }
    /** The number over a bar. */
    const label = (r, c) => {
      const value = rows[r].values[c];
      numbers[r].textContent = short(value);
      const half = numbers[r].getComputedTextLength() / 2;
      numbers[r].setAttribute("x", Math.max(left + half, Math.min(left + size * (c + 0.5), right - half)));
      numbers[r].setAttribute("y", y(r, Math.max(value, 0)) - 5);
    };
    const rest = () => {
      band.setAttribute("visibility", "hidden");
      for (const number of numbers) number.textContent = "";
      if (highest) label(...highest);
      hideTip();
    };
    const find = ({ offsetX, offsetY }) => {
      const c = Math.floor((offsetX - left) / size);
      const r = Math.min(Math.max(Math.floor((offsetY - TOP) / lane), 0), rows.length - 1);
      return c >= 0 && c < count && offsetY < height - BOTTOM ? [r, c] : null;
    };
    svg.onpointermove = (event) => {
      const place = find(event);
      svg.style.cursor = place && open ? "pointer" : "";
      if (!place) return rest();
      const [r, c] = place;
      band.setAttribute("x", left + size * c);
      band.setAttribute("visibility", "visible");
      rows.forEach((_, row) => label(row, c));
      showTip(event.clientX, event.clientY, exact(rows[r].values[c]), ...tell(r, c), open && "Click to see these records");
    };
    svg.onpointerout = (event) => svg.contains(event.relatedTarget) || rest();
    svg.onclick = (event) => {
      const place = find(event);
      if (place && open) open(...place);
    };
    rest();
  });
}

/** Cuts a text that is too wide. The small window has the full one. */
function shorten(text, width) {
  let letters = [...text.textContent];
  while (letters.length > 1 && text.getComputedTextLength() > width) {
    letters = letters.slice(0, -1);
    text.textContent = `${letters.join("").trimEnd()}…`;
  }
}

export function drawTable(table, browse) {
  const { names, values, highest, marks, columnName, filter } = table;
  const lane = Math.min(Math.max(430 / names.length, 66), 108);
  return lanes(table.title, {
    rows: names.map((name, r) => ({ name, values: values[r] })),
    height: lane * names.length + TOP + BOTTOM, names: 132, totals: 60, highest, marks,
    tell: (r, c) => [`${orEmpty(names[r])}, ${columnName(c)}`],
    open: (r, c) => browse(filter(r, c)),
  });
}

/** Horizontal bars. They are buttons, so the keyboard reaches them too. */
function bars({ bars: list, kind }, browse) {
  const values = list.map(({ value }) => value);
  const [low, high] = [Math.min(0, ...values), Math.max(0, ...values)];
  const part = (value) => `${(value / (high - low || 1)) * 100}%`;
  return make("ul", { className: "bars grow" }, ...list.map(({ name, value, filter }, i) => {
    const bar = make("span", { className: i ? "bar" : "bar hot" });
    bar.style.left = part(Math.min(value, 0) - low);
    bar.style.width = part(Math.abs(value));
    const text = kind === "changes" && value > 0 ? `+${short(value)}` : short(value);
    const row = make("button", { type: "button", title: `${orEmpty(name)}: ${exact(value)}. Click to see these records` },
      make("span", { className: "name", textContent: orEmpty(name) }),
      make("span", { className: "track" }, bar), make("span", { className: "value", textContent: text }));
    row.addEventListener("click", () => browse(filter));
    return make("li", {}, row);
  }));
}

function time(chart, browse) {
  const { values, first, highest, full, partial } = chart;
  const quiet = [partial[0] ? 0 : -1, partial[1] ? values.length - 1 : -1];
  return lanes(chart.title, {
    rows: [{ values }], height: 236, highest: [0, highest], quiet,
    marks: (count) => monthMarks(first, values.length, count),
    tell: (_, c) => {
      const isPart = quiet.includes(c);
      const change = !isPart && full.includes(c - 1) && values[c - 1] > 0
        && `${signed(values[c] / values[c - 1] - 1)} since ${monthName(first + c - 1)}`;
      return [monthName(first + c), isPart && "Only a part of this month has records", change];
    },
    open: (_, c) => browse(chart.filter(c)),
  });
}

function days(chart, browse) {
  const { values, names } = chart;
  return lanes(chart.title, {
    rows: [{ values }], height: 236, highest: [0, chart.highest],
    marks: (count) => names.map((name, c) => [c + 0.5, count < 7 ? name.slice(0, 3) : name]),
    tell: (_, c) => [`A mean ${names[c]}`],
    open: (_, c) => browse(chart.filter(c)),
  });
}

function steps(chart, browse) {
  const { values, start, step, field, middle } = chart;
  const inMiddle = (c) => start + step * (c + 1) > middle[0] && start + step * c <= middle[1];
  return lanes(chart.title, {
    rows: [{ values }], height: 236, quiet: values.map((_, c) => (inMiddle(c) ? -1 : c)),
    marks: (count) => stepMarks(field, start, step, values.length, count),
    tell: (_, c) => [`${field} from ${short(start + step * c)} to ${short(start + step * (c + 1))}`],
    open: (_, c) => browse(chart.filter(c)),
  });
}

function share({ title, points, of }) {
  const height = 236;
  return picture(title, height, (svg, width) => {
    const [left, right] = [44, width - 8];
    const x = (part) => left + part * (right - left);
    const y = (part) => height - BOTTOM - part * (height - BOTTOM - TOP);
    for (const part of [0.25, 0.5, 0.75, 1]) {
      svg.append(shape("line", { class: "level", x1: left, x2: right, y1: y(part), y2: y(part) }),
        shape("text", { class: "small", x: left - 8, y: y(part) + 4, "text-anchor": "end" }, percent(part)));
    }
    const line = points.map(([a, b]) => `${x(a).toFixed(1)} ${y(b).toFixed(1)}`).join("L");
    const fifth = heightAt(points, 0.2);
    svg.append(shape("path", { class: "area", d: `M${line}L${x(1)} ${y(0)}Z` }), shape("path", { class: "curve", d: `M${line}` }),
      shape("line", { class: "floor", x1: left, x2: right, y1: y(0), y2: y(0) }),
      shape("line", { class: "drop", x1: x(0.2), x2: x(0.2), y1: y(fifth), y2: y(0) }),
      shape("text", { class: "value", x: x(0.2) + 10, y: y(fifth) + 16 }, percent(fifth)));
    for (const [part, text] of [[0.2, "20%"], [0.5, "50%"], [1, `all ${of}`]]) {
      svg.append(shape("text", { class: "small", x: x(part), y: height - 8, "text-anchor": part === 1 ? "end" : "middle" }, text));
    }
    const dot = shape("circle", { class: "dot", r: 4, cx: x(0.2), cy: y(fifth) });
    svg.append(dot);
    const move = (part) => {
      dot.setAttribute("cx", x(part));
      dot.setAttribute("cy", y(heightAt(points, part)));
    };
    svg.onpointermove = ({ offsetX, clientX, clientY }) => {
      const part = Math.min(Math.max((offsetX - left) / (right - left), 0), 1);
      move(part);
      showTip(clientX, clientY, percent(heightAt(points, part)), `from the top ${percent(part)} of ${of}`);
    };
    svg.onpointerleave = () => move(0.2);
  });
}

const DRAW = { table: drawTable, bars, changes: bars, time, days, steps, share };

/** The flat picture of a chart. `browse(filter)` opens the records of a part. */
export function draw(chart, browse) {
  return DRAW[chart.kind](chart, browse);
}

/** The numbers of a chart as a table, for a screen reader and for exact reading. */
export function numbersOf(chart) {
  switch (chart.kind) {
    case "table":
      return { head: ["", ...chart.names.map(orEmpty)],
        rows: chart.values[0].map((_, c) => [chart.columnName(c), ...chart.values.map((row) => exact(row[c]))]) };
    case "time":
      return { head: ["Month", "Value"], rows: chart.values.map((value, i) => [monthName(chart.first + i), exact(value)]) };
    case "days":
      return { head: ["Day", "Mean"], rows: chart.values.map((value, i) => [chart.names[i], exact(value)]) };
    case "steps":
      return { head: [chart.field, "Records"], rows: chart.values.map((value, i) => (
        [`${short(chart.start + chart.step * i)} to ${short(chart.start + chart.step * (i + 1))}`, exact(value)])) };
    case "share":
      return { head: [`Top part of ${chart.of}`, "Share of the total"],
        rows: [0.01, 0.05, 0.1, 0.2, 0.5, 0.8].map((part) => [percent(part), percent(heightAt(chart.points, part))]) };
    default:
      return { head: ["Name", "Value"], rows: chart.bars.map(({ name, value }) => [orEmpty(name), exact(value)]) };
  }
}
