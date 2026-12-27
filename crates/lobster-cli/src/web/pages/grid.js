// A table that has elements only for the rows on the screen. It uses them again while a person
// scrolls, so a collection with a million records is as fast as a small one.

import { icon, make } from "./ui.js";
import { hasOrder, isNumber, markChoice } from "./schema.js";

const ROW = 36;
const HEAD = 30;
const EXTRA = 10;
const GAP = 24;
/** A browser cannot make an element of any height. A longer table has its own scale. */
const MAX_HEIGHT = 8_000_000;

/** The smallest and the best width of a column. */
function limits({ name, type }) {
  if (name === "id") return [48, 64];
  if (type === "timestamp") return [170, 200];
  if (type === "appointment") return [210, 250];
  if (type === "bool") return [60, 80];
  if (type === "date") return [92, 110];
  const isLong = ["string", "json", "file"].includes(type) || type.startsWith("link ");
  return isLong ? [90, 150] : [84, 104];
}

export class Grid {
  /** Called with the position and the row. */
  onOpen = () => {};
  onSort = null;
  #source = null;
  #columns = [];
  #rows = [];
  #chosen = new Map();
  /** The place in the whole table, in pixels. */
  #top = 0;
  #lastScroll = 0;
  #current = -1;
  #frame = 0;
  #timer = 0;

