// The charts of one collection. The first chart can also be seen in 3D, with the same numbers.

import { analyse, firstMeasure, isCategory, Measure, pathsOf, plain } from "./analysis.js";
import { draw, hideTip, numbersOf } from "./draw.js";
import { isNumber } from "./schema.js";
import { Stage } from "./stage.js";
import { button, make, showError } from "./ui.js";

export const IN_3D = "The same numbers as the flat chart, seen from the side.";

/** The numbers as a table. It is made when a person opens it. */
function numbers(chart) {
  const box = make("details", { className: "numbers" }, make("summary", { textContent: "Show the numbers" }));
  box.addEventListener("toggle", () => {
    if (!box.open || box.children.length > 1) return;
    const { head, rows } = numbersOf(chart);
    const cell = (kind, scope) => (text) => make(kind, { textContent: text, ...(scope && { scope }) });
    box.append(make("div", { className: "scroll" }, make("table", {},
      make("thead", {}, make("tr", {}, ...head.map(cell("th", "col")))),
      make("tbody", {}, ...rows.map(([name, ...values]) => (
        make("tr", {}, cell("th", "row")(name), ...values.map(cell("td")))))))));
  }, { once: false });
  return box;
}

export class Charts {
  #abort = new AbortController();
  #stage = null;
  #is3d = false;

  /** `go.browse(collection, filter)` opens records, and `go.query(text)` a query. */
  constructor(schema, collection, go) {
    Object.assign(this, { schema, collection, go, measure: null, split: "" });
    this.choice = make("select", { id: "measure" });
    this.choice.addEventListener("change", () => {
      this.measure = new Measure(this.choice.value || null);
      this.#read();
    });
    this.parts = make("select", { id: "split" });
    this.parts.addEventListener("change", () => {
      this.split = this.parts.value;
      this.#read();
    });
    this.error = make("p", { className: "problem", hidden: true });
    this.error.setAttribute("role", "alert");
    this.facts = make("dl", { className: "facts" });
    this.main = make("div", { className: "first" });
    this.rest = make("div", { className: "charts" });
    this.element = make("section", { className: "analysis" },
      make("div", { className: "filter" }, make("label", { htmlFor: "measure", className: "note", textContent: "Measure" }), this.choice,
        make("label", { htmlFor: "split", className: "note", textContent: "Split by" }), this.parts),
      this.error, this.facts, this.main, this.rest);
  }

  async load() {
    try {
      const columns = await this.schema.columns(this.collection);
      this.measure ??= firstMeasure(columns);
      const fields = columns.filter(({ name, type }) => name !== "id" && isNumber(type));
      this.choice.replaceChildren(...[new Measure(), ...fields.map(({ name }) => new Measure(name))].map(({ field, name }) => (
        make("option", { value: field ?? "", textContent: name, selected: field === this.measure.field }))));
      const paths = await pathsOf(this.schema, this.collection, isCategory);
      this.parts.replaceChildren(make("option", { value: "", textContent: "the best field" }),
        ...paths.map((path) => make("option", { value: path, textContent: plain(path), selected: path === this.split })));
    } catch (error) {
      showError(this.error, error);
      return;
    }
    await this.#read();
  }

