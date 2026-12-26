// The window that adds fields to a collection that exists. It shows what happens to the records that are
// there and who can use the new fields, and then asks.

import { button, make, plural } from "./ui.js";
import { canMake, Row } from "./collection.js";
import { askInSteps, stillThere } from "./confirm.js";
import { checkDefault, readDefault } from "./rules.js";

/** Types whose value the server cannot give to the records that are there. */
const NO_FILL = ["json", "auto"];

/** Says if the page offers new fields. An older database server cannot make them. */
export function canAdd(schema, collection) {
  return canMake(schema) && schema.canWrite(collection) && schema.changes.includes("add_fields");
}

/** A field with its default, and with the value that the existing records get. */
class NewRow extends Row {
  constructor(collections, remove) {
    super(collections, remove);
    const add = (text, placeholder) => {
      const input = make("input", { type: "text", autocomplete: "off", spellcheck: false, placeholder });
      const label = make("label", { className: "detail" }, make("span", { textContent: text }), input);
      this.element.append(label);
      return [input, label];
    };
    [this.start, this.startLabel] = add("Default for new records", "No default");
    [this.fill, this.fillLabel] = add("Value for the existing records", "Empty: they get no value");
    this.startLabel.title = "A text after = is calculated, for example = today()";
    this.type.addEventListener("change", () => this.#showValues());
    this.#showValues();
  }

  #showValues() {
    this.startLabel.hidden = this.type.value === "auto";
    this.fillLabel.hidden = NO_FILL.includes(this.type.value);
  }

  get startText() {
    return this.startLabel.hidden ? "" : this.start.value.trim();
  }

  get fillText() {
    return this.fillLabel.hidden ? "" : this.fill.value.trim();
  }

  get field() {
    const field = super.field;
    checkDefault(this.startText, this.type.value, field.name);
    return { ...field, ...readDefault(this.startText, this.type.value) };
  }

  /** The value for the existing records, or undefined. */
  get filling() {
    const text = this.fillText;
    if (text.startsWith("=")) {
      throw Object.assign(new Error(`The value for the existing records of ${super.field.name} cannot be a calculation.`),
        { hint: "Write one value for all of them. For the day of today, write today() without the = sign." });
    }
    return readDefault(text, this.type.value).default;
  }

  /** The field in words, with its default. */
  get text() {
    return this.startText ? `${super.text}, Default: ${this.startText}` : super.text;
  }
}

/** What happens to the records that are there. `answer` is the part of the dry run for this field. */
function existing({ filled }, fill) {
  if (!fill) return "The existing records get no value.";
  if (Number(filled) === 0) return "There is no record yet that could get a value.";
  return `${plural(Number(filled), "record")} ${Number(filled) === 1 ? "gets" : "get"} the value ${fill}.`;
}

/**
 * Who can use the new fields. An owner sees the names of the roles, and another person only yes or no.
 * A role can use all fields of its collection, so this is the same for each new field.
 */
function access(added) {
  const [readers, writers] = ["visible_to_roles", "writable_by_roles"].map((key) => {
    const all = added.map((one) => one[key]);
    const names = [...new Set(all.filter(Array.isArray).flat())];
    return { names, isSome: names.length > 0 || all.includes(true) };
  });
  const isSome = readers.isSome || writers.isSome;
  if (!isSome) return { isSome, texts: ["No role of the database can read or write this collection."] };
  const say = ({ names, isSome }, action) => {
    if (!isSome) return `No role of the database can ${action} it.`;
    if (names.length) return `These roles can ${action} it: ${names.join(", ")}.`;
    return `At least one role of the database can ${action} it. The owner can see which one.`;
  };
  return { isSome, texts: ["A role that can use this collection can use its new fields at once.",
    say(readers, "read"), say(writers, "write")] };
}

