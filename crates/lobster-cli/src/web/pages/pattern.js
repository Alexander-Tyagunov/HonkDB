// The window that explains a pattern, tries it on some values and on all records, and makes a rule of it.
//
// Only the server runs a pattern. The browser has another kind of regular expression, and a slow
// pattern would stop the page.

import { Requests } from "./session.js";
import { button, make, makeProblem, plural, showError } from "./ui.js";
import { askInSteps, sameAs } from "./confirm.js";
import { canMake } from "./collection.js";

/** The time without a key press before the page asks the server. */
const PAUSE = 300;
/** The server takes no more values in one request. */
const MOST_VALUES = 20;

/** Patterns for a start, with values that fit and one that does not. */
const READY = [
  ["Email", "[^ @]+@[^ @]+\\.[^ @]+", "lia@example.com\nlia.example.com"],
  ["Phone", "\\+?[0-9][0-9 ()-]{6,19}", "+49 30 901820\n030-901820\n12"],
  ["Postcode, 5 digits", "[0-9]{5}", "10115\n1011"],
  ["Order number", "[A-Z]{2,4}-[0-9]{4,}", "ORD-00123\nord-123"],
];

/** The place in a JavaScript text for a place in its bytes of UTF-8, as the server counts. */
export function placeOf(text, bytes) {
  const start = new TextEncoder().encode(text).slice(0, bytes);
  return new TextDecoder("utf-8", { ignoreBOM: true }).decode(start).length;
}

/** Marks the part of a text between two places of the server. */
function marked(text, start, end) {
  const [from, to] = [placeOf(text, start), end === undefined ? text.length : placeOf(text, end)];
  return [text.slice(0, from), make("mark", { textContent: text.slice(from, to) }), text.slice(to)];
}

/** A value that does not fit, with a mark where it stops. */
function stopped({ value, stops_at: at, cut }) {
  const isEarly = at === undefined || at === null;
  return [make("code", {}, ...(isEarly ? [value] : marked(value, at)), cut ? "…" : ""),
    make("span", { className: "note", textContent: isEarly ? "ends too early" : "stops at the mark" })];
}

class PatternWindow {
  #requests = new Requests();
  /** The request for the explanation. A newer one replaces it. */
  #live = null;
  /** The request for all records. A change of the pattern stops it. */
  #scan = null;
  #timer = 0;

