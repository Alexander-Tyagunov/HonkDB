// The changes of the database and of one record, with a button to take each one back.

import { call } from "./session.js";
import { button, isRefused, make, MAYBE_SAVED, plural, Save, showError } from "./ui.js";
import { linkTarget, show } from "./schema.js";

const PAGE = 50;
/** The records that an open change shows. */
const RECORDS = 25;
/** The changes under a record. */
const LAST = 5;
const UNDO = "Puts the old values back. This is a new change, so you can undo it too.";

/** The time since a change, which is the same in each time zone. */
function ago(at) {
  const seconds = Math.max(0, (Date.now() - Date.parse(at)) / 1000);
  if (seconds < 60) return "just now";
  const [unit, size] = [["day", 86_400], ["hour", 3600], ["minute", 60]].find(([, size]) => seconds >= size);
  return `${plural(Math.floor(seconds / size), unit)} ago`;
}

function summary({ undoes, schema, records }) {
  const count = plural(records, "record");
  if (undoes) return `Took back change ${undoes}, ${count}`;
  if (!schema) return `Changed ${count}`;
  return `Changed the collections or their rules${records ? `, and ${count}` : ""}`;
}

/** What happened to a record. A side is an object with fields, `null` or "purged". */
function what({ before, after }) {
  if (before === "purged" || after === "purged") return "Removed for ever";
  if (!before) return after ? "Added" : "Added and deleted";
  return after ? "Changed" : "Deleted";
}

/** Who, when and why. */
function author({ change, at, by, reason }, zone) {
  const line = make("p", { className: "note", textContent: by ? `${by}, ${ago(at)}` : ago(at) });
  line.title = `Change ${change} at ${show(at, "timestamp", zone)}`;
  return reason ? [line, make("p", { className: "note", textContent: `Reason: ${reason}` })] : [line];
}

/** Each field that has another value after the change. */
function difference({ before, after }, types, zone, open) {
  const fields = (side) => (side && side !== "purged" ? side : {});
  const [old, now] = [fields(before), fields(after)];
  const value = (side, name) => {
    const [type, content] = [types[name] ?? "", side[name] ?? null];
    if (content === null) return null;
    const target = linkTarget(type);
    if (!target) return show(content, type, zone);
    return button({ text: `${target} ${content}`, look: "link" }, () => open(target, content));
  };
  const list = make("dl", { className: "difference" });
  for (const name of new Set([...Object.keys(old), ...Object.keys(now)])) {
    const [was, is] = [value(old, name), value(now, name)];
    if (was === null && is === null) continue;
    const place = make("dd");
    if (was !== null) place.append(make("del", {}, was), " ");
    if (is !== null) place.append(make("ins", {}, is));
    else if (after) place.append(make("span", { className: "note", textContent: "empty" }));
    list.append(make("dt", { textContent: name }), place);
  }
  return list;
}

/** Asks before it takes a change back, and shows what the change would do. */
async function takeBack(number, zone, place, done) {
  const changes = [{ op: "undo", change: number }];
  showError(place, null);
  let preview;
  try {
    preview = await call("/api/write", { changes, dry_run: true });
  } catch (error) {
    showError(place, error);
    return;
  }
  // The person went to another screen in the meantime.
  if (!place.isConnected) return;
  const { records, more, types } = preview;
  const dialog = make("dialog", { className: "ask" });
  const problem = make("p", { className: "problem", hidden: true });
  problem.setAttribute("role", "alert");
  const cancel = button({ text: "Cancel" }, () => dialog.close());
  const sent = new Save(`The undo of change ${number}`);
  const confirm = button({ name: "undo", text: "Take back", look: "main" }, async () => {
    confirm.disabled = true;
    try {
      await sent.run(() => call("/api/write", { changes }));
    } catch (error) {
      showError(problem, error);
      // The server can have saved the change before the error, so the button must not send it again.
      if (isRefused(error)) confirm.disabled = false;
      else problem.append(make("span", { textContent: MAYBE_SAVED }));
      return;
    }
    dialog.close();
    done();
  });
  const list = records.slice(0, RECORDS).map((record) => make("div", { className: "changed" },
    make("p", {}, `${record.collection} ${record.id} `),
    difference(record, types[record.collection] ?? {}, zone, () => {})));
  const rest = records.length - list.length + more;
  if (rest) list.push(make("p", { className: "note", textContent: `And ${plural(rest, "more record")}.` }));
  const title = make("h2", { id: "ask-title", textContent: `Take back change ${number}?` });
  dialog.setAttribute("aria-labelledby", "ask-title");
  dialog.append(title, make("p", { className: "note", textContent: UNDO }),
    make("div", { className: "preview" }, ...list), problem, make("footer", {}, cancel, confirm));
  dialog.addEventListener("close", () => {
    sent.stop();
    dialog.remove();
  });
  document.body.append(dialog);
  dialog.showModal();
  cancel.focus();
}

