// The window that changes the choices of a field, gives an exact number a currency, or gives a text field
// automatic numbers.

import { call } from "./session.js";
import { make, plural, showError } from "./ui.js";
import { askInSteps, sameAs } from "./confirm.js";

/** A text field with more values than this is not a list of choices. */
const MOST_VALUES = 20;

/** The fields that this window can change. */
export function changeable(schema, collection) {
  return schema.fields(collection).filter(({ type, auto }) => !auto && ["string", "choice", "decimal"].includes(type));
}

const read = async (query, params, signal) => (await call("/api/query", { query, params }, signal)).rows;

/** Asks for the change. `done()` follows after the server saved it. */
export function askFields(schema, collection, done) {
  const fields = changeable(schema, collection);
  const select = make("select", { id: "field" }, ...fields.map(({ name }) => make("option", { value: name, textContent: name })));
  // Only a text field can become one of two things.
  const kind = make("select", { id: "field-kind" }, make("option", { value: "choices", textContent: "A list of choices" }),
    make("option", { value: "numbers", textContent: "Automatic numbers" }));
  const kindLabel = make("label", { htmlFor: "field-kind", textContent: "Give it" });
  const label = make("label", { htmlFor: "field-text" });
  const place = make("div", {});
  const instead = make("div", {});

  let field;
  let input;
  const isNumbered = () => field.type === "string" && kind.value === "numbers";
  /** The list with the new choice, for each old one that is not there any more. */
  let replace = new Map();

  const names = () => [...new Set(input.value.split("\n").map((line) => line.trim()).filter(Boolean))];

  /** Asks what the records with a removed choice get. */
  const drawInstead = () => {
    const now = names();
    const removed = (field.choices ?? []).filter((name) => !now.includes(name));
    replace = new Map(removed.map((name) => {
      const options = [["", "Select a choice"], ["null", "No value"], ...now.map((one) => [`= ${one}`, one])];
      const list = make("select", { required: true },
        ...options.map(([value, textContent]) => make("option", { value, textContent })));
      list.setAttribute("aria-label", `Records with ${name} get`);
      const before = replace.get(name)?.value;
      if (options.some(([value]) => value === before)) list.value = before;
      return [name, list];
    }));
    instead.replaceChildren(...[...replace].map(([name, list]) => make("label", {}, `Records with "${name}" get `, list)));
  };

  const changes = () => {
    const change = { collection, field: field.name };
    if (field.type === "decimal") return [{ op: "set_currency", ...change, currency: input.value.trim().toUpperCase() }];
    if (isNumbered()) return [{ op: "set_numbers", ...change, auto: input.value.trim() }];
    const given = [...replace].map(([name, { value }]) => [name, value === "null" ? null : value.slice(2)]);
    return [{ op: "set_choices", ...change, choices: names(), ...(given.length && { replace: Object.fromEntries(given) }) }];
  };

  /** What the change does, in words. The server does not list the records that a new list changes. */
  const describe = async ([change]) => {
    const { type, choices: old = [] } = fields.find(({ name }) => name === change.field);
    const lines = [];
    if (change.auto) {
      lines.push(`Each new record gets the next number in ${change.field}, in the form ${change.auto}. The records that are there keep their texts, `
        + "and the numbers go on after the highest one of this form.",
      `Nobody can write or change ${change.field} any more. Every record that has a text there cannot be deleted, also the records that are there now.`,
      `Two records cannot have the same ${change.field}.`,
      "This page cannot stop the numbers later. The owner can do that.");
    } else if (change.currency) {
      lines.push(`${change.field} becomes an amount in ${change.currency}. The numbers stay as they are.`);
    } else {
      lines.push(`${change.field} ${type === "string" ? "accepts only these texts" : "has these choices"}: ${change.choices.join(", ")}.`);
      const added = change.choices.filter((name) => !old.includes(name));
      if (old.length && added.length) lines.push(`New: ${added.join(", ")}.`);
    }
    for (const [name, value] of Object.entries(change.replace ?? {})) {
      const [[count]] = await read(`${collection} | where ${change.field} = $old | agg n = count()`, { old: name }, signal);
      const records = plural(Number(count), "record");
      lines.push(`${records} with "${name}" ${Number(count) === 1 ? "gets" : "get"} ${value === null ? "no value" : `"${value}"`}.`);
    }
    return [make("ul", {}, ...lines.map((textContent) => make("li", { textContent }))),
      make("p", { className: "note", textContent: "Nothing is saved yet." })];
  };

  const { signal, problem } = askInSteps({ id: "field", title: `Choices, currency and numbers in ${collection}`, action: "Save the change",
    parts: [make("label", { htmlFor: "field", textContent: "Field" }), select, kindLabel, kind, label, place, instead],
    changes, describe, check: sameAs(schema, collection, done), done,
    name: ([change]) => `The change of ${change.field} in ${collection}` });

  const draw = async () => {
    const mine = (field = fields.find(({ name }) => name === select.value));
    replace = new Map();
    instead.replaceChildren();
    showError(problem, null);
    kindLabel.hidden = kind.hidden = field.type !== "string";
    if (isNumbered()) {
      label.textContent = "Numbers look like";
      input = make("input", { id: "field-text", type: "text", required: true, autocomplete: "off", spellcheck: false, value: "INV-{year}-{0000}" });
      place.replaceChildren(input);
      return;
    }
    if (field.type === "decimal") {
      label.textContent = "Currency, for example EUR";
      input = make("input", { id: "field-text", type: "text", required: true, maxLength: 3, autocomplete: "off", spellcheck: false });
      place.replaceChildren(input);
      return;
    }
    label.textContent = "Choices, one in each line. A sort uses this order.";
    input = make("textarea", { id: "field-text", rows: 6, required: true, spellcheck: false, autocomplete: "off", value: (field.choices ?? []).join("\n") });
    input.addEventListener("input", drawInstead);
    place.replaceChildren(input);
    if (field.type === "choice") return;
    // The values that a text field has now are a start for its list.
    const query = `${collection} | where ${field.name} != null | group ${field.name} | agg n = count() | sort -n | take ${MOST_VALUES + 1}`;
    const rows = await read(query, {}, signal).catch(() => []);
    if (field === mine && !input.value && rows.length <= MOST_VALUES) input.value = rows.map(([value]) => value).join("\n");
  };
  select.addEventListener("change", draw);
  kind.addEventListener("change", draw);
  draw();
}