  constructor(label) {
    this.head = make("div", { className: "grid-head" });
    this.head.setAttribute("role", "row");
    this.head.setAttribute("aria-rowindex", "1");
    this.body = make("div", { className: "grid-body" });
    this.body.setAttribute("role", "rowgroup");
    this.element = make("div", { className: "grid", tabIndex: 0 }, this.head, this.body);
    this.element.setAttribute("role", "grid");
    this.element.setAttribute("aria-label", label);
    this.element.addEventListener("scroll", () => this.#scrolled(), { passive: true });
    this.element.addEventListener("keydown", (event) => this.#key(event));
    this.body.addEventListener("click", ({ target }) => {
      const row = target.closest(".grid-row");
      if (!row || getSelection().toString()) return;
      this.#choose(Number(row.dataset.index));
      const column = this.#columns[target.closest(".link")?.dataset.column];
      const values = this.#source.get(this.#current);
      if (values) (column?.onLink ?? this.onOpen)(values, this.#current);
    });
    this.watch = new ResizeObserver(() => this.#resize());
    this.watch.observe(this.element);
  }

  /** Drops the rows, and the drawing that waits for the next frame. The table shows nothing after this. */
  stop() {
    cancelAnimationFrame(this.#frame);
    clearTimeout(this.#timer);
    this.watch.disconnect();
    this.#source?.stop();
    this.#source = null;
    this.#columns = [];
    this.#rows = [];
    this.body.replaceChildren();
  }

  /**
   * Shows other rows. A column has a `name`, a `type`, `text(row)` and for a link `onLink(row)`.
   * With `keep`, the table stays at its place.
   */
  show(columns, source, { sorted = null, keep = false } = {}) {
    this.#source?.stop();
    const isSame = columns.length === this.#columns.length
      && columns.every(({ name, type }, i) => name === this.#columns[i].name && type === this.#columns[i].type);
    if (!isSame) this.#chosen.clear();
    this.#columns = columns;
    this.#source = source;
    source.onChange = () => this.#ask();
    this.element.setAttribute("aria-rowcount", source.length + 1);
    this.element.setAttribute("aria-colcount", columns.length);
    this.head.replaceChildren(...columns.map((column, i) => this.#header(column, i, sorted)));
    this.body.replaceChildren();
    this.#rows = [];
    this.#choose(-1);
    if (!keep) {
      this.#top = 0;
      this.element.scrollTo(0, 0);
    }
    this.#resize();
  }

  get #view() {
    return Math.max(0, this.element.clientHeight - HEAD);
  }

  /** The largest value of `#top`. */
  get #end() {
    return Math.max(0, this.#source.length * ROW - this.#view);
  }

  get #height() {
    return Math.min(this.#source.length * ROW, MAX_HEIGHT);
  }

  get #hasScale() {
    return this.#source.length * ROW > MAX_HEIGHT;
  }

  #header(column, index, sorted) {
    const isSorted = sorted?.name === column.name;
    const name = make("span", { textContent: column.name });
    const canSort = this.onSort && hasOrder(column.type);
    const title = make(canSort ? "button" : "span", { className: "grid-title" }, name);
    if (isSorted) title.append(icon(sorted.isDown ? "down" : "up"));
    title.title = canSort ? `${column.type}. Click to sort.` : column.type;
    if (canSort) title.addEventListener("click", () => this.onSort(column.name));
    const edge = make("span", { className: "grid-edge" });
    edge.addEventListener("pointerdown", (event) => this.#drag(event, index));
    edge.addEventListener("dblclick", () => {
      this.#chosen.delete(index);
      this.#layout();
    });
    const cell = make("div", { className: isNumber(column.type) ? "number" : "" }, title, edge);
    cell.setAttribute("role", "columnheader");
    const order = isSorted ? (sorted.isDown ? "descending" : "ascending") : "none";
    if (canSort) cell.setAttribute("aria-sort", order);
    return cell;
  }

  #drag(event, index) {
    const edge = event.target;
    const start = edge.parentElement.offsetWidth - event.clientX;
    edge.setPointerCapture(event.pointerId);
    edge.onpointermove = ({ clientX }) => {
      this.#chosen.set(index, Math.max(48, start + clientX));
      this.#layout();
    };
    edge.onlostpointercapture = () => (edge.onpointermove = null);
    event.preventDefault();
  }

  /** The columns fill the table, and get smaller to fit in a narrow one. */
  #layout() {
    const all = this.#columns.map(limits);
    const sum = (part) => all.reduce((total, limit) => total + limit[part], 0);
    const [least, best] = [sum(0), sum(1)];
    const room = this.element.clientWidth - all.length * GAP - 8;
    const part = Math.max(0, (room - least) / Math.max(1, best - least));
    const widths = all.map(([small, good], i) => this.#chosen.get(i)
      ?? Math.floor(room >= best ? (good * room) / best : small + (good - small) * part));
    const total = widths.reduce((sum, width) => sum + width + GAP, 0);
    this.element.style.setProperty("--columns", widths.map((width) => `${width}px`).join(" "));
    this.element.style.setProperty("--width", `${total}px`);
  }

  #resize() {
    if (!this.#source || !this.element.clientHeight) return;
    this.#layout();
    this.body.style.height = `${this.#height}px`;
    const count = Math.min(this.#source.length, Math.ceil(this.#view / ROW) + 1 + 2 * EXTRA);
    while (this.#rows.length > count) this.#rows.pop().element.remove();
    while (this.#rows.length < count) this.#rows.push(this.#newRow());
    for (const row of this.#rows) row.index = -1;
    this.#top = Math.min(this.#top, this.#end);
    this.#align();
  }

  #newRow() {
    const cells = this.#columns.map(({ type, onLink }, i) => {
      const text = make("span");
      if (onLink) {
        text.className = "link";
        text.dataset.column = i;
      }
      const cell = make("div", { className: isNumber(type) ? "number" : "" }, text);
      cell.setAttribute("role", "gridcell");
      return cell;
    });
    const element = make("div", { className: "grid-row waiting" }, ...cells);
    element.setAttribute("role", "row");
    this.body.append(element);
    return { element, texts: cells.map((cell) => cell.firstChild), index: -1, values: null };
  }

  #scrolled() {
    // The event of a scroll can come after the end.
    if (!this.#source) return;
    const at = this.element.scrollTop;
    const move = at - this.#lastScroll;
    this.#lastScroll = at;
    const range = this.#height - this.#view;
    if (!this.#hasScale || at <= 0) {
      this.#top = Math.max(0, at);
    } else if (at >= range - 1) {
      this.#top = this.#end;
    } else if (Math.abs(move) > 2 * this.#view) {
      // A person moved the scroll bar.
      this.#top = (at / range) * this.#end;
    } else {
      this.#top = Math.min(this.#end, Math.max(0, this.#top + move));
    }
    if (this.#hasScale) {
      clearTimeout(this.#timer);
      this.#timer = setTimeout(() => this.#align(), 120);
    }
    this.#ask();
  }

  /** Puts the scroll bar at the correct place for `#top`. */
  #align() {
    const range = this.#height - this.#view;
    const at = this.#hasScale ? (this.#top / this.#end) * range : this.#top;
    if (Math.abs(this.element.scrollTop - at) >= 1) this.element.scrollTop = at;
    this.#lastScroll = this.element.scrollTop;
    this.#ask();
  }

  #ask() {
    if (!this.#source) return;
    this.#frame ||= requestAnimationFrame(() => {
      this.#frame = 0;
      this.#draw();
    });
  }

  #draw() {
    const count = this.#rows.length;
    if (!count) return;
    const { length } = this.#source;
    const first = Math.max(0, Math.min(length - count, Math.floor(this.#top / ROW) - EXTRA));
    const shift = this.#hasScale ? this.element.scrollTop - this.#top : 0;
    this.#source.want(first, first + count - 1);
    for (let index = first; index < first + count; index++) {
      const row = this.#rows[index % count];
      const values = this.#source.get(index);
      row.element.style.transform = `translateY(${index * ROW + shift}px)`;
      if (row.index !== index || row.values !== values) this.#fill(row, index, values);
    }
  }

  #fill(row, index, values) {
    row.index = index;
    row.values = values;
    row.element.id = `row-${index}`;
    row.element.dataset.index = index;
    row.element.setAttribute("aria-rowindex", index + 2);
    row.element.classList.toggle("waiting", !values);
    this.#mark(row);
    row.texts.forEach((text, i) => {
      text.textContent = values ? this.#columns[i].text(values) : "";
      markChoice(text, this.#columns[i], text.textContent);
    });
  }

  #mark(row) {
    row.element.setAttribute("aria-selected", row.index === this.#current);
  }

  #choose(index) {
    this.#current = index;
    this.#rows.forEach((row) => this.#mark(row));
    if (index < 0) this.element.removeAttribute("aria-activedescendant");
    else this.element.setAttribute("aria-activedescendant", `row-${index}`);
  }

  #key(event) {
    if (event.target !== this.element || !this.#source?.length) return;
    const page = Math.max(1, Math.floor(this.#view / ROW) - 1);
    const last = this.#source.length - 1;
    const places = {
      ArrowDown: this.#current + 1, ArrowUp: this.#current - 1, PageDown: this.#current + page,
      PageUp: this.#current - page, Home: 0, End: last,
    };
    if (event.key === "Enter" && this.#current >= 0) {
      const values = this.#source.get(this.#current);
      if (values) this.onOpen(values, this.#current);
    } else if (event.key in places && !event.metaKey && !event.ctrlKey && !event.altKey) {
      this.#choose(Math.min(last, Math.max(0, places[event.key])));
      const start = this.#current * ROW;
      this.#top = Math.min(this.#end, start, Math.max(this.#top, start + ROW - this.#view));
      this.#align();
    } else {
      return;
    }
    event.preventDefault();
  }
}