  constructor(schema, { collection, field, use, done }) {
    Object.assign(this, { schema, use, done });
    this.pattern = make("input", { id: "pattern", type: "text", className: "code", autocomplete: "off", spellcheck: false });
    this.pattern.setAttribute("autocapitalize", "off");
    this.values = make("textarea", { id: "pattern-values", rows: 3, spellcheck: false, autocomplete: "off" });
    this.problem = makeProblem();
    this.shown = make("p", { className: "code pattern", hidden: true });
    this.parts = make("ul", { id: "pattern-parts" });
    this.tried = make("ul", { id: "pattern-tried" });
    this.tried.setAttribute("aria-live", "polite");
    this.result = make("div", { id: "pattern-result" });
    this.result.setAttribute("role", "status");
    this.scanProblem = makeProblem();
    for (const input of [this.pattern, this.values]) input.addEventListener("input", () => this.#wait(input));

    const option = (value) => make("option", { value, textContent: value });
    const withTexts = schema.collections.filter(({ name }) => this.#texts(name).length);
    this.collection = make("select", { id: "pattern-collection", disabled: Boolean(use) }, ...withTexts.map(({ name }) => option(name)));
    this.field = make("select", { id: "pattern-field" });
    const drawFields = () => this.field.replaceChildren(...this.#texts(this.collection.value).map(option));
    if (collection) this.collection.value = collection;
    drawFields();
    if (field) this.field.value = field;
    this.collection.addEventListener("change", () => {
      drawFields();
      this.#clearResult();
    });
    this.field.addEventListener("change", () => this.#clearResult());
    this.test = button({ name: "play", text: "Test all values", look: "quiet", id: "pattern-test" }, () => this.#testAll());

    const ready = READY.map(([name, pattern, values]) => button({ text: name, look: "quiet" }, () => {
      this.pattern.value = pattern;
      this.values.value = values;
      this.#clearResult();
      this.#explain();
    }));
    this.dialog = make("dialog", { className: "ask form wide", id: "pattern-window" },
      make("h2", { id: "pattern-title", textContent: "Test a pattern" }),
      make("p", { className: "note", textContent: "A pattern says what a text looks like. The whole text must fit. Start with one of these, or write your own:" }),
      make("div", { className: "ready" }, ...ready),
      make("div", { className: "rules", tabIndex: -1 },
        make("label", { htmlFor: "pattern", textContent: "Pattern" }), this.pattern, this.problem, this.shown, this.parts,
        make("label", { htmlFor: "pattern-values", textContent: `Values to try, one in each line, at most ${MOST_VALUES}` }), this.values, this.tried,
        make("h3", { textContent: "Your records" }),
        withTexts.length
          ? make("div", { className: "goal" }, make("label", {}, "Collection", this.collection), make("label", {}, "Field", this.field), this.test)
          : make("p", { className: "note", textContent: "You can see no collection with a text field." }),
        this.scanProblem, this.result),
      make("footer", {}, button({ text: "Close", look: "quiet" }, () => this.dialog.close())));
    this.dialog.setAttribute("aria-labelledby", "pattern-title");
    this.dialog.addEventListener("close", () => {
      clearTimeout(this.#timer);
      this.#requests.stop();
      this.dialog.remove();
    });
    this.#clearResult();
    document.body.append(this.dialog);
    this.dialog.showModal();
    this.pattern.focus();
  }

  /** The names of the fields with texts. */
  #texts(collection) {
    return this.schema.fields(collection).filter(({ type }) => type === "string").map(({ name }) => name);
  }

  #wait(input) {
    if (input === this.pattern) this.#clearResult();
    this.#live?.abort();
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => this.#explain(), PAUSE);
  }

  /** The result is about another pattern or another field now. */
  #clearResult() {
    this.#scan?.abort();
    this.result.replaceChildren();
    showError(this.scanProblem, null);
    this.test.disabled = !this.pattern.value;
  }

  /** Asks what the pattern means, and which of the values fit. */
  async #explain() {
    clearTimeout(this.#timer);
    this.#live?.abort();
    const pattern = this.pattern.value;
    if (!pattern) return this.#showParts("", []);
    const lines = this.values.value.split("\n").filter(Boolean);
    const values = lines.slice(0, MOST_VALUES);
    const request = (this.#live = new AbortController());
    try {
      const answer = await this.#requests.call("/api/pattern", { pattern, values }, request.signal);
      this.#showParts(pattern, answer.parts);
      this.#showTried(values, answer.values ?? [], lines.length > values.length);
    } catch (error) {
      if (request.signal.aborted || this.#requests.signal.aborted) return;
      this.#showParts("", []);
      this.#showWrong(this.problem, pattern, error);
    }
  }

  /** The pattern, and each of its parts in words. A part that has the pointer or the focus gets a mark. */
  #showParts(pattern, parts) {
    showError(this.problem, null);
    this.shown.hidden = !parts.length;
    this.shown.replaceChildren(pattern);
    this.tried.replaceChildren();
    this.parts.replaceChildren(...parts.map(({ start, end, level, text }) => {
      const piece = pattern.slice(placeOf(pattern, start), placeOf(pattern, end));
      const line = make("li", { tabIndex: 0 }, make("code", { textContent: piece }), make("span", { textContent: text }));
      line.style.paddingLeft = `${Math.min(level, 8) * 20}px`;
      const mark = () => this.shown.replaceChildren(...marked(pattern, start, end));
      const clear = () => this.shown.replaceChildren(pattern);
      line.addEventListener("pointerenter", mark);
      line.addEventListener("focus", mark);
      line.addEventListener("pointerleave", clear);
      line.addEventListener("blur", clear);
      return line;
    }));
  }

  #showTried(values, answers, hasMore) {
    this.tried.replaceChildren(...values.map((value, i) => {
      const { fits, stops_at } = answers[i] ?? {};
      return fits ? make("li", { className: "fits" }, make("code", { textContent: value }), make("span", { textContent: "fits" }))
        : make("li", {}, ...stopped({ value, stops_at }));
    }));
    if (hasMore) this.tried.append(make("li", { className: "note", textContent: `Only the first ${MOST_VALUES} values are tried.` }));
  }

  /** Shows an error, with the wrong part of the pattern when the server names it. */
  #showWrong(place, pattern, error) {
    showError(place, error);
    if (error.start === undefined || error.end === undefined) return;
    place.append(make("code", {}, ...marked(pattern, error.start, error.end)));
  }

  /** Tries the pattern on the field of all records. It changes nothing. */
  async #testAll() {
    this.#clearResult();
    const [pattern, collection, field] = [this.pattern.value, this.collection.value, this.field.value];
    const request = (this.#scan = new AbortController());
    this.test.disabled = true;
    this.result.textContent = "Testing all values";
    try {
      const { column } = await this.#requests.call("/api/pattern", { pattern, column: { collection, field } }, request.signal);
      this.#showColumn(collection, field, column);
    } catch (error) {
      if (request.signal.aborted || this.#requests.signal.aborted) return;
      this.result.replaceChildren();
      this.#showWrong(this.scanProblem, pattern, error);
    }
    this.test.disabled = false;
  }

  #showColumn(collection, field, column) {
    const [fits, breaks, empty] = [column.fits, column.breaks, column.empty].map(Number);
    const whose = this.schema.caller.database_role ? " Of the records you can see." : "";
    const examples = column.examples.map((example) => make("li", {}, make("span", { textContent: `Record ${example.id}` }), ...stopped(example)));
    this.result.replaceChildren(
      make("p", { textContent: `${plural(fits, "value fits", "values fit")}, ${plural(breaks, "value does not", "values do not")}, ${plural(empty, "record has", "records have")} no value.${whose}` }),
      make("ul", {}, ...examples));
    if (breaks > examples.length) {
      this.result.append(make("p", { className: "note", textContent: `These are the first ${examples.length} that do not fit.` }));
    }
    if (!canMake(this.schema)) return;
    if (breaks) {
      this.result.append(make("p", { className: "note", textContent: "To make a rule of this pattern, correct these records first." }));
      return;
    }
    const { checks } = this.schema.collections.find(({ name }) => name === collection);
    if (checks.some(({ condition }) => condition === column.condition)) {
      this.result.append(make("p", { className: "note", textContent: "This rule is on already." }));
      return;
    }
    this.result.append(
      make("p", { className: "note", textContent: "Everybody who can read the structure of this collection can read the pattern of a rule." }),
      button({ text: this.use ? "Add it to the checks" : "Turn on this rule", look: "main", id: "pattern-rule" }, () => {
        if (this.use) {
          this.dialog.close();
          this.use(column.condition);
        } else {
          this.#turnOn(collection, field, checks, column.condition);
        }
      }));
  }

  /** Asks before the rule starts. The server tries it on all records again, because they can be new. */
  #turnOn(collection, field, checks, condition) {
    const message = make("input", { id: "pattern-message", type: "text", value: `This is not a valid ${field}`, autocomplete: "off" });
    const saved = () => {
      this.dialog.close();
      this.done();
    };
    askInSteps({ id: "turn-on", title: `Rule for ${field} in ${collection}`, action: "Turn on this rule",
      name: () => `The rule for ${field} in ${collection}`,
      parts: [make("p", {}, "Each record must follow ", make("code", { textContent: condition })),
        make("label", { htmlFor: "pattern-message", textContent: "What a person reads after a wrong value" }), message],
      changes: () => {
        const text = message.value.trim();
        return [{ op: "set_checks", collection, checks: [...checks, { condition, ...(text && { message: text }) }] }];
      },
      describe: ([change]) => [
        make("p", { textContent: `Nobody can save a record in ${collection} that breaks this rule, also not an agent or a program.` }),
        make("pre", { textContent: change.checks.at(-1).condition }),
        make("p", { className: "note", textContent: "Nothing is saved yet. You can remove the rule later in Rules and indexes." })],
      check: sameAs(this.schema, collection, this.done), done: saved });
  }
}

/**
 * Opens the window. `collection` and `field` are the first ones to test. With `use(condition)`, a good
 * pattern goes back to the window that asked. Without it, this window saves the rule, and `done()`
 * follows.
 */
export function askPattern(schema, options) {
  return new PatternWindow(schema, options);
}
