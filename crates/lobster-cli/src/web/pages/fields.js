// The window that changes the choices of a field, or gives an exact number a currency.

import { call } from "./session.js";
import { button, isRefused, make, makeProblem, MAYBE_SAVED, plural, Save, showError } from "./ui.js";

/** A text field with more values than this is not a list of choices. */
const MOST_VALUES = 20;

/** The fields that this window can change. */
export function changeable(schema, collection) {
  return schema.fields(collection).filter(({ type, auto }) => !auto && ["string", "choice", "decimal"].includes(type));
}

const read = async (query, params, signal) => (await call("/api/query", { query, params }, signal)).rows;

/** Asks for the change. `done()` follows after the server saved it. */
export function askFields(schema, collection, done) {
  const request = new AbortController();
  const { signal } = request;
  const fields = changeable(schema, collection);
  const select = make("select", { id: "field" }, ...fields.map(({ name }) => make("option", { value: name, textContent: name })));
  const label = make("label", { htmlFor: "field-text" });
  const place = make("div", {});
  const instead = make("div", {});
  const problem = makeProblem();
  const next = make("button", { className: "main", id: "field-check", textContent: "Next" });
  const form = make("form", {}, make("label", { htmlFor: "field", textContent: "Field" }), select, label, place, instead,
    make("footer", {}, button({ text: "Cancel", look: "quiet" }, () => dialog.close()), next));
  const summary = make("div", { hidden: true });
  const dialog = make("dialog", { className: "ask form wide" },
    make("h2", { id: "field-title", textContent: `Choices and currency in ${collection}` }), form, summary, problem);
  dialog.setAttribute("aria-labelledby", "field-title");
  let sent = null;
  dialog.addEventListener("close", () => {
    sent?.stop();
    request.abort();
    dialog.remove();
  });

  let field;
  let input;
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

  const draw = async () => {
    const mine = (field = fields.find(({ name }) => name === select.value));
    replace = new Map();
    instead.replaceChildren();
    showError(problem, null);
    if (field.type === "decimal") {
      label.textContent = "Currency, for example EUR";
      input = make("input", { id: "field-text", type: "text", required: true, maxLength: 3, autocomplete: "off", spellcheck: false });
      place.replaceChildren(input);
      return;
    }
    label.textContent = "Choices, one in each line. A sort uses this order.";
    input = make("textarea", { id: "field-text", rows: 6, required: true, spellcheck: false, value: (field.choices ?? []).join("\n") });
    input.addEventListener("input", drawInstead);
    place.replaceChildren(input);
    if (field.type === "choice") return;
    // The values that a text field has now are a start for its list.
    const query = `${collection} | where ${field.name} != null | group ${field.name} | agg n = count() | sort -n | take ${MOST_VALUES + 1}`;
    const rows = await read(query, {}, signal).catch(() => []);
    if (field === mine && !input.value && rows.length <= MOST_VALUES) input.value = rows.map(([value]) => value).join("\n");
  };
  select.addEventListener("change", draw);

  const changeOf = () => {
    const change = { collection, field: field.name };
    if (field.type === "decimal") return { op: "set_currency", ...change, currency: input.value.trim().toUpperCase() };
    const given = [...replace].map(([name, { value }]) => [name, value === "null" ? null : value.slice(2)]);
    return { op: "set_choices", ...change, choices: names(), ...(given.length && { replace: Object.fromEntries(given) }) };
  };

  /** What the change does, in words. The server does not list the records that a new list changes. */
  const describe = async (change) => {
    if (change.currency) return [`${field.name} becomes an amount in ${change.currency}. The numbers stay as they are.`];
    const old = field.choices ?? [];
    const lines = field.type === "string" ? [`${field.name} accepts only these texts: ${change.choices.join(", ")}.`]
      : [`${field.name} has these choices: ${change.choices.join(", ")}.`];
    const added = change.choices.filter((name) => !old.includes(name));
    if (old.length && added.length) lines.push(`New: ${added.join(", ")}.`);
    for (const [name, value] of Object.entries(change.replace ?? {})) {
      const [[count]] = await read(`${collection} | where ${field.name} = $old | agg n = count()`, { old: name }, signal);
      const records = plural(Number(count), "record");
      lines.push(`${records} with "${name}" ${Number(count) === 1 ? "gets" : "get"} ${value === null ? "no value" : `"${value}"`}.`);
    }
    return lines;
  };

  const showSummary = (change, lines) => {
    const back = button({ text: "Back", look: "quiet" }, () => {
      showError(problem, null);
      summary.hidden = true;
      form.hidden = false;
      input.focus();
    });
    const save = button({ text: "Save the change", look: "main", id: "field-save" }, async () => {
      save.disabled = back.disabled = true;
      showError(problem, null);
      try {
        sent?.stop();
        sent = new Save(`The change of ${field.name} in ${collection}`);
        await sent.run(() => call("/api/write", { changes: [change] }, signal));
      } catch (error) {
        if (signal.aborted) return;
        back.disabled = false;
        showError(problem, error);
        if (isRefused(error)) save.disabled = false;
        else problem.append(make("span", { textContent: MAYBE_SAVED }));
        return;
      }
      dialog.close();
      done();
    });
    summary.replaceChildren(make("ul", {}, ...lines.map((textContent) => make("li", { textContent }))),
      make("p", { className: "note", textContent: "Nothing is saved yet." }), make("footer", {}, back, save));
    form.hidden = true;
    summary.hidden = false;
    save.focus();
  };

  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    showError(problem, null);
    next.disabled = true;
    const change = changeOf();
    try {
      await call("/api/write", { changes: [change], dry_run: true }, signal);
      showSummary(change, await describe(change));
    } catch (error) {
      if (!signal.aborted) showError(problem, error);
    } finally {
      next.disabled = false;
    }
  });
  document.body.append(dialog);
  dialog.showModal();
  draw();
}
