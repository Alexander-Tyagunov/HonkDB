// The window for the rules of a collection: required, unique and default values, indexes, checks and
// computed fields. It sends only what the person changed.

import { button, make } from "./ui.js";
import { askInSteps, sameAs } from "./confirm.js";
import { askPattern } from "./pattern.js";

/** The server cannot compare these, or their order can change, so they have no index. */
const NO_INDEX = ["json", "file", "appointment"];

/** The text of a default. As in a spreadsheet, a text after `=` is calculated. */
function defaultText({ default: value, default_expression: expression }) {
  if (expression !== undefined) return `= ${expression}`;
  if (value === undefined) return "";
  return typeof value === "string" ? value : JSON.stringify(value);
}

/** JavaScript rounds a long number in JSON, and the server would save the rounded one. */
export function checkDefault(text, type, name) {
  if (type !== "json" || text.startsWith("=") || !/\d{16}/.test(text)) return;
  throw Object.assign(new Error(`The default of ${name} has a number that a browser cannot send exactly.`),
    { hint: "Use the lobster command for this field." });
}

/** The default for the server, from the text of a person. */
export function readDefault(text, type) {
  if (!text) return {};
  if (text.startsWith("=")) return { default_expression: text.slice(1).trim() };
  if (["bool", "float", "json"].includes(type)) {
    try {
      return { default: JSON.parse(text) };
    } catch {
      // The server says what is wrong with this text.
    }
  }
  return { default: text };
}

const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

/** One stored field: its boxes and its default. `test()` opens the window for a pattern. */
class FieldRow {
  constructor(field, test) {
    this.field = field;
    const box = (key, text, title, isFixed) => {
      const input = make("input", { type: "checkbox", checked: field[key], disabled: isFixed });
      this[key] = input;
      return make("label", { title }, input, text);
    };
    const canHaveIndex = !NO_INDEX.includes(field.type);
    this.text = make("input", { type: "text", value: defaultText(field), placeholder: "No default", autocomplete: "off", spellcheck: false, disabled: Boolean(field.auto) || field.type === "file" });
    this.text.setAttribute("aria-label", `Default of ${field.name}`);
    this.element = make("li", {}, make("strong", { textContent: field.name }),
      box("required", "Required", "Each record must have a value", false),
      // An automatic number is always unique.
      box("unique", "Unique", "Two records cannot have the same value", Boolean(field.auto) || !canHaveIndex),
      box("indexed", "Index", "Makes filters and sorts on this field fast. Nobody can remove an index yet.", field.indexed || !canHaveIndex),
      this.text,
      field.type === "string" ? button({ name: "braces", title: `Test a pattern for ${field.name}` }, test) : make("span", { className: "gap" }));
    this.element.dataset.field = field.name;
  }

  changes(collection) {
    const { field } = this;
    const list = [];
    const text = this.text.value.trim();
    const isSameDefault = text === defaultText(field).trim();
    if (this.required.checked !== field.required || this.unique.checked !== field.unique || !isSameDefault) {
      checkDefault(text, field.type, field.name);
      // The server replaces all rules of the field, so the ones without a change go with them.
      const old = { ...(field.default !== undefined && { default: field.default }),
        ...(field.default_expression !== undefined && { default_expression: field.default_expression }) };
      list.push({ op: "set_rules", collection, field: field.name, required: this.required.checked, unique: this.unique.checked,
        ...(isSameDefault ? old : readDefault(text, field.type)) });
    }
    // A unique field gets its index from its rule.
    if (this.indexed.checked && !field.indexed && !this.unique.checked) {
      list.push({ op: "create_index", collection, field: field.name });
    }
    return list;
  }
}

/** Rows with one or two texts, and buttons to add and to remove them. */
class List {
  #rows = [];

  constructor({ id, title, note, hints, add }, values) {
    this.hints = hints;
    this.list = make("ul", { className: "fields", id });
    this.add = button({ name: "plus", text: add, look: "quiet", id: `add-${id}` }, () => this.addRow([]).focus());
    this.elements = [make("h3", { textContent: title }), make("p", { className: "note", textContent: note }), this.list, make("div", {}, this.add)];
    for (const value of values) this.addRow(value);
  }

  /** Adds a row and returns its first input. */
  addRow(texts) {
    const inputs = this.hints.map(([label, placeholder], i) => {
      const input = make("input", { type: "text", value: texts[i] ?? "", placeholder, autocomplete: "off", spellcheck: false });
      input.setAttribute("aria-label", label);
      return input;
    });
    const row = make("li", {}, ...inputs, button({ name: "close", title: "Remove this line" }, () => {
      this.#rows.splice(this.#rows.indexOf(inputs), 1);
      row.remove();
      this.add.focus();
    }));
    this.#rows.push(inputs);
    this.list.append(row);
    return inputs[0];
  }

