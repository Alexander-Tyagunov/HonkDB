// The live views of the database: each chart that other people can open without an account, with its link and its
// state. A person who can publish also changes, stops and removes them here.

import { call, Requests } from "./session.js";
import { show } from "./schema.js";
import { button, clear, make, makeProblem, menu, plural, Save, showError } from "./ui.js";
import { copyLine, EVERY, viewForm, whyNot } from "./view.js";

const STATES = {
  shown: "Live", waiting: "Waiting for its first numbers", failed: "Readers see no numbers", stopped: "Stopped", over: "Over",
};
/** The page looks again after a change, until the first numbers are there. */
const WAIT = 1500;
const MOST_LOOKS = 20;

/** The code for a page of a website. The browser permits only a new load of the page itself. */
function embedding(link, title) {
  const frame = make("iframe", { src: link, title, width: "100%", height: "680" });
  frame.setAttribute("sandbox", "allow-scripts");
  return frame.outerHTML;
}

/** A window that ends with the screen. `parts(close)` gives its content. */
function openWindow(title, life, parts) {
  const end = new AbortController();
  const signal = AbortSignal.any([life, end.signal]);
  const dialog = make("dialog", { className: "ask form share" });
  const close = () => dialog.close();
  dialog.append(make("h2", { id: "view-title", textContent: title }), ...parts(signal, close));
  dialog.setAttribute("aria-labelledby", "view-title");
  dialog.addEventListener("close", () => end.abort());
  signal.addEventListener("abort", () => dialog.remove(), { once: true });
  document.body.append(dialog);
  dialog.showModal();
}

export class LiveViews {
  #requests = new Requests();
  #timer = 0;

  constructor(schema, go) {
    this.schema = schema;
    this.go = go;
    this.actions = [button({ name: "reload", title: "Look again" }, () => this.load())];
    this.error = makeProblem();
    this.about = make("div", { className: "about" });
    this.list = make("ul", { className: "changes views" });
    this.element = make("section", { className: "history" }, this.error, this.about, this.list);
  }

  /** `looks` is the number of looks that already waited for the first numbers. */
  async load(looks = 0) {
    clearTimeout(this.#timer);
    try {
      const listing = await this.#requests.call("/api/views");
      this.#requests.check();
      showError(this.error, null);
      this.#draw(listing);
      const isWaiting = listing.views.some(({ state }) => state === "waiting");
      if (isWaiting && looks < MOST_LOOKS) this.#timer = setTimeout(() => this.load(looks + 1), WAIT);
    } catch (error) {
      if (!this.#requests.signal.aborted) showError(this.error, error);
    }
  }

  #draw(listing) {
    const { address, command, views } = listing;
    const reason = whyNot(listing);
    const line = (textContent) => make("p", { className: "note", textContent });
    this.about.replaceChildren(
      line("Charts that other people can open with a link, without an account. They never reach the database, and your network decides who can open them."),
      ...(reason ? [line(reason)] : []),
      ...(command ? [line("The links work on this computer while this command runs in a terminal"), copyLine(command, "Copy the command")] : []),
      ...(listing.is_on && !address
        ? [line("The database server does not know the address of the links. Its owner can tell it with the option --views-address.")] : []));
    this.list.replaceChildren(...views.map((view) => this.#entry(view, listing)));
    if (listing.is_on && !views.length) {
      this.list.append(make("li", {}, make("p", { textContent: "There are no live views yet." }),
        line("Open a collection, make a chart under Plot, and select Export this chart and then Live view.")));
    }
  }

  #entry(view, { address, can_publish: canPublish }) {
    const { id, draft, state, made, message, by, last_day: lastDay, new_names: newNames } = view;
    const isOn = !["stopped", "over"].includes(state);
    const link = address && isOn ? `${address}/${id}` : null;
    const label = make("span", { className: "state", textContent: STATES[state] });
    label.dataset.state = state;
    const facts = [
      EVERY.find(([minutes]) => minutes === draft.refresh_minutes)?.[1],
      made && `numbers from ${show(made, "timestamp", this.schema.zone).slice(0, 16)}`,
      isOn && (lastDay ? `until ${lastDay}` : "without an end"),
      by && `published by ${by}`,
      draft.website && `shown in ${draft.website}`,
      draft.is_exact && "with the digits of the chart",
    ].filter(Boolean).join(" · ");
    const open = button({ name: "bars", text: "Open the chart", title: "Shows this chart with your rights." },
      () => this.go.plot({ collection: draft.collection }, draft.plot));
    open.hidden = !this.schema.has(draft.collection);
    const tools = make("div", { className: "tools" }, open);
    if (canPublish) {
      tools.append(button({ name: "pencil", text: isOn ? "Change" : "Publish again" }, () => this.#change(view)));
      if (isOn) tools.append(button({ name: "close", text: "Stop" }, () => this.#end(view, "stop")));
      tools.append(menu("More", button({ text: "Remove from the list" }, () => this.#end(view, "remove"))));
    }
    const element = make("li", {}, make("div", { className: "head" }, make("div", { className: "line" }, make("h2", { textContent: draft.title }), label), tools),
      make("p", { className: "note", textContent: facts }));
    if (message) element.append(make("p", { className: "problem", textContent: message }));
    if (newNames) {
      element.append(make("p", {}, `${plural(newNames, "new name")} not shown yet. `,
        ...(canPublish ? [button({ text: "Look at the names", look: "link" }, () => this.#change(view))] : [])));
    }
    if (link) {
      const code = make("details", {}, make("summary", { textContent: "Code for a website" }), draft.website
        ? copyLine(embedding(link, draft.title), "Copy the code")
        : make("p", { className: "note", textContent: "Select Change and write the address of the website first." }));
      const page = make("a", { href: link, target: "_blank", rel: "noopener noreferrer", textContent: "Open the page" });
      element.append(copyLine(link, "Copy the link"), make("p", {}, page), code);
    }
    element.dataset.view = id;
    return element;
  }

  #change({ id, draft }) {
    openWindow("Publish a live view", this.#requests.signal, (signal, close) => {
      const done = () => {
        close();
        this.load();
      };
      return [viewForm({ draft, id, signal, done }), make("footer", {}, button({ text: "Cancel", look: "quiet" }, close))];
    });
  }

  /** Asks, and then stops or removes a view. */
  #end({ id, draft }, act) {
    const isStop = act === "stop";
    openWindow(isStop ? "Stop this live view?" : "Remove this live view?", this.#requests.signal, (signal, close) => {
      const problem = makeProblem();
      const sent = new Save(`The end of the live view ${draft.title}`);
      signal.addEventListener("abort", () => sent.stop(), { once: true });
      const cancel = button({ text: "Cancel", look: "quiet" }, close);
      const go = button({ text: isStop ? "Stop" : "Remove", look: "main" }, async () => {
        go.disabled = true;
        try {
          // A second stop changes nothing, so the person can try again after each error.
          await sent.run(() => call("/api/views-change", { act, id }));
          close();
          this.load();
        } catch (error) {
          showError(problem, error);
          go.disabled = false;
        }
      });
      return [make("p", { textContent: draft.title }), make("p", { className: "note",
        textContent: `Its link stops now, for everybody. ${isStop ? "You can publish it again with the same link." : "Its link never works again."}` }),
      problem, make("footer", {}, cancel, go)];
    });
  }

  get place() {
    return { screen: "views" };
  }

  stop() {
    clearTimeout(this.#timer);
    this.#requests.stop();
    clear(this.element);
  }
}
