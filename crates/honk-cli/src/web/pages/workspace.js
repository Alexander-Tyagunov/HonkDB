// The frame around all screens: the collections at the side, and one screen next to them.

import { button, icon, make, mayLeave, menu, separated, showError } from "./ui.js";
import { readSchema } from "./schema.js";
import { Records } from "./records.js";
import { Query } from "./query.js";
import { History } from "./history.js";
import { Charts } from "./charts.js";
import { PlotScreen } from "./plot.js";
import { Import } from "./import.js";
import { LiveViews } from "./views.js";
import { databaseList } from "./databases.js";
import { askCollection, canMake } from "./collection.js";
import { askNewPassword } from "./password.js";
import { Scene } from "./scene.js";
import { Help, wantedHelp } from "./help.js";
import { citationIn, waitingCitation } from "./citation.js";

/** The section of the help for each screen. */
const HELP = new Map([
  [Records, "web-start#look-at-your-records"], [Query, "query-guide"], [History, "web-start#take-a-change-back"],
  [Charts, "web-start#see-the-numbers-as-charts"], [PlotScreen, "web-start#see-the-numbers-as-charts"], [Import, "web#import-a-file"],
  [LiveViews, "live-views"],
]);

/** The entry of the window that opens a pasted citation. */
function citationEntry(open) {
  const entry = make("li", { id: "found-0" }, icon("table"), "Open the record of this citation");
  entry.setAttribute("role", "option");
  entry.setAttribute("aria-selected", "true");
  entry.addEventListener("click", open);
  return entry;
}

const IS_MAC = navigator.platform.startsWith("Mac");

