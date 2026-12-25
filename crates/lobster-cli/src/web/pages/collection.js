// The window that makes a collection. It shows what the server is going to make, and then asks.

import { button, make, plural } from "./ui.js";
import { askInSteps } from "./confirm.js";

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
export class Row {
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

/** Says if the page offers changes of the structure. The server checks each change again. */
export function canMake({ caller }) {
  return caller.role !== "read" && !caller.database_role;
}

/** Asks for a new collection. `done(name)` follows after the server saved it. */
export function askCollection(schema, done) {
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

  /** The fields in words, from the same moment as the change. */
  let texts = [];
  askInSteps({ id: "collection", title: "New collection", action: "Create collection",
    parts: [make("label", { htmlFor: "collection-name", textContent: "Name" }), name,
      make("h3", { textContent: "Fields" }), list, make("div", {}, add)],
    changes: () => {
      texts = rows.map(({ text }) => text);
      return [{ op: "create_collection", collection: name.value.trim(), fields: rows.map(({ field }) => field) }];
    },
    describe: ([{ collection, fields }]) => [
      make("p", {}, "Creates ", make("strong", { textContent: collection }), ` with ${plural(fields.length, "field")}:`),
      make("dl", {}, ...fields.flatMap((field, i) => [make("dt", { textContent: field.name }), make("dd", { textContent: texts[i] })])),
      make("p", { className: "note", textContent: "Nothing is saved yet. This page cannot delete a collection later." })],
    name: ([{ collection }]) => `The new collection ${collection}`,
    done: ([{ collection }]) => done(collection) });
  name.focus();
}
