// Suggestions for the word at the cursor of the query editor.

import { make } from "./ui.js";
import { linkTarget } from "./schema.js";

const STAGES = ["where", "select", "sort", "group", "agg", "take", "skip"];
const WORDS = ["and", "or", "not", "in", "contains", "starts_with", "matches", "null", "today()", "now()", "count()",
  "sum(", "avg(","min(", "max(", "month(", "week(", "quarter(", "year(", "add_months(", "workdays(", "lower(", "round(",
  "upper(", "weekday(", "date(", "has("];
/** What can come directly after the collection. */
const EARLIER = ["as of today()", 'as of "', "as of change "];
const MOST = 9;
const HINT = "Press Tab to autofill";

/** The last word of a text. A path such as `customer.name` is one word. */
const lastWord = (text) => text.match(/[\p{L}\p{N}_.]*$/u)[0];

function isInQuotes(text) {
  let open = null;
  for (const sign of text) {
    if (open === null && (sign === '"' || sign === "'")) open = sign;
    else if (sign === open) open = null;
  }
  return open !== null;
}

/** Words that can replace the last word of `text`. The schema has only what this person can see. */
export function suggest(text, collections) {
  const word = lastWord(text);
  const before = text.slice(0, text.length - word.length).trimEnd();
  if (isInQuotes(before)) return [];
  const find = (name) => collections.find((one) => one.name === name);
  let all;
  if (!before) {
    all = collections.map(({ name }) => name);
  } else if (before.endsWith("|")) {
    all = STAGES;
  } else if (!before.includes("|")) {
    all = EARLIER;
  } else {
    // The first part can have a time: `orders as of today() - 7`.
    const path = word.split(".").slice(0, -1);
    const start = find(before.trimStart().split(/[|\s]/)[0]);
    const at = path.reduce((from, step) => {
      const type = from?.fields.find(({ name }) => name === step)?.type;
      return type && linkTarget(type) ? find(linkTarget(type)) : undefined;
    }, start);
    if (!at) return [];
    const fields = [...at.fields, ...(path.length ? [] : at.computed), { name: "id" }];
    all = fields.map(({ name }) => [...path, name].join("."));
    if (!path.length && word) all.push(...WORDS);
  }
  const wanted = word.toLowerCase();
  return all.filter((one) => one.length > word.length && one.toLowerCase().startsWith(wanted)).slice(0, MOST);
}

/**
 * The list under an editor. The arrow keys select, Enter or a click takes the word, and Escape closes
 * the list. Nothing is selected at first, so Enter still starts a new line. Tab takes the word that has
 * the hint. Without a hint, Tab moves the focus, so a person with only a keyboard can leave the editor.
 */
export class Suggestions {
  #words = [];
  #at = -1;
  /** The word that Tab takes. */
  #next;

  constructor(input, collections) {
    this.input = input;
    this.collections = collections;
    this.element = make("ul", { id: "suggestions", className: "suggestions", hidden: true });
    // The editor tells a screen reader the same, together with the word.
    this.hint = make("span", { className: "note", textContent: HINT });
    this.hint.setAttribute("aria-hidden", "true");
    this.element.setAttribute("role", "listbox");
    this.element.setAttribute("aria-label", "Suggestions");
    input.setAttribute("aria-autocomplete", "list");
    input.setAttribute("aria-controls", "suggestions");
    input.addEventListener("input", () => this.#open());
    input.addEventListener("click", () => this.close());
    input.addEventListener("blur", () => this.close());
    input.addEventListener("keydown", (event) => this.#key(event));
    // The editor keeps the focus, so its list does not close before the click.
    this.element.addEventListener("mousedown", (event) => event.preventDefault());
  }

  close() {
    this.element.hidden = true;
    this.#at = -1;
    this.#offer(-1);
    this.input.removeAttribute("aria-activedescendant");
  }

  /** The screen is gone. The browser can keep it in memory for some time, so the names go now. */
  stop() {
    this.close();
    this.#words = [];
    this.collections = [];
    this.element.replaceChildren();
  }

  /** Shows the hint at an entry of the list, or at none. */
  #offer(i) {
    this.#next = this.#words[i];
    if (this.#next === undefined) {
      this.hint.remove();
      this.input.removeAttribute("aria-description");
    } else {
      this.element.children[i].append(this.hint);
      this.input.setAttribute("aria-description", `${HINT} ${this.#next}`);
    }
  }

  #open() {
    const { value, selectionStart: at } = this.input;
    this.#words = suggest(value.slice(0, at), this.collections);
    this.close();
    this.element.hidden = !this.#words.length;
    this.element.replaceChildren(...this.#words.map((word, i) => {
      const entry = make("li", { id: `suggestion-${i}`, textContent: word });
      entry.setAttribute("role", "option");
      entry.addEventListener("click", () => this.#take(word));
      return entry;
    }));
    // Before the first letter each word is only a guess. In the middle of a word, the rest of it would stay.
    const isAtEnd = lastWord(value.slice(0, at)) && !/^[\p{L}\p{N}_.]/u.test(value.slice(at));
    if (isAtEnd) this.#offer(0);
  }

  #key(event) {
    if (this.element.hidden || event.isComposing || event.metaKey || event.ctrlKey || event.altKey) return;
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    if (step) this.#select(step);
    else if (event.key === "Escape") this.close();
    else if (event.key === "Enter" && this.#at >= 0) this.#take(this.#words[this.#at]);
    else if (event.key === "Tab" && !event.shiftKey && this.#next !== undefined) this.#take(this.#next);
    else {
      // The list is for the earlier place of the cursor.
      if (["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) this.close();
      return;
    }
    event.preventDefault();
  }

  #select(step) {
    const count = this.#words.length;
    this.#at = this.#at < 0 && step < 0 ? count - 1 : (this.#at + step + count) % count;
    [...this.element.children].forEach((entry, i) => entry.setAttribute("aria-selected", String(i === this.#at)));
    this.input.setAttribute("aria-activedescendant", `suggestion-${this.#at}`);
    this.#offer(this.#at);
  }

  #take(word) {
    const at = this.input.selectionStart;
    const start = at - lastWord(this.input.value.slice(0, at)).length;
    this.input.setRangeText(word, start, at, "end");
    this.close();
    this.input.focus();
  }
}