  /** The texts of all rows that are not empty. */
  get values() {
    return this.#rows.map((inputs) => inputs.map(({ value }) => value.trim())).filter((texts) => texts.some(Boolean));
  }
}

const CHECKS = { id: "checks", title: "Checks", add: "Add a check",
  note: "Each check must be true for each record. A comparison with an empty field is false, so write total = null or total >= 0 to permit an empty one.",
  hints: [["Condition", "total >= 0"], ["Message", "The total cannot be negative"]] };
const TOGETHER = { id: "together", title: "Unique together", add: "Add a group",
  note: "Two records cannot have the same values in all of these fields.", hints: [["Fields", "customer, month"]] };
const COMPUTED = { id: "computed", title: "Computed fields", add: "Add a computed field",
  note: "Each query computes them from the other fields. Nobody can write them.",
  hints: [["Name", "overdue"], ["Expression", 'status = "sent" and due < today()']] };

/** One change in words. */
function words(change) {
  const { op, field, required, unique } = change;
  if (op === "create_index") return `${field} gets an index.`;
  if (op === "set_rules") {
    const start = change.default_expression === undefined ? change.default : `= ${change.default_expression}`;
    const text = typeof start === "string" ? start : JSON.stringify(start);
    return `${field}: ${required ? "required" : "not required"}, ${unique ? "unique" : "not unique"}, ${start === undefined ? "no default" : `default ${text}`}.`;
  }
  const lists = {
    set_checks: ["Checks", change.checks?.map(({ condition }) => condition)],
    set_unique_together: ["Unique together", change.unique_together?.map((group) => group.join(" and "))],
    set_computed: ["Computed fields", change.computed?.map(({ name, expression }) => `${name} = ${expression}`)],
  };
  const [name, values] = lists[op];
  return values.length ? `${name}: ${values.join("; ")}.` : `${name}: none.`;
}

/** Asks for new rules. `done()` follows after the server saved them. */
export function askRules(schema, collection, done) {
  const old = schema.collections.find(({ name }) => name === collection);
  const test = (field) => askPattern(schema, { collection, field,
    use: (condition) => checks.addRow([condition, `This is not a valid ${field}`]).focus() });
  const fields = old.fields.map((field) => new FieldRow(field, () => test(field.name)));
  const checks =new List(CHECKS, old.checks.map(({ condition, message }) => [condition, message ?? ""]));
  const together = new List(TOGETHER, old.unique_together.map((group) => [group.join(", ")]));
  const computed = new List(COMPUTED, old.computed.map(({ name, expression }) => [name, expression]));

  const changes = () => {
    const list = fields.flatMap((field) => field.changes(collection));
    const oldComputed = old.computed.map(({ name, expression }) => ({ name, expression }));
    // A name without an expression goes to the server, which refuses it, so no text gets lost.
    const newComputed = computed.values.map(([name, expression]) => ({ name, expression }));
    // The new checks can use the new computed fields.
    if (!same(newComputed, oldComputed)) list.push({ op: "set_computed", collection, computed: newComputed });
    const shape = ({ condition, message }) => ({ condition, ...(message && { message }) });
    const newChecks = checks.values.map(([condition, message]) => shape({ condition, message }));
    if (!same(newChecks, old.checks.map(shape))) list.push({ op: "set_checks", collection, checks: newChecks });
    const groups = together.values.map(([names]) => names.split(",").map((name) => name.trim()));
    if (!same(groups, old.unique_together)) list.push({ op: "set_unique_together", collection, unique_together: groups });
    if (!list.length) throw new Error("There is no change yet.");
    return list;
  };

  askInSteps({ id: "rules", title: `Rules for ${collection}`, action: "Save the rules", changes, done,
    check: sameAs(schema, collection, done), name: () => `The rules of ${collection}`,
    parts: [make("p", { className: "note", textContent: "Nobody can save a record that breaks a rule, also not an agent or a program. Everybody who can read this collection can read its rules." }),
      make("div", { className: "rules", tabIndex: 0 },
        make("h3", { textContent: "Fields" }),
        make("p", { className: "note", textContent: "A new record gets the default when it has no value. Start with = to calculate it from the other fields, for example = issued + 14." }),
        make("ul", { className: "fields" }, ...fields.map(({ element }) => element)),
        ...checks.elements, ...together.elements, ...computed.elements)],
    describe: (list) => [make("p", { textContent: "All records follow the new rules. After the save:" }),
      make("ul", {}, ...list.map((change) => make("li", { textContent: words(change) }))),
      make("p", { className: "note", textContent: "Nothing is saved yet. History cannot take back a change of the rules, but you can change them again here." })] });
  fields[0]?.required.focus();
}
