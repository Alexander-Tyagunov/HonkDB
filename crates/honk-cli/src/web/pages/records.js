// The records of one collection: a filter, a table, and one open record at the side.

import { Requests } from "./session.js";
import { button, icon, make, mayLeave, menu, plural, showError } from "./ui.js";
import { Grid } from "./grid.js";
import { Rows } from "./rows.js";
import { changesOf } from "./history.js";
import { askExport } from "./export.js";
import { Editor } from "./edit.js";
import { FileField } from "./file.js";
import { canMake } from "./collection.js";
import { askFields, changeable } from "./fields.js";
import { linkedFrom } from "./links.js";
import { askNewFields, canAdd } from "./new-fields.js";
import { askRename, canRename } from "./rename.js";
import { askRules } from "./rules.js";
import { canCompare, compare, fieldsOf } from "./citation.js";
import { columnsOf, idOf, isNumber, linkTarget, markChoice, show } from "./schema.js";

const FILTER = "Shows only the records that match, for example total > 100. It changes nothing in your data.";
const RELOAD = "Loads the records again. While other people save changes, rows can come from different times.";

/** A condition that works for this collection. */
function example(columns) {
  for (const { name, type } of columns.slice(1)) {
    if (isNumber(type)) return `Filter, for example ${name} > 100`;
    if (type === "date") return `Filter, for example ${name} >= today() - 30`;
  }
  return "Filter, for example id > 100";
}

/** The fields to ask for, and the columns that show them. A link also needs the name of its record. */
async function plan(schema, collection, open, requests) {
  const columns = await schema.columns(collection);
  // The next step asks for the fields of other collections.
  requests.check();
  const fields = columns.map(({ name }) => name);
  const stored = schema.fields(collection);
  const shown = await Promise.all(columns.map(async ({ name, type }, i) => {
    const text = (row) => show(row[i], type, schema.zone);
    const target = linkTarget(type);
    if (!target) return { name, type, text, choices: stored.find((field) => field.name === name)?.choices };
    const nameField = await schema.nameField(target).catch(() => null);
    return { name, type, target, nameField, at: i };
  }));
  for (const column of shown) {
    if (!column.target) continue;
    const { target, nameField, at } = column;
    const place = nameField ? fields.push(`${column.name}.${nameField}`) - 1 : -1;
    column.text = (row) => row[at] === null ? "" : row[place] || `${target} ${row[at]}`;
    column.onLink = (row) => row[at] !== null && open(target, row[at]);
  }
  return { columns: shown, select: fields.join(", ") };
}

export class Records {
  #filter = "";
  #sort = null;
  #rows = null;
  #turn = 0;
  #editor = null;
  #requests = new Requests();
  /** The requests of the open record. They end when the person closes it or opens another one. */
  #panel = new Requests();

  /** `go` opens other screens: `go.record(collection, id)` and `go.query(text)`. */
  constructor(schema, collection, go, filter = "") {
    this.#filter = filter;
    this.schema = schema;
    this.collection = collection;
    this.go = go;
    this.grid = new Grid(`Records of ${collection}`);
    this.grid.onOpen = async (row) => {
      if (await mayLeave()) this.open(row[0]);
    };
    this.grid.onSort = (name) => this.#sortBy(name);
    this.input = make("input", { id: "filter", type: "text", spellcheck: false, autocomplete: "off",
      title: FILTER, value: filter });
    this.input.setAttribute("autocapitalize", "off");
    this.count = make("span", { id: "count", className: "note" });
    this.count.setAttribute("role", "status");
    this.error = make("p", { className: "problem", hidden: true });
    this.error.setAttribute("role", "alert");
    this.all = button({ name: "close", title: "Show all" }, () => {
      this.input.value = "";
      this.#apply();
    });
    this.all.hidden = true;
    this.stale = make("p", { className: "stale", hidden: true },
      "Somebody changed the data while you read this list. Its rows can come from different times.",
      button({ name: "reload", text: "Load it again", look: "quiet" }, () => this.load(true)));
    this.stale.setAttribute("role", "status");
    const line = make("form", { className: "filter" },
      make("label", { htmlFor: "filter", className: "said", textContent: "Show where" }),
      make("div", { className: "search" }, make("button", { type: "submit", title: "Filter", ariaLabel: "Filter" }, icon("funnel")), this.input),
      this.count, this.all,
      button({ name: "terminal", title: "Edit as query" }, () => go.query(this.query)),
      button({ name: "export", title: "Export these records as a file" },
        () => askExport(this.query, this.collection)));
    this.actions = this.#makeActions();
    line.addEventListener("submit", (event) => {
      event.preventDefault();
      this.#apply();
    });
    this.panel = make("aside", { className: "panel", hidden: true });
    this.element = make("section", { className: "records" }, line, this.error, this.stale,
      make("div", { className: "split" }, this.grid.element, this.panel));
  }