/** Says an error of the server in the words of the form. */
function explain(error, [change]) {
  const say = (message, hint = error.hint) => Object.assign(new Error(message), { status: error.status, code: error.code, hint });
  if (!change) return error;
  // The server adds the place of the change and that nothing was saved. Here is only one change.
  const message = error.message.replace(/^change 1: /, "").replace(/; nothing was saved$/, "");
  if (error.code === "write_too_large" && change.fill) {
    return say("The value for the existing records is too much for one save.",
      "Add the field without this value and without Required. Then give the records their values in parts, for example with an import.");
  }
  for (const { name, type, unique, auto } of change.fields) {
    if (error.code === "name_retired" && message.startsWith(`'${name}' is not free`)) {
      return say(`Another field had the name ${name} before, and programs can still use it.`, "Choose another name.");
    }
    if (error.code === "required" && message.startsWith(`'${name}' is required`)) {
      const canFill = !unique && !auto && type !== "json";
      return say(`${name} is required, but the existing records of ${change.collection} would have no value.`, canFill
        ? "Write a value for the existing records, or take away Required."
        : "Take away Required and add the field. Give each record its value, and then set Required under Rules and indexes.");
    }
    if (message.startsWith(`fill cannot have '${name}': the field is unique`)) {
      return say(`${name} is unique, so the existing records cannot all get the same value.`,
        "Leave the value for the existing records empty, and give each record its own value later.");
    }
    const start = [`fill cannot have '${name}': `, `fill for '${name}': `].find((start) => message.startsWith(start));
    if (start) return say(`The value for the existing records of ${name} does not fit: ${message.slice(start.length)}`);
  }
  if (message.startsWith("a saved rule adds records")) {
    return say("A saved rule of the database adds records without the new field, which is required.",
      "Give the field a default, or take away Required.");
  }
  if (message.startsWith("a saved rule does not work")) {
    return say("A saved rule of the database does not work with the new field.",
      "The owner can see this rule, and must change it first.");
  }
  return error;
}

/** Asks for new fields of a collection. `done()` follows after the server saved them. */
export function askNewFields(schema, collection, done) {
  const rows = [];
  const list = make("ul", { className: "fields" });
  const remove = (row) => {
    rows.splice(rows.indexOf(row), 1);
    row.element.remove();
    add.focus();
  };
  const addRow = () => {
    const row = new NewRow(schema.collections.map((one) => one.name), remove);
    rows.push(row);
    list.append(row.element);
    return row;
  };
  const add = button({ name: "plus", text: "Add another field", look: "quiet" }, () => addRow().name.focus());
  const first = addRow();

  /** The fields in words, from the same moment as the change. */
  let texts = [];
  let hasAgreed = false;

  const describe = ([{ fields }], answer, allow) => {
    const added = answer.added_fields ?? [];
    const { isSome, texts: who } = access(added);
    // Each summary asks again: a yes counts only for what the person saw with it.
    hasAgreed = false;
    const box = make("input", { type: "checkbox", id: "new-fields-roles" });
    box.addEventListener("change", () => {
      hasAgreed = box.checked;
      allow(hasAgreed);
    });
    if (isSome) allow(false);
    const isStrict = (field) => field.required && !field.auto && field.default === undefined && field.default_expression === undefined;
    const strict = fields.filter(isStrict).map(({ name }) => name);
    const warnings = (answer.second_links ?? []).map(({ collection, use }) => (
      `Queries with has(${collection}) stop working. Write ${use} in them.`));
    if (strict.length) {
      warnings.push(`Programs that add records to ${collection} without ${strict.join(" and ")} are going to fail.`);
    }
    const part = (name) => added.find(({ field }) => field === name) ?? {};
    return [
      make("p", {}, "Adds ", make("strong", { textContent: plural(fields.length, "field") }), ` to ${collection}:`),
      make("dl", {}, ...fields.flatMap(({ name }, i) => [make("dt", { textContent: name }),
        make("dd", {}, make("div", { textContent: texts[i].text }),
          make("div", { className: "note", textContent: existing(part(name), texts[i].fill) }))])),
      ...warnings.map((textContent) => make("p", { className: "stale", textContent })),
      make("div", { id: "new-fields-access" }, make("h3", { textContent: "Who can use it" }),
        ...who.map((textContent) => make("p", { textContent })),
        ...(isSome ? [make("label", {}, box, " These roles can read or write this field too")] : [])),
      make("p", { className: "note", textContent: "Nothing is saved yet. This page cannot rename or remove a field later." })];
  };

  askInSteps({ id: "new-fields", title: `Add a field to ${collection}`, action: "Add to the collection",
    parts: [make("p", { className: "note", textContent: "Without a value for the existing records, they stay empty in the new field. A default is only for new records." }),
      list, make("div", {}, add)],
    changes: () => {
      const fields = rows.map(({ field }) => field);
      const fill = rows.map((row, i) => [fields[i].name, row.filling]).filter(([, value]) => value !== undefined);
      texts = rows.map(({ text, fillText }) => ({ text, fill: fillText }));
      return [{ op: "add_fields", collection, fields, ...(fill.length ? { fill: Object.fromEntries(fill) } : {}) }];
    },
    check: stillThere(schema, collection, done), describe, explain, isRepeated: true,
    agreed: (changes) => (hasAgreed ? changes.map((change) => ({ ...change, roles_can_use: true })) : changes),
    name: ([{ fields }]) => `The new ${fields.length === 1 ? "field" : "fields"} ${fields.map(({ name }) => name).join(", ")} in ${collection}`,
    done });
  first.name.focus();
}