function undoButton(change, zone, place, done) {
  return button({ name: "undo", text: "Take back", look: "quiet", title: UNDO },
    () => takeBack(change.change, zone, place, done));
}

/** The screen with all changes. */
export class History {
  #abort = new AbortController();

  /** `go` opens other screens. `go.changed()` tells that this screen changed the data. */
  constructor(schema, go) {
    this.schema = schema;
    this.go = go;
    this.error = make("p", { className: "problem", hidden: true });
    this.error.setAttribute("role", "alert");
    this.list = make("ol", { className: "changes" });
    this.more = button({ name: "down", text: "Show earlier changes", look: "quiet" }, () => this.#read());
    this.more.hidden = true;
    this.element = make("section", { className: "history" },
      make("p", { className: "note", textContent: "Every saved change, with who made it and when." }),
      this.error, this.list, this.more);
  }

  async load() {
    this.last = undefined;
    this.list.replaceChildren();
    await this.#read();
  }

  async #read() {
    this.more.disabled = true;
    try {
      const { changes } = await call("/api/history", { limit: PAGE, before: this.last }, this.#abort.signal);
      this.list.append(...changes.map((change) => this.#entry(change)));
      this.last = changes.at(-1)?.change;
      this.more.hidden = changes.length < PAGE;
      showError(this.error, null);
      if (!this.list.children.length) {
        this.list.append(make("li", { className: "note", textContent: "There are no changes yet." }));
      }
    } catch (error) {
      if (!this.#abort.signal.aborted) showError(this.error, error);
    } finally {
      this.more.disabled = false;
    }
  }

  #entry(change) {
    const zone = this.schema.zone;
    const problem = make("p", { className: "problem", hidden: true });
    problem.setAttribute("role", "alert");
    const records = make("div", { hidden: true });
    const tools = make("div", { className: "tools" });
    if (change.records) {
      const open = button({ text: "Show" }, async () => {
        records.hidden = !records.hidden;
        open.querySelector("span").textContent = records.hidden ? "Show" : "Hide";
        open.setAttribute("aria-expanded", String(!records.hidden));
        if (!records.hidden && !records.children.length) await this.#show(change, records, problem);
      });
      open.setAttribute("aria-expanded", "false");
      tools.append(open);
      if (!change.schema) tools.append(undoButton(change, zone, problem, () => this.go.changed()));
    }
    const entry = make("li", {}, make("div", { className: "head" },
      make("div", {}, make("h2", { textContent: summary(change) }), ...author(change, zone)), tools),
      problem, records);
    entry.dataset.change = change.change;
    return entry;
  }

  async #show({ change }, place, problem) {
    let answer;
    try {
      answer = await call("/api/history", { change, limit: RECORDS }, this.#abort.signal);
    } catch (error) {
      if (!this.#abort.signal.aborted) showError(problem, error);
      return;
    }
    const open = (collection, id) => this.go.record(collection, id);
    const names = new Set(answer.states.map(({ collection }) => collection));
    const past = [...names].filter((name) => this.schema.has(name)).map((name) => button(
      { text: `See all ${name} as they were after this change`, look: "link" },
      () => this.go.query(`${name} as of change ${change}`)));
    const records = answer.states.map((record) => {
      const { collection, id } = record;
      const link = button({ text: `${collection} ${id}`, look: "link" }, () => open(collection, id));
      return make("div", { className: "changed" },
        make("p", {}, link, " ", make("span", { className: "note", textContent: what(record) })),
        difference(record, answer.types[collection] ?? {}, this.schema.zone, open));
    });
    place.replaceChildren(...past.map((link) => make("p", {}, link)), ...records);
    if (answer.more) {
      place.append(make("p", { className: "note", textContent: `And ${plural(answer.more, "more record")}.` }));
    }
  }

  get place() {
    return { screen: "history" };
  }

  stop() {
    this.#abort.abort();
  }
}

/** The last changes of one record, for the panel. Returns null when this person cannot read them. */
export async function changesOf(collection, id, schema, open, done, requests) {
  let answer;
  try {
    answer = await requests.call("/api/history", { collection, id, limit: LAST });
  } catch (error) {
    if (error.status === 401) throw error;
    return null;
  }
  if (!answer.changes.length) return null;
  const list = answer.changes.map((change) => {
    const problem = make("p", { className: "problem", hidden: true });
    problem.setAttribute("role", "alert");
    const line = make("div", { className: "head" }, make("p", { textContent: what(change) }));
    if (!change.schema) line.append(undoButton(change, schema.zone, problem, done));
    const entry = make("li", {}, line, ...author(change, schema.zone), problem);
    // All values of a new record are already in the panel.
    if (change.before) entry.append(difference(change, answer.types[collection] ?? {}, schema.zone, open));
    return entry;
  });
  return make("section", { className: "last" }, make("h3", { textContent: "Changes" }), make("ol", {}, ...list));
}
