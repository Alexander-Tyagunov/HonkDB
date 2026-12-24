// A plot that a person makes from a collection or from a query. The server has all rules: it says which
// choices there are, checks them, and lays the picture out. This screen sends a choice and paints.

import { hideTip } from "./draw.js";
import { paint } from "./paint.js";
import { call } from "./session.js";
import { askChart } from "./share.js";
import { button, make, makeProblem, showError } from "./ui.js";

/** A new layout reads the data again, so a small change of the window only scales the picture. */
const NEW_LAYOUT = 0.12;
const WAIT = 300;

/** A table of texts. The first column names the row. */
export function tableOf({ columns, rows }) {
  const cell = (kind, scope) => (text) => make(kind, { textContent: text, ...(scope && { scope }) });
  return make("div", { className: "scroll" }, make("table", {},
    make("thead", {}, make("tr", {}, ...columns.map(cell("th", "col")))),
    make("tbody", {}, ...rows.map(([name, ...values]) => (
      make("tr", {}, cell("th", "row")(name), ...values.map(cell("td"))))))));
}

export class PlotScreen {
  #abort = new AbortController();
  /** The choices go to the server one after the other, so that none gets lost. */
  #queue = Promise.resolve();
  #waiting = 0;
  #shown = null;
  #selects = new Map();
  #isTable = false;
  #size = [0, 0];
  #timer = 0;

  /** `of` is `{collection}` or `{query}`, and `settings` come from an earlier visit. */
  constructor(of, go, settings = null) {
    Object.assign(this, { of, go, settings, collection: of.collection });
    this.controls = make("div", { className: "filter controls" });
    this.open = button({ name: "terminal", title: "Open as a query" }, () => {
      hideTip();
      this.go.query(this.#shown.query);
    });
    this.turn = button({ name: "table", title: "Show the numbers" }, () => {
      this.#isTable = !this.#isTable;
      this.#draw();
    });
    this.save = button({ name: "export", title: "Export this chart" }, () => (
      askChart(this.#shown.title, { act: "files", of: this.of, plot: this.settings }, this.#abort.signal)));
    this.title = make("h2", {});
    this.error = makeProblem();
    this.stage = make("div", { className: "plot-stage" });
    this.element = make("section", { className: "analysis plotting" }, this.controls, this.error,
      make("article", {}, make("header", {}, this.title,
        make("div", { className: "tools" }, this.turn, this.save, this.open)), this.stage));
    this.watch = new ResizeObserver(() => this.#resize());
  }

  async load() {
    // The stage has its size now, because it is on the page.
    this.watch.observe(this.stage);
    await this.#ask();
  }

  #measure() {
    const { clientWidth, clientHeight } = this.stage;
    return [Math.max(clientWidth, 240), Math.max(clientHeight, 260)];
  }

  #resize() {
    const next = this.#measure();
    const isNear = next.every((side, i) => Math.abs(side / (this.#size[i] || side) - 1) < NEW_LAYOUT);
    clearTimeout(this.#timer);
    if (!isNear) this.#timer = setTimeout(() => this.#ask(), WAIT);
  }

  /** Asks for the picture, with the choice that the person made now. */
  #ask(change) {
    this.#waiting++;
    this.element.setAttribute("aria-busy", "true");
    this.#queue = this.#queue.then(() => this.#read(change)).finally(() => {
      this.#waiting--;
      if (!this.#waiting) this.element.removeAttribute("aria-busy");
    });
    return this.#queue;
  }

  async #read(change) {
    const { signal } = this.#abort;
    if (signal.aborted) return;
    this.#size = this.#measure();
    const job = { act: "draw", of: this.of, plot: this.settings, change, size: this.#size };
    try {
      const answer = await call("/api/plot", job, signal);
      if (signal.aborted) return;
      this.#shown = answer;
      this.settings = this.#shown.plot;
      showError(this.error, null);
      this.#drawControls(this.#shown.controls);
      this.#draw();
    } catch (error) {
      if (signal.aborted) return;
      showError(this.error, error);
      // The boxes must say what the picture shows.
      if (this.#shown) this.#drawControls(this.#shown.controls);
      else this.#draw();
    }
  }

  /** A box that stays keeps the focus of the keyboard. */
  #drawControls(controls) {
    const names = new Set(controls.map(({ name }) => name));
    for (const [name, { label }] of this.#selects) {
      if (names.has(name)) continue;
      label.remove();
      this.#selects.delete(name);
    }
    controls.forEach(({ name, choices, selected }, i) => {
      let entry = this.#selects.get(name);
      if (!entry) {
        const select = make("select", {});
        select.dataset.control = name;
        select.addEventListener("change", () => this.#ask({ control: name, choice: select.value }));
        entry = { select, label: make("label", {}, make("span", { className: "note", textContent: name }), select) };
        this.#selects.set(name, entry);
      }
      const { select, label } = entry;
      select.replaceChildren(...choices.map((text) => make("option", { value: text, textContent: text })));
      select.selectedIndex = selected ?? -1;
      if (this.controls.children[i] !== label) this.controls.insertBefore(label, this.controls.children[i] ?? null);
    });
  }

  #draw() {
    hideTip();
    const { title, picture, table, refusal } = this.#shown ?? {};
    for (const tool of [this.turn, this.save, this.open]) tool.hidden = !picture;
    this.title.textContent = refusal ? "This plot does not fit the data" : title ?? "";
    this.turn.title = this.#isTable ? "Show the plot" : "Show the numbers";
    this.turn.setAttribute("aria-label", this.turn.title);
    if (refusal) {
      this.stage.replaceChildren(make("p", { textContent: refusal.message }),
        ...(refusal.hint ? [make("p", { className: "note", textContent: refusal.hint })] : []));
    } else if (!picture) {
      this.stage.replaceChildren();
    } else if (!this.#isTable) {
      this.stage.replaceChildren(paint(picture, title));
    } else {
      this.stage.replaceChildren(table.rows.length
        ? make("div", { className: "numbers" }, tableOf(table)) : make("p", { className: "note", textContent: "No data" }));
    }
  }

  /** What a person needs to come back to this screen. */
  get place() {
    return { screen: "plot", of: this.of, settings: this.settings, collection: this.collection };
  }

  stop() {
    clearTimeout(this.#timer);
    this.#abort.abort();
    this.watch.disconnect();
    this.#shown = null;
    this.element.replaceChildren();
    hideTip();
  }
}