  /** The buttons at the top of the page: the menu, and the main button for an account that can write. */
  #makeActions() {
    const { schema, collection } = this;
    const more = [button({ text: "Load again", title: RELOAD, id: "reload" }, () => this.load(true))];
    if (!schema.canWrite(collection)) return [menu("More for this collection", ...more)];
    const change = (text, id, ask) => button({ text, id }, async () => {
      if (await mayLeave()) ask(this.schema, collection, () => this.go.changed());
    });
    if (canAdd(schema, collection)) {
      // An open form stays, so there is no question about its texts.
      more.push(button({ text: "Add field", id: "add-field" },
        () => askNewFields(this.schema, collection, () => this.#hasNewFields())));
    }
    if (canRename(schema, collection)) {
      more.push(button({ text: "Rename", id: "rename" }, async () => {
        if (await mayLeave()) askRename(this.schema, collection, (change) => this.#renamed(change), () => this.go.changed());
      }));
    }
    if (canMake(schema)) {
      more.push(change("Rules and indexes", "rules", askRules));
      more.push(this.choices = change("Choices, currency and numbers", "fields", askFields));
    }
    return [menu("More for this collection", ...more), button({ text: "Add a record", look: "main", id: "add" }, async () => {
      if (await mayLeave()) this.#edit(null);
    })];
  }

  /** The list as a query. The filter has its own lines, so it cannot hide the stages after it. */
  get query() {
    let query = this.collection;
    if (this.#filter) query += `\n| where ${this.#filter}\n`;
    if (this.#sort) {
      const { name, isDown } = this.#sort;
      query += `${this.#filter ? "" : " "}| sort ${isDown ? "-" : ""}${name}${name === "id" ? "" : ", id"}`;
    }
    return query;
  }

  /** What a person needs to come back to this screen. The filter can have data, so it is not here. */
  get place() {
    return { screen: "records", collection: this.collection };
  }

  #apply() {
    const [filter, before] = [this.input.value.trim(), this.#filter];
    this.#filter = filter;
    this.load().then((isShown) => {
      // The list still has the rows of the earlier filter.
      if (isShown === false) this.#filter = before;
    });
  }

  #sortBy(name) {
    const before = this.#sort;
    if (before?.name !== name) this.#sort = { name, isDown: false };
    else this.#sort = before.isDown ? null : { name, isDown: true };
    this.load().then((isShown) => {
      if (isShown === false) this.#sort = before;
    });
  }

  /** Reads the list. Returns false after an error, and nothing when a newer list replaced this one. */
  async load(keep = false) {
    if (this.#requests.signal.aborted) return undefined;
    const turn = ++this.#turn;
    // Each change of the structure can add or take the last field that this window can change.
    if (this.choices) this.choices.hidden = !changeable(this.schema, this.collection).length;
    this.element.setAttribute("aria-busy", "true");
    let rows;
    try {
      const open = (collection, id) => this.go.record(collection, id);
      const { columns, select } = await plan(this.schema, this.collection, open, this.#requests);
      if (turn !== this.#turn) return undefined;
      this.input.placeholder = example(columns);
      this.#rows?.stop();
      rows = this.#rows = new Rows(this.query, select);
      rows.onError = (error) => showError(this.error, error);
      this.stale.hidden = true;
      rows.onStale = () => (this.stale.hidden = turn !== this.#turn);
      await rows.start();
      if (turn !== this.#turn) return undefined;
      this.grid.show(columns, rows, { sorted: this.#sort, keep });
      this.all.hidden = !this.#filter;
      this.count.textContent = plural(rows.length, "record");
      showError(this.error, null);
      return true;
    } catch (error) {
      if (turn !== this.#turn) return undefined;
      showError(this.error, error);
      return false;
    } finally {
      if (turn === this.#turn) this.element.removeAttribute("aria-busy");
    }
  }

  /** Shows one record at the side. With a citation, it marks the cited fields and says if they changed. */
  async open(id, citation) {
    const requests = this.#newPanel();
    if (!requests) return;
    this.shown = id;
    const open = (collection, other) => this.go.record(collection, other);
    const close = button({ name: "close", title: "Close" }, async () => {
      // The upload of a file can still wait for its answer.
      if (await mayLeave()) this.close();
    });
    const title = make("h2", { textContent: `${this.collection} ${id}` });
    const canWrite = this.schema.canWrite(this.collection);
    const file = (name, value) => new FileField({ collection: this.collection, id: String(id), field: name }, value,
      canWrite, requests, () => this.#again(id, name)).element;
    const head = make("header", {}, title, close);
    let content;
    let cited = null;
    const files = {};
    try {
      const { columns, select } = await plan(this.schema, this.collection, open, requests);
      const query = `${this.collection} | where id = $id | select ${select}`;
      const answer = await requests.call("/api/query", { query, params: { id: idOf(id) } });
      const [row] = answer.rows;
      const types = columnsOf(answer);
      const stored = this.schema.fields(this.collection).map(({ name }) => name);
      // The server gives and changes only the file of a stored field. A computed one shows its name.
      const isFile = ({ name }, i) => types[i].type === "file" && stored.includes(name);
      columns.forEach((column, i) => {
        if (row && isFile(column, i)) files[column.name] = row[i];
      });
      content = row
        ? make("dl", {}, ...columns.flatMap((column, i) => (isFile(column, i)
          ? [nameOf(column, "file"), make("dd", {}, file(column.name, row[i]))] : field(column, types[i].type, row))))
        : make("p", { textContent: "This record does not exist, or your role does not show it." });
      if (row && citation) {
        const { names } = await fieldsOf(this.schema, citation);
        cited = new Cited(citation, names, this.schema.zone);
        content.querySelectorAll("dt").forEach((name, i) => {
          if (citation.fields && names.includes(columns[i].name)) name.classList.add("is-cited");
        });
      }
    } catch (error) {
      content = make("p", { className: "problem" });
      showError(content, error);
    }
    if (requests.signal.aborted) return;
    if (content.matches("dl") && canWrite) {
      title.after(button({ name: "pencil", title: "Edit", id: "edit" }, () => this.#edit(id, files)));
    }
    this.panel.replaceChildren(head, ...(cited ? [cited.element] : []), content);
    this.panel.hidden = false;
    // The rest can take longer, and the record does not wait for it.
    if (cited) compare(this.schema, citation, requests).then((answer) => cited.tell(answer, canCompare(this.schema)), () => {});
    const links = await linkedFrom(this.schema, this.collection, id, this.go.browse, requests).catch(() => null);
    if (requests.signal.aborted) return;
    if (links) this.panel.append(links);
    const changes = await changesOf(this.collection, id, this.schema, open, async () => {
      await this.go.changed();
      if (this.shown === id) await this.open(id);
    }, requests).catch(() => null);
    if (changes && !requests.signal.aborted) this.panel.append(changes);
  }

  /** Shows the new fields in the list, in an open form for a new record, and in an open record. */
  async #hasNewFields() {
    const { shown } = this;
    await this.go.changed();
    if (this.#requests.signal.aborted) return;
    if (this.#editor) this.#editor.grow(this.schema);
    // With a form on its way, `shown` is no id.
    else if (typeof shown !== "object" && this.shown === shown) await this.open(shown);
  }

  /** Opens the collection again. The filter and the sort can have the old name, so they start empty. */
  #renamed({ field, to }) {
    const { shown } = this;
    // With a form on its way, `shown` is no id.
    this.go.renamed(field ? this.collection : to, typeof shown === "object" ? undefined : shown);
  }

  /** Loads the list and the open record after a change of the file in the field `name`. */
  async #again(id, name) {
    await this.go.changed();
    if (this.shown !== id) return;
    await this.open(id);
    // The button that had the focus is gone.
    if (this.shown === id) this.panel.querySelector(`.file[aria-label="${CSS.escape(name)}"] button`)?.focus();
  }

  /** Ends what the panel shows or waits for. Returns nothing when the whole screen is gone. */
  #newPanel() {
    this.#editor?.stop();
    this.#editor = null;
    this.#panel.stop();
    if (this.#requests.signal.aborted) return null;
    return (this.#panel = new Requests());
  }

  /** Shows the form for a record with these files, or for a new one without an `id`. */
  async #edit(id, files) {
    const requests = this.#newPanel();
    if (!requests) return;
    // Not the id: a late answer for the open record, such as the one of an upload, must not close the form.
    const mark = (this.shown = {});
    const done = async (next, isSaved) => {
      this.#editor = null;
      if (isSaved) await this.go.changed();
      if (this.shown !== mark) return;
      if (next === null) this.close();
      else await this.open(next);
    };
    const title = make("h2", { textContent: id === null ? `New in ${this.collection}` : `${this.collection} ${id}` });
    let content;
    try {
      const editor = await Editor.open(this.schema, this.collection, id, done, requests, files);
      // The person opened another record while this one came.
      if (requests.signal.aborted) return;
      this.#editor = editor;
      content = editor?.element ?? make("p", { textContent: "This record does not exist any more." });
    } catch (error) {
      content = make("p", { className: "problem" });
      showError(content, error);
    }
    if (requests.signal.aborted) return;
    this.panel.replaceChildren(make("header", {}, title), content);
    this.panel.hidden = false;
    this.panel.querySelector(":is(input, select, textarea)")?.focus();
  }

  close() {
    this.#panel.stop();
    this.shown = null;
    this.panel.hidden = true;
    this.grid.element.focus();
  }

  stop() {
    this.#editor?.stop();
    this.#requests.stop();
    this.#panel.stop();
    this.shown = null;
    this.#turn++;
    this.#rows?.stop();
    this.#rows = null;
    this.grid.stop();
  }
}

/** What the panel says about the citation that opened the record. */
class Cited {
  constructor({ at, fields }, names, zone) {
    const what = fields && names.length ? `These fields were cited: ${names.join(", ")}.` : "The record was cited.";
    this.answer = make("p", { textContent: "Comparing with that time" });
    this.answer.setAttribute("role", "status");
    this.element = make("div", { className: "cited" },
      make("p", { textContent: `${what} The answer is from ${show(at, "timestamp", zone)}.` }), this.answer);
  }

  tell(answer, canCompareIt) {
    const unknown = canCompareIt ? "The history does not say if they changed since then."
      : "This account cannot see if they changed since then.";
    this.answer.textContent = { same: "They have the same values now.", changed: "They changed since then." }[answer] ?? unknown;
    if (answer === "changed") this.element.classList.add("is-changed");
  }
}

const nameOf = (column, type) => make("dt", { title: type }, column.name);

/** The name and the value of one field in the panel. */
function field(column, type, row) {
  const text = column.text(row);
  const name = nameOf(column, type);
  if (!text) return [name, make("dd", { className: "note", textContent: "empty" })];
  if (!column.onLink) {
    const value = make("dd", { textContent: text });
    markChoice(value, column, text);
    return [name, value];
  }
  const link = make("button", { type: "button", className: "link", textContent: text });
  link.addEventListener("click", () => column.onLink(row));
  return [name, make("dd", {}, link)];
}
