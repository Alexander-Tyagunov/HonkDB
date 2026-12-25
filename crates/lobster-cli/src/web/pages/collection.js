// The window that makes a collection. It shows what the server is going to make, and then asks.

import { call } from "./session.js";
import { button, isRefused, make, makeProblem, MAYBE_SAVED, plural, Save, showError } from "./ui.js";

const TYPES = [["string", "Text"], ["int", "Whole number"], ["decimal", "Exact number"], ["float", "Number"],
  ["bool", "Yes or no"], ["date", "Date"], ["timestamp", "Date and time"], ["appointment", "Appointment"], ["json", "JSON"]];

/** Types that need one more text: its label, a start, and the field that it makes. */
const DETAILS = {
  choice: { name: "Choice", label: "Choices, in their order", hint: "draft, sent, paid", make: (text) => ({ type: `choice [${text}]` }) },
  money: { name: "Money", label: "Currency", value: "EUR", make: (text) => ({ type: `money ${text}` }) },
  auto: { name: "Automatic number", label: "Numbers look like", value: "INV-{year}-{0000}", make: (auto) => ({ type: "string", auto }) },
};

const RULES = [["required", "Required", "Each record must have a value"],
  ["unique", "Unique", "Two records cannot have the same value"],
  ["indexed", "Index", "An index makes filters and sorts on this field fast"]];

/** One line of the form. */
class Row {
  constructor(collections, remove) {
    this.name = make("input", { type: "text", required: true, autocomplete: "off", spellcheck: false });
    this.name.setAttribute("aria-label", "Name of the field");
    const options = [...TYPES, ...Object.entries(DETAILS).map(([value, { name }]) => [value, name]),
      ...collections.map((name) => [`link ${name}`, `Link to ${name}`])];
    this.type = make("select", {}, ...options.map(([value, textContent]) => make("option", { value, textContent })));
    this.type.setAttribute("aria-label", "Type of the field");
    this.detail = make("input", { type: "text", autocomplete: "off", spellcheck: false });
    this.label = make("label", { className: "detail", hidden: true }, make("span", {}), this.detail);
    this.type.addEventListener("change", () => this.#showDetail());
    this.rules = RULES.map(([key, text, title]) => ({ key, text, box: make("input", { type: "checkbox" }), title }));
    this.element = make("li", {}, this.name, this.type,
      ...this.rules.map(({ text, title, box }) => make("label", { title }, box, text)),
      button({ name: "close", title: "Remove this field" }, () => remove(this)), this.label);
  }

  #showDetail() {
    const detail = DETAILS[this.type.value];
    this.label.hidden = !detail;
    this.detail.required = Boolean(detail);
    this.detail.value = detail?.value ?? "";
    this.detail.placeholder = detail?.hint ?? "";
    this.label.firstChild.textContent = detail?.label ?? "";
  }

  /** The field for the server. */
  get field() {
    const detail = DETAILS[this.type.value];
    const rules = this.rules.filter(({ box }) => box.checked).map(({ key }) => [key, true]);
    return { name: this.name.value.trim(), ...(detail ? detail.make(this.detail.value.trim()) : { type: this.type.value }),
      ...Object.fromEntries(rules) };
  }

  /** The field in words. */
  get text() {
    const type = this.type.selectedOptions[0].textContent;
    const detail = DETAILS[this.type.value] ? `${type} (${this.detail.value.trim()})` : type;
    return [detail, ...this.rules.filter(({ box }) => box.checked).map(({ text }) => text)].join(", ");
  }
}

/** Says if the page offers a new collection. The server checks each change again. */
export function canMake({ caller }) {
  return caller.role !== "read" && !caller.database_role;
}

/** Asks for a new collection. `done(name)` follows after the server saved it. */
export function askCollection(schema, done) {
  const request = new AbortController();
  const rows = [];
  const name = make("input", { id: "collection-name", type: "text", required: true, autocomplete: "off", spellcheck: false, placeholder: "invoices" });
  const list = make("ul", { className: "fields" });
  const remove = (row) => {
    rows.splice(rows.indexOf(row), 1);
    row.element.remove();
    add.focus();
  };
  const addRow = (text = "") => {
    const row = new Row(schema.collections.map((one) => one.name), remove);
    row.name.value = text;
    rows.push(row);
    list.append(row.element);
    return row;
  };
  const add = button({ name: "plus", text: "Add a field", look: "quiet" }, () => addRow().name.focus());
  addRow("name");

  const problem = makeProblem();
  const next = make("button", { className: "main", id: "collection-check", textContent: "Next" });
  const form = make("form", {}, make("label", { htmlFor: "collection-name", textContent: "Name" }), name,
    make("h3", { textContent: "Fields" }), list, make("div", {}, add),
    make("footer", {}, button({ text: "Cancel", look: "quiet" }, () => dialog.close()), next));
  const summary = make("div", { hidden: true });
  const dialog = make("dialog", { className: "ask form wide" },
    make("h2", { id: "collection-title", textContent: "New collection" }), form, summary, problem);
  dialog.setAttribute("aria-labelledby", "collection-title");
  let sent = null;
  dialog.addEventListener("close", () => {
    sent?.stop();
    request.abort();
    dialog.remove();
  });

  /** Sends the change. The server decides about the names, the types and the rights of the person. */
  const send = (collection, fields, isDry) => call("/api/write",
    { changes: [{ op: "create_collection", collection, fields }], ...(isDry && { dry_run: true }) }, request.signal);

  const showSummary = (collection, fields) => {
    const back = button({ text: "Back", look: "quiet" }, () => {
      showError(problem, null);
      summary.hidden = true;
      form.hidden = false;
      name.focus();
    });
    const save = button({ text: "Create collection", look: "main", id: "collection-save" }, async () => {
      save.disabled = back.disabled = true;
      showError(problem, null);
      try {
        sent?.stop();
        sent = new Save(`The new collection ${collection}`);
        await sent.run(() => send(collection, fields, false));
      } catch (error) {
        if (request.signal.aborted) return;
        back.disabled = false;
        showError(problem, error);
        if (isRefused(error)) save.disabled = false;
        else problem.append(make("span", { textContent: MAYBE_SAVED }));
        return;
      }
      dialog.close();
      done(collection);
    });
    summary.replaceChildren(make("p", {}, "Creates ", make("strong", { textContent: collection }), ` with ${plural(fields.length, "field")}:`),
      make("dl", {}, ...rows.flatMap((row, i) => [make("dt", { textContent: fields[i].name }), make("dd", { textContent: row.text })])),
      make("p", { className: "note", textContent: "Nothing is saved yet. This page cannot delete a collection later." }),
      make("footer", {}, back, save));
    form.hidden = true;
    summary.hidden = false;
    save.focus();
  };

  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    showError(problem, null);
    next.disabled = true;
    const [collection, fields] = [name.value.trim(), rows.map((row) => row.field)];
    try {
      await send(collection, fields, true);
      showSummary(collection, fields);
    } catch (error) {
      if (!request.signal.aborted) showError(problem, error);
    } finally {
      next.disabled = false;
    }
  });
  document.body.append(dialog);
  dialog.showModal();
  name.focus();
}