  async #read() {
    this.#abort.abort();
    const { signal } = (this.#abort = new AbortController());
    this.element.setAttribute("aria-busy", "true");
    showError(this.error, null);
    const { main, rest, reader } = analyse(this.schema, this.collection, this.measure, this.split, signal);
    try {
      const table = await main;
      if (signal.aborted) return;
      this.#showMain(table);
      const { facts, charts } = await rest;
      if (signal.aborted) return;
      this.facts.replaceChildren(...facts.map(({ name, value, note }) => make("div", {},
        make("dt", { textContent: name }), make("dd", { className: "fact", textContent: value }),
        make("dd", { className: "note", textContent: note }))));
      const wide = charts.filter(({ kind }) => kind === "time");
      this.rest.replaceChildren(...[...wide, ...charts.filter((chart) => !wide.includes(chart))].map((chart) => (
        this.#frame(chart, draw(chart, (filter) => this.#browse(filter)), chart.kind === "time" ? "wide" : ""))));
      if (!table && !charts.length && !reader.failure) this.rest.replaceChildren(this.#empty());
      // The charts that work stay, and the person must know that some are missing.
      if (reader.failure) showError(this.error, reader.failure);
    } catch (error) {
      if (!signal.aborted) showError(this.error, error);
    } finally {
      if (!signal.aborted) this.element.removeAttribute("aria-busy");
    }
  }

  #browse(filter) {
    hideTip();
    this.go.browse(this.collection, filter);
  }

  #empty() {
    return make("div", { className: "empty wide" }, make("img", { src: "/mascot.svg", alt: "", width: 200, height: 200 }),
      make("h2", { textContent: "Nothing to chart yet" }),
      make("p", { textContent: "Charts need a field with dates, numbers, links or categories." }));
  }

  /** The answer, what it is about, the way to its query, and the picture. */
  #frame(chart, picture, look = "", ...tools) {
    const open = button({ name: "terminal", title: "Open as a query" }, () => {
      hideTip();
      this.go.query(chart.query);
    });
    return make("article", { className: look }, make("header", {},
      make("div", {}, make("h2", { textContent: chart.title }), make("p", { className: "note", textContent: chart.what })),
      make("div", { className: "tools" }, ...tools, open)), picture, numbers(chart));
  }

  #showMain(table) {
    // The stage stays for other numbers, because the person can be turning it now.
    const stage = table && this.#stage?.works ? this.#stage : null;
    if (!stage) this.#stage?.stop();
    this.#stage = stage;
    if (!table) {
      this.main.replaceChildren(...(this.split ? [make("p", { className: "note",
        textContent: `This chart cannot split by ${plain(this.split)}. It needs 2 to 12 different values, and a date or a number.` })] : []));
      return;
    }
    const place = stage?.element.parentElement ?? make("div", {});
    const browse = (filter) => this.#browse(filter);
    const show = (is3d) => {
      this.#is3d = is3d;
      hideTip();
      this.#stage?.stop();
      this.#stage = is3d ? new Stage(table, browse) : null;
      if (is3d && !this.#stage.works) {
        this.#stage = null;
        place.replaceChildren(make("p", { className: "note",
          textContent: "This browser cannot draw in 3D. The flat chart has the same numbers." }), draw(table, browse));
      } else {
        place.replaceChildren(this.#stage?.element ?? draw(table, browse));
      }
      press();
    };
    const flat = button({ name: "bars", text: "Flat" }, () => this.#is3d && show(false));
    const deep = button({ name: "cube", text: "3D", title: IN_3D }, () => this.#is3d || show(true));
    const press = () => {
      flat.setAttribute("aria-pressed", String(!this.#is3d));
      deep.setAttribute("aria-pressed", String(this.#is3d));
    };
    const choice = make("div", { className: "tabs" }, flat, deep);
    choice.setAttribute("role", "group");
    choice.setAttribute("aria-label", "How to show this chart");
    if (stage) {
      hideTip();
      stage.show(table);
      press();
      const [header, , list] = this.#frame(table, make("div", {}), "wide", choice).children;
      const [oldHeader, , oldList] = place.parentElement.children;
      list.open = oldList.open;
      oldHeader.replaceWith(header);
      oldList.replaceWith(list);
      return;
    }
    this.main.replaceChildren(this.#frame(table, place, "wide", choice));
    // The choice stays when the person selects another measure.
    show(this.#is3d);
  }

  /** What a person needs to come back to this screen. */
  get place() {
    return { screen: "charts", collection: this.collection };
  }

  stop() {
    this.#abort.abort();
    this.#stage?.stop();
    hideTip();
  }
}
