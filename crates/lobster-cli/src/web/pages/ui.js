// Small parts that all screens share.

/** The names of the edits that are not saved. An editor adds its edit, and removes it later. */
export const unsaved = new Set();

/**
 * The exports whose file the browser did not get yet: the signal of the window, and `chart` or `records`.
 * The message at the end of a session counts them.
 */
export const openExports = new Map();

/** Asks before an edit gets lost. Returns true when the person can go on. */
export function mayLeave() {
  if (!unsaved.size) return true;
  return new Promise((done) => {
    let isLeaving = false;
    const stay = button({ text: "Stay here", look: "main" }, () => dialog.close());
    const leave = button({ text: "Leave without saving", look: "quiet" }, () => {
      isLeaving = true;
      dialog.close();
    });
    const dialog = make("dialog", { className: "ask", id: "leave" },
      make("h2", { id: "leave-title", textContent: "This is not saved yet" }),
      make("ul", {}, ...[...unsaved].map((name) => make("li", { textContent: name }))),
      make("footer", {}, leave, stay));
    dialog.setAttribute("aria-labelledby", "leave-title");
    dialog.addEventListener("close", () => {
      dialog.remove();
      done(isLeaving);
    });
    document.body.append(dialog);
    dialog.showModal();
    stay.focus();
  });
}

/** Makes an element. A text always stays a text: nothing here reads HTML. */
export function make(name, values = {}, ...children) {
  const element = Object.assign(document.createElement(name), values);
  element.append(...children);
  return element;
}

/** A picture from the list in the page. It says nothing to a screen reader, so a text is next to it. */
export function icon(name) {
  const list = document.querySelector("#icons");
  const picture = document.createElementNS(list.namespaceURI, "svg");
  const use = document.createElementNS(list.namespaceURI, "use");
  use.setAttribute("href", `#icon-${name}`);
  picture.setAttribute("class", "icon");
  picture.setAttribute("aria-hidden", "true");
  picture.append(use);
  return picture;
}

/** A button with a picture. Without `text`, its name is only for the pointer and for a screen reader. */
export function button({ name, text, look = "ghost", title = "", id = "" }, action) {
  const element = make("button", { type: "button", className: look, id });
  if (name) element.append(icon(name));
  if (text) element.append(make("span", { textContent: text }));
  if (title) element.title = title;
  if (!text) element.setAttribute("aria-label", title);
  if (action) element.addEventListener("click", action);
  return element;
}

/** A button with three dots, and the list of the actions that a person needs less often. The browser closes the
 * list after a click outside of it and after Escape. */
export function menu(title, ...actions) {
  const open = button({ name: "more", title });
  const list = make("div", { className: "menu", popover: "auto" }, ...actions);
  open.popoverTargetElement = list;
  list.addEventListener("beforetoggle", ({ newState }) => {
    if (newState !== "open") return;
    const place = open.getBoundingClientRect();
    const isLow = place.top > innerHeight / 2;
    list.style.top = isLow ? "auto" : `${place.bottom + 4}px`;
    list.style.bottom = isLow ? `${innerHeight - place.top + 4}px` : "auto";
    list.style.right = `${Math.max(8, Math.min(innerWidth - place.right, innerWidth - 200))}px`;
  });
  // It closes before the action opens a window, so that the focus stays in the window.
  list.addEventListener("click", () => list.matches(":popover-open") && list.hidePopover(), { capture: true });
  return make("span", {}, open, list);
}

/** Adds separators to the digits: `31500` becomes `31,500`. It never makes a number from the text. */
export function separated(text) {
  const [, sign, whole, rest] = String(text).match(/^(-?)(\d*)(.*)$/s);
  return sign + whole.replace(/\B(?=(\d{3})+$)/g, ",") + rest;
}

export function plural(count, one, many = `${one}s`) {
  return `${separated(count)} ${count === 1 ? one : many}`;
}

/** Keeps the start and the end of a text. It never cuts a character such as an emoji into two halves. */
function cut(text, start, end) {
  const all = [...text];
  return all.length <= start + end + 1 ? text : `${all.slice(0, start).join("")}…${all.slice(-end).join("")}`;
}

/** Shortens an error. A name from a file or a query can be so long that nobody finds the reason after it. */
export const shortened = (text) => cut(String(text).replace(/\S{61,}/g, (word) => cut(word, 40, 10)), 400, 200);

/** Shows an error with its hint, or hides the place when there is none. */
export function showError(place, failure) {
  place.replaceChildren();
  place.hidden = !failure;
  if (!failure) return;
  place.append(make("span", { textContent: shortened(failure.message) }));
  if (failure.hint) place.append(make("span", { className: "hint", textContent: shortened(failure.hint) }));
}

/** Says that the server refused a change. After any other error it can have saved it, so nothing may send it again. */
export const isRefused = ({ status }) => status !== 0 && status < 500;

export const MAYBE_SAVED = "Look at the data before you try again: the change can be saved.";

/** A name in `unsaved` with this text is a change that went out. The server can have saved it. */
export const NO_ANSWER = "its save had no answer yet";
/** The same for an import that stopped after its first step. */
export const HALF_SAVED = "its new collections are saved";

/**
 * One change on its way to the server. The answer never reaches a page whose session ended, so the
 * list of unsaved edits names the change until its result is known, or until its window is gone.
 */
export class Save {
  #label;
  #isRunning = false;
  #isGone = false;

  constructor(name) {
    this.name = name;
    this.#label = `${name} (${NO_ANSWER}, so it can be saved)`;
  }

  /** Runs `send`, and gives its answer or its error. */
  async run(send) {
    unsaved.add(this.#label);
    this.#isRunning = true;
    let isKnown = true;
    try {
      return await send();
    } catch (error) {
      isKnown = isRefused(error);
      throw error;
    } finally {
      this.#isRunning = false;
      if (isKnown || this.#isGone) unsaved.delete(this.#label);
    }
  }

  /** The window of this change is gone. A change that still waits for its answer keeps its name. */
  stop() {
    this.#isGone = true;
    if (!this.#isRunning) unsaved.delete(this.#label);
  }
}

/** A place for an error, which a screen reader reads at once. */
export function makeProblem() {
  const place = make("p", { className: "problem", hidden: true });
  place.setAttribute("role", "alert");
  return place;
}

/**
 * Takes a part of the page apart, for the end of a screen. A hidden page has no new frame, and the
 * browser can then hold a removed element. Without this, the element holds all that was around it.
 */
export function clear(element) {
  for (const part of element.querySelectorAll("*")) part.replaceChildren();
  element.replaceChildren();
}
