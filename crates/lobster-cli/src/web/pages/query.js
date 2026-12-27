// Ask a query: an editor, the result, and how the database found it.

import { call } from "./session.js";
import { button, make, plural, separated, shortened, showError } from "./ui.js";
import { Grid } from "./grid.js";
import { FixedRows } from "./rows.js";
import { askExport } from "./export.js";
import { columnsOf, isNumber, show } from "./schema.js";
import { Suggestions } from "./suggest.js";
import { askPattern } from "./pattern.js";
import { helpLink } from "./help.js";
import { Values, withValues } from "./values.js";

/** A person cannot read more, and each row needs memory in the tab. */
const MAX_ROWS = 10_000;

/** Signs that nobody can see, or that change the order of a text. A line break and a tab are not here, and
 * U+FE0F neither, because many emoji have it. */
const HIDDEN = /(?![\n\t\u{fe0f}])[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}]/gu;

/** No answer of the tool `query` is longer. The pattern below needs a very long time for a much longer text. */
const LONGEST_CITED = 64 * 1024;

/** The query and the params in the citation of a total. The marks around them are longer than each one in them. */
function citedQuery(text) {
  if (text.length > LONGEST_CITED) return null;
  const [, , query, , params] = text.match(/^Query of [^\n]*:\n(`{3,})lobsterquery\n([\s\S]*?)\n\1(\nwith the params:\n\1json\n([\s\S]*?)\n\1)?\s*$/) ?? [];
  return query === undefined ? null : { query, params };
}

/** Queries that work for this collection. */
function examples(collection, columns) {
  const number = columns.slice(1).find(({ type }) => isNumber(type));
  const text = columns.slice(1).find(({ type }) => type === "string" || type.startsWith("choice"));
  const list = [`${collection} | take 20`];
  if (number) list.push(`${collection} | where ${number.name} > 100 | sort -${number.name} | take 10`);
  if (text) list.push(`${collection} | group ${text.name} | agg n = count() | sort -n | take 10`);
  return list;
}

/** Replaces a part of the text. The server counts the place in bytes of UTF-8. */
function replaced(text, start, end, word) {
  const bytes = new TextEncoder().encode(text);
  const read = (from, to) => new TextDecoder().decode(bytes.slice(from, to));
  return read(0, start) + word + read(end);
}

const NO_PLOT = "A plot uses no values and no other time zone. Write the values in the query, and remove the time zone.";

const visible = (text) => text.replace(HIDDEN, (sign) => `\\u{${sign.codePointAt(0).toString(16)}}`);

export class Query {
  #request = null;
  #isStopped = false;

  /** `go.plot(of)` makes a plot of the result, and `go.changed()` reads the collections again after a new rule. */
  constructor(schema, go) {
    this.schema = schema;
    this.input = make("textarea", { id: "query", rows: 4, spellcheck: false, autocomplete: "off" });
    this.input.setAttribute("aria-label", "Query");
    this.input.setAttribute("autocapitalize", "off");
    this.input.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" || !(event.metaKey || event.ctrlKey)) return;
      event.preventDefault();
      this.run();
    });
    this.input.addEventListener("paste", (event) => {
      const cited = citedQuery(event.clipboardData?.getData("text/plain").replaceAll("\r\n", "\n") ?? "");
      if (!cited) return;
      event.preventDefault();
      this.#paste(cited);
    });
    this.input.addEventListener("input", () => {
      this.#showHidden();
      this.values.look(this.input.value);
    });
    this.hidden = make("p", { className: "stale", id: "hidden-signs", hidden: true });
    this.hidden.setAttribute("role", "status");
    this.values = new Values(schema.zone);
    this.values.input.addEventListener("input", () => this.#showHidden());
    this.suggestions = new Suggestions(this.input, schema.collections);
    this.status = make("span", { id: "query-status", className: "note" });
    this.status.setAttribute("role", "status");
    this.error = make("p", { className: "problem", hidden: true });
    this.error.setAttribute("role", "alert");
    this.examples = make("div", { className: "examples" });
    this.grid = new Grid("Result of the query");
    this.grid.element.hidden = true;
    const run = button({ name: "play", text: "Run query", look: "main", title: "Cmd or Ctrl and Enter" },
      () => this.run());
    const save = button({ name: "export", text: "Export", title: "Writes all rows of this query to a file." }, () => {
      const query = this.input.value.trim();
      const values = this.#readValues();
      if (query && values) askExport(query, query.match(/^[\p{L}\p{N}_]+/u)?.[0] ?? "result", values);
    });
    const plot = button({ name: "pie", text: "Plot", title: "Makes a plot from the result of this query." }, () => {
      const query = this.input.value.trim();
      const values = this.#readValues();
      if (!query || !values) return;
      if (values.params || values.zone) showError(this.error, new Error(NO_PLOT));
      else go.plot({ query });
    });
    const pattern = button({ name: "braces", text: "Test a pattern", id: "test-pattern", title: "Explains a pattern for texts and tries it on your records." },
      () => askPattern(this.schema, { done: () => go.changed() }));
    this.element = make("section", { className: "records" },
      make("p", { className: "note", textContent: "Reads your data and never changes it." }),
      make("div", { className: "editor" }, this.input, this.suggestions.element), this.values.element, this.hidden,
      make("div", { className: "filter" }, run, plot, save, pattern, this.status), this.error, this.examples,
      this.grid.element);
  }

  async load() {
    this.input.focus();
    const [first] = this.schema.collections;
    if (!first) return;
    const list = examples(first.name, await this.schema.columns(first.name).catch(() => []));
    this.examples.replaceChildren(
      make("p", { textContent: "A query in LobsterQuery starts with a collection. Each | sends the rows to the next stage. For example:" }),
      ...list.map((text) => button({ text, look: "quiet code" }, () => this.set(text))),
      make("p", {}, helpLink("query-guide", "Learn LobsterQuery"), " · ", helpLink("query-mistakes", "Mistakes and corrections"),
        " · ", helpLink("query-reference#functions", "All functions")),
    );
  }

  /** Puts a query in the editor and runs it. */
  set(text) {
    // The examples can come after the end of the screen, and a query for this screen comes after them.
    if (this.#isStopped) return;
    this.values.set("");
    return this.#replace(text);
  }

  #replace(text) {
    this.input.value = text;
    this.#showHidden();
    return this.run();
  }

  /** The values and the zone, or null after a message about them. */
  #readValues() {
    showError(this.error, null);
    try {
      return this.values.read();
    } catch (error) {
      showError(this.error, error);
      return null;
    }
  }

  /** Puts the query of a citation in the editor. Only the person runs it. */
  #paste({ query, params }) {
    this.input.value = query;
    this.values.set(params ?? "");
    this.#showHidden();
  }

  /** Shows the texts with the signs that nobody can see, when there are some. */
  #showHidden() {
    const texts = [this.input.value, this.values.input.value].filter((text) => visible(text) !== text);
    this.hidden.hidden = !texts.length;
    this.hidden.textContent = texts.map((text) => `This text has signs that nobody can see. With their codes, it is: ${visible(text)}`).join("\n");
  }

  async run() {
    const query = this.input.value;
    if (!query.trim()) return;
    const values = this.#readValues();
    if (!values) return;
    this.suggestions.close();
    this.#request?.abort();
    const request = (this.#request = new AbortController());
    this.status.textContent = "Running";
    const start = performance.now();
    try {
      const answer = await call("/api/query", withValues({ query, max_rows: MAX_ROWS }, values), request.signal);
      const time = Math.max(1, Math.round(performance.now() - start));
      const { rows, stats } = answer;
      this.status.textContent = this.#summary(rows.length, time, stats);
      const columns = columnsOf(answer).map(({ name, type }, i) => (
        { name, type, text: (row) => show(row[i], type, values.zone || this.schema.zone) }));
      this.examples.hidden = true;
      this.grid.element.hidden = false;
      this.grid.show(columns, new FixedRows(rows));
    } catch (error) {
      if (request.signal.aborted) return;
      this.status.textContent = "";
      this.#showProblem(query, error);
    }
  }

  /** What a person needs to come back to this screen. The text of the query can have data, so it is not here. */
  get place() {
    return { screen: "query" };
  }

  /** A token with a role of the database does not get the plan. */
  #summary(count, time, stats) {
    const rows = stats.truncated ? `The first ${plural(count, "row")}` : plural(count, "row");
    const read = stats.scanned === undefined
      ? "" : ` Read ${plural(stats.scanned, "record")}: ${stats.plan}.`;
    return `${rows} in ${separated(time)} ms.${read}`;
  }

  #showProblem(query, error) {
    showError(this.error, error);
    this.error.append(helpLink("query-mistakes", "Common mistakes"));
    const word = error.hint?.match(/^did you mean '(.+)'\?$/)?.[1];
    if (!word || error.start === undefined || error.end === undefined) return;
    const text = replaced(query, error.start, error.end, word);
    this.error.append(button({ text: `Use ${shortened(word)}`, look: "quiet" }, () => this.#replace(text)));
  }

  stop() {
    this.#isStopped = true;
    this.#request?.abort();
    this.grid.stop();
    this.suggestions.stop();
    // A query can contain a value of a record.
    this.input.value = this.hidden.textContent = "";
    this.values.set("");
  }
}