export class Workspace {
  #screen = null;
  #schema = null;
  #abort = new AbortController();
  /** How a screen opens another one. */
  #go = {
    record: (collection, id) => this.#leave(() => this.#record(collection, id)),
    query: (text) => this.#query(text),
    cited: (citation) => this.#leave(() => this.#cited(citation)),
    changed: () => this.#changed(),
    renamed: (collection, id) => this.#renamed(collection, id),
    browse: (collection, filter) => this.#open(collection, filter),
    plot: (of, settings) => this.#leave(() => this.#plot(of, settings)),
    views: () => this.#leave(() => this.#views()),
  };

  /** `leave()` signs out. `renew(message)` asks for a sign-in after a new password. */
  constructor(name, leave, renew, isLed = false) {
    this.name = name;
    const go = button({ name: "search", text: "Go to", title: "Finds a collection by its name." },
      () => this.#find());
    go.append(make("kbd", { textContent: IS_MAC ? "Cmd K" : "Ctrl K" }));
    this.ask = button({ name: "terminal", text: "Ask a query", title: "Reads your data and never changes it." },
      () => this.#leave(() => this.#query()));
    this.past = button({ name: "clock", text: "History", title: "Every saved change, with who made it and when." },
      () => this.#leave(() => this.#history()));
    this.live = button({ name: "live", text: "Live views", title: "Charts that other people can open with a link.", id: "views" },
      () => this.#go.views());
    this.bring = button({ name: "import", text: "Import a file", title: "Reads Excel, CSV and JSON. You see everything before it is saved." },
      () => this.#leave(() => this.#import()));
    this.fresh = button({ name: "plus", title: "New collection", id: "new-collection" },
      () => this.#leave(() => this.#make()));
    this.help = button({ name: "help", text: "Help", title: "How to use the app and HonkQuery.", id: "help" },
      () => this.#leave(() => this.#help(HELP.get(this.#screen?.constructor))));
    // The schema says what this account can do.
    this.fresh.hidden = this.bring.hidden = this.live.hidden = true;
    this.list = make("ul", { className: "collections" });
    this.databases = databaseList((go) => this.#leave(go), this.#abort.signal);
    this.zone = make("p", { className: "zone" });
    const out = button({ text: "Sign out", id: "sign-out" }, () => this.#leave(leave));
    this.side = make("nav", { className: "side" },
      make("p", { className: "brand" }, make("img", { src: "/mark.svg", alt: "", width: 28, height: 28 }), "HonkDB"),
      this.databases.element, go, this.ask, this.past, this.live, this.bring,
      make("div", { className: "line" }, make("h2", { textContent: "Collections" }), this.fresh), this.list,
      make("div", { className: "foot" }, this.help, this.zone,
        make("div", { className: "line" }, make("p", { id: "who", textContent: `Signed in as ${name}` }),
          menu("Your account",
            // The start page of `honk web-view` has no password that a person can change.
            ...(isLed ? [] : [button({ text: "Change password" }, () => this.#leave(() => askNewPassword(name, renew)))]), out))));
    this.side.setAttribute("aria-label", "Collections and screens");
    this.title = make("h1", { id: "title" });
    this.tabs = make("div", { className: "tabs", hidden: true });
    this.tabs.setAttribute("role", "group");
    this.tabs.setAttribute("aria-label", "How to show this collection");
    this.actions = make("div", { className: "actions" });
    this.content = make("div", { className: "content" });
    this.element = make("div", { className: "workspace" }, this.side,
      make("div", { className: "stage" }, make("header", {}, this.title, this.tabs, this.actions), this.content));
    const { signal } = this.#abort;
    // A link to a section of the help, also one that a person puts into the address.
    addEventListener("hashchange", () => {
      const address = wantedHelp();
      if (address === null || !this.#schema) return;
      if (this.#screen instanceof Help) this.#screen.open(address);
      else this.#leave(() => this.#help(address));
    }, { signal });
    addEventListener("keydown", (event) => {
      if (event.key.toLowerCase() !== "k" || !(IS_MAC ? event.metaKey : event.ctrlKey)) return;
      event.preventDefault();
      if (this.#schema && !document.querySelector("dialog[open]")) this.#find();
    }, { signal });
  }

  /** The screen and the collection, for the next sign-in. It never has a text that a person typed. */
  get place() {
    return this.#screen?.place;
  }

  /** Reads the collections, and opens an earlier place or the first collection. */
  async load(place) {
    try {
      this.#schema = await readSchema();
    } catch (error) {
      if (this.#abort.signal.aborted) return;
      const problem = make("p", { className: "problem" });
      problem.setAttribute("role", "alert");
      showError(problem, error);
      this.content.replaceChildren(problem,
        button({ name: "reload", text: "Try again", look: "quiet" }, () => this.load(place)));
      return;
    }
    // Another page is there now, so no screen starts here any more.
    if (this.#abort.signal.aborted) return;
    this.#drawSide();
    this.databases.load();
    const [first] = this.#schema.collections;
    const address = wantedHelp();
    if (address !== null) return this.#help(address);
    const citation = waitingCitation();
    if (citation && this.#schema.has(citation.collection)) return this.#cited(citation);
    if (place && await this.#return(place)) return;
    if (first) await this.#open(first.name);
    else this.#showEmpty();
    if (citation !== undefined) this.#cited(null);
  }

  /** Shows the citation that came with the address. Before the collections are there, `load` does it. */
  showCitation() {
    if (!this.#schema) return;
    const citation = waitingCitation();
    if (citation !== undefined) this.#go.cited(citation);
  }

  /** Opens the record of a citation. One text is for a wrong citation, and for a collection that does not exist
   * or that this account cannot see. */
  async #cited(citation) {
    if (citation && this.#schema.has(citation.collection)) return this.#record(citation.collection, citation.id, citation);
    this.content.querySelector(".no-citation")?.remove();
    const problem = make("p", { className: "problem no-citation",
      textContent: "This is no citation of a record that you can see in this database." });
    problem.setAttribute("role", "alert");
    this.content.prepend(problem);
  }

  /** Goes to another screen, unless the person wants to keep an edit. */
  async #leave(go) {
    if (await mayLeave()) await go();
  }

  /** Returns false when this place does not exist any more. */
  async #return({ screen, collection, address }) {
    if (screen === "query") {
      await this.#query();
    } else if (screen === "history") {
      await this.#history();
    } else if (screen === "views") {
      if (!this.#schema.canSeeViews) return false;
      await this.#views();
    } else if (screen === "help") {
      await this.#help(address);
    } else if (screen === "import") {
      if (!this.#schema.canImport) return false;
      this.#import();
    } else if (!this.#schema.has(collection)) {
      return false;
    } else if (screen === "plot") {
      await this.#plot({ collection });
    } else {
      await (screen === "charts" ? this.#charts(collection) : this.#open(collection));
    }
    return true;
  }

  #drawSide() {
    const current = this.list.querySelector("[aria-current]")?.dataset.collection;
    this.fresh.hidden = !canMake(this.#schema);
    this.bring.hidden = !this.#schema.canImport;
    this.live.hidden = !this.#schema.canSeeViews;
    this.zone.replaceChildren(icon("globe"), `Time zone: ${this.#schema.zone}`);
    this.list.replaceChildren(...this.#schema.collections.map(({ name, count }) => {
      const entry = button({ text: name }, () => this.#leave(() => this.#open(name)));
      entry.dataset.collection = name;
      if (name === current) entry.setAttribute("aria-current", "page");
      if (count !== null) entry.append(make("span", { className: "count", textContent: separated(count) }));
      return make("li", {}, entry);
    }));
  }

  /** Shows the new state after a person changed the data here. */
  async #changed() {
    const screen = this.#screen;
    // The numbers at the side are old after an error, and the screen shows its own error.
    this.#schema = await readSchema().catch(() => this.#schema);
    if (this.#abort.signal.aborted) return;
    this.#drawSide();
    if (this.#screen !== screen) return;
    screen.schema = this.#schema;
    await screen.load?.(true);
  }

  /** Shows a collection again after it or one of its fields got another name, with the record that was open. */
  async #renamed(collection, id) {
    const screen = this.#screen;
    const schema = await readSchema().catch(() => null);
    if (this.#abort.signal.aborted || this.#screen !== screen) return;
    // Without the new structure, no screen can work. This says so, and has a button to try again.
    if (!schema) return this.load({ screen: "records", collection });
    this.#schema = schema;
    this.#drawSide();
    // Another person can be faster, also with the next name.
    if (!schema.has(collection)) return this.load();
    await this.#open(collection);
    if (id !== undefined) await this.#record(collection, id);
  }

  async #history() {
    if (!this.#schema) return;
    const screen = new History(this.#schema, this.#go);
    this.#put(screen, "History", this.past);
    await screen.load();
  }

  async #views() {
    if (!this.#schema) return;
    const screen = new LiveViews(this.#schema, this.#go);
    this.#put(screen, "Live views", this.live);
    await screen.load();
  }

  /** The documents. They need no collection, so they are there for an empty database too. */
  async #help(address) {
    if (!this.#schema) return;
    const screen = new Help(this.#schema, this.#go, address);
    this.#put(screen, "Help", this.help);
    await screen.load();
  }

  #import() {
    if (!this.#schema) return;
    this.#put(new Import(this.#schema, this.#go), "Import a file", this.bring);
  }

  /** Asks for a new collection, and opens it when it is there. */
  #make() {
    askCollection(this.#schema, async (name) => {
      await this.#changed();
      await this.#open(name);
    });
  }

  /** Stops all requests, before another page replaces this one. */
  stop() {
    this.#abort.abort();
    this.#screen?.stop();
  }

  #showEmpty() {
    this.title.textContent = "No collections yet";
    // It stops like a screen, when another one replaces it.
    this.#screen = new Scene();
    const ways = make("div", { className: "tools" });
    if (this.#schema.canImport) ways.append(button({ name: "import", text: "Import a file", look: "main" }, () => this.#import()));
    if (canMake(this.#schema)) ways.append(button({ name: "plus", text: "New collection", look: "quiet" }, () => this.#make()));
    this.content.replaceChildren(make("div", { className: "empty" }, this.#screen.element,
      make("p", { textContent: "This database has no collection that you can see." }), ways));
  }

  #put(screen, title, current) {
    this.#screen?.stop();
    this.#screen = screen;
    this.title.textContent = title;
    this.#drawTabs(screen);
    this.actions.replaceChildren(...(screen.actions ?? []));
    for (const entry of this.side.querySelectorAll("button")) {
      if (entry === current) entry.setAttribute("aria-current", "page");
      else entry.removeAttribute("aria-current");
    }
    this.content.replaceChildren(screen.element);
  }

  /** Only a screen of one collection has the tabs. */
  #drawTabs(screen) {
    const { collection } = screen;
    this.tabs.hidden = !collection;
    if (!collection) return;
    const tab = (Screen, look, open) => {
      const isHere = screen instanceof Screen;
      const entry = button(look, () => isHere || this.#leave(open));
      entry.setAttribute("aria-pressed", String(isHere));
      return entry;
    };
    this.tabs.replaceChildren(
      tab(Records, { text: "Records" }, () => this.#open(collection)),
      tab(Charts, { text: "Charts", title: "Draws what the numbers of this collection say." },
        () => this.#charts(collection)),
      tab(PlotScreen, { text: "Plot", title: "Makes a plot from the fields that you select." },
        () => this.#plot({ collection })));
  }

  #entry(collection) {
    return [...this.list.querySelectorAll("button")].find(({ dataset }) => dataset.collection === collection);
  }

  async #open(collection, filter) {
    const screen = new Records(this.#schema, collection, this.#go, filter);
    this.#put(screen, collection, this.#entry(collection));
    await screen.load();
  }

  async #charts(collection) {
    const screen = new Charts(this.#schema, collection, this.#go);
    this.#put(screen, collection, this.#entry(collection));
    await screen.load();
  }

  /** A plot of a collection, or of the result of a query. */
  async #plot(of, settings) {
    const screen = new PlotScreen(of, this.#go, settings);
    this.#put(screen, of.collection ?? "Plot of a query", of.collection ? this.#entry(of.collection) : this.ask);
    await screen.load();
  }

  async #record(collection, id, citation) {
    if (!(this.#screen instanceof Records && this.#screen.collection === collection)) {
      this.#open(collection);
    }
    await this.#screen.open(id, citation);
  }

  async #query(text) {
    if (!this.#schema) return;
    const screen = new Query(this.#schema, this.#go);
    this.#put(screen, "Ask a query", this.ask);
    await screen.load();
    if (text) await screen.set(text);
  }

  /** A window that finds a collection. The arrow keys move in the list, and Enter opens. */
  #find() {
    if (!this.#schema) return;
    const input = make("input", { type: "text", placeholder: "Go to a collection, or paste a citation", autocomplete: "off" });
    const list = make("ul", { id: "found" });
    const dialog = make("dialog", { className: "find" }, input, list);
    list.setAttribute("role", "listbox");
    input.setAttribute("role", "combobox");
    input.setAttribute("aria-expanded", "true");
    input.setAttribute("aria-controls", "found");
    input.setAttribute("aria-label", "Go to a collection");
    dialog.setAttribute("aria-label", "Go to");
    let names = [];
    let at = 0;
    const open = (name) => {
      const citation = citationIn(input.value);
      dialog.close();
      if (citation) return this.#go.cited(citation);
      if (name) this.#leave(() => this.#open(name));
    };
    const draw = () => {
      const text = input.value.trim().toLowerCase();
      if (citationIn(input.value)) {
        names = [];
        input.removeAttribute("aria-activedescendant");
        list.replaceChildren(citationEntry(() => open()));
        return;
      }
      names = this.#schema.collections.map(({ name }) => name).filter((name) => name.toLowerCase().includes(text));
      at = Math.max(0, Math.min(at, names.length - 1));
      list.replaceChildren(...names.map((name, i) => {
        const entry = make("li", { id: `found-${i}` }, icon("layers"), name);
        entry.setAttribute("role", "option");
        entry.setAttribute("aria-selected", i === at);
        entry.addEventListener("click", () => open(name));
        return entry;
      }));
      if (names.length) input.setAttribute("aria-activedescendant", `found-${at}`);
      else list.append(make("li", { className: "note", textContent: "No collection has this name." }));
      list.children[at]?.scrollIntoView({ block: "nearest" });
    };
    input.addEventListener("input", () => {
      at = 0;
      draw();
    });
    input.addEventListener("keydown", (event) => {
      const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
      if (event.key === "Enter") open(names[at]);
      else if (step) at += step;
      else return;
      event.preventDefault();
      if (step) draw();
    });
    dialog.addEventListener("click", ({ target }) => target === dialog && dialog.close());
    dialog.addEventListener("close", () => dialog.remove());
    document.body.append(dialog);
    draw();
    dialog.showModal();
  }
}
