// The form for a new record and for a change of a record.
//
// A save sends the values that the person saw. When another person changed the record since then, the
// server saves nothing, and this form shows both values. It never decides that by itself.

import { call } from "./session.js";
import { button, icon, isRefused, make, makeProblem, Save, showError, unsaved } from "./ui.js";
import { changeFile, FilePicker } from "./file.js";
import { idOf, isNumber, linkTarget, readSchema, typeIcon } from "./schema.js";

/** The server cannot compare JSON, so a change here could hide the change of another person. A file has its
 * own buttons, and the server compares it when it saves the change. */
const FIXED = ["json", "file"];
const HINTS = {
  timestamp: "For example 2026-12-24T09:30:00Z. Without Z, it is the time in the zone of the database.",
  appointment: "For example 2026-12-24T09:30[Europe/Berlin].",
  json: "Any JSON.",
};

/** The text of a value in an input. The text of an exact number stays as the server sent it. */
function textOf(value, type) {
  if (value === null || value === undefined) return "";
  return type === "json" ? JSON.stringify(value) : String(value);
}

/** The value for the server. An empty input is an empty value, also for a text. */
function valueOf(text, type) {
  if (text === "") return null;
  if (type === "bool") return text === "true";
  if (type !== "json") return text;
  try {
    return JSON.parse(text);
  } catch {
    throw new Error("The JSON is not correct.");
  }
}

function choose(values) {
  return make("select", {}, ...values.map(([value, textContent]) => make("option", { value, textContent })));
}

/** An input for a link. It finds records by their names, and its value is the id. */
function linkInput(schema, target, requests) {
  const list = make("datalist", { id: `link-${crypto.randomUUID()}` });
  const input = make("input", { type: "text", autocomplete: "off", placeholder: `Name or id in ${target}` });
  input.setAttribute("list", list.id);
  let request = null;
  input.addEventListener("input", async () => {
    request?.abort();
    const { signal } = (request = new AbortController());
    const text = input.value.trim();
    const name = await schema.nameField(target).catch(() => null);
    // This comes first: the browser keeps the last text that a pattern fits, also after the end of the session.
    if (requests.signal.aborted || signal.aborted) return;
    if (!text || /^\d+$/.test(text) || !name) return;
    const query = `${target} | where lower(${name}) contains lower($text) | take 20 | select id, ${name}`;
    const answer = await requests.call("/api/query", { query, params: { text } }, signal).catch(() => null);
    if (answer) list.replaceChildren(...answer.rows.map(([value, label]) => make("option", { value, label })));
  });
  return [input, list];
}

/** One field of the form, with the value that the person saw first. */
class Field {
  /** What another person saved in the meantime. The person must choose while it is there. */
  other = null;

  constructor(schema, field, isNew, value, onChange, requests) {
    Object.assign(this, { name: field.name, type: field.type, value });
    const target = linkTarget(field.type);
    let list = null;
    const kind = field.type.split(/[ (]/)[0];
    if (kind === "choice") {
      const names = [...field.choices ?? []];
      if (value !== null && !names.includes(value)) names.push(value);
      this.input = choose([["", ""], ...names.map((name) => [name, name])]);
    } else if (kind === "bool") {
      this.input = choose([["", ""], ["true", "yes"], ["false", "no"]]);
    } else if (target) {
      [this.input, list] = linkInput(schema, target, requests);
    } else if (kind === "string" || kind === "json") {
      this.input = make("textarea", { rows: 1, spellcheck: kind === "string", autocomplete: "off" });
    } else {
      this.input = make("input", { type: kind === "date" ? "date" : "text", autocomplete: "off" });
      if (isNumber(field.type)) this.input.inputMode = "decimal";
    }
    this.input.id = `field-${field.name}`;
    this.input.addEventListener("input", onChange);
    this.set(value);
    // Not `required`: the server knows the rules, and an automatic value can fill the field.
    const hints = [HINTS[kind]];
    if (isNew && field.auto) hints.push("Without a value, the database gives the next number.");
    else if (isNew && (field.default ?? field.default_expression) !== undefined) {
      hints.push(`Without a value, it is ${field.default ?? field.default_expression}.`);
    } else if (field.required) hints.push("It needs a value.");
    this.note = make("div", { className: "conflict", hidden: true });
    this.note.setAttribute("role", "alert");
    this.element = make("div", { className: "field" },
      make("label", { htmlFor: this.input.id, title: field.type }, icon(typeIcon(field.type)), field.name),
      this.input, ...(list ? [list] : []), ...hints.filter(Boolean).map((text) => make("p", { className: "note", textContent: text })),
      this.note);
  }

  /** The browser can write a text in another way, for example its line ends. Only a real edit counts. */
  set(value) {
    this.value = value;
    this.input.value = textOf(value, this.type);
    this.start = this.input.value;
  }

  get isChanged() {
    return this.input.value !== this.start;
  }

  /** Takes the value that is saved now. `onChoice` follows the decision of the person. */
  meet(value, onChoice) {
    const same = (a, b) => (a ?? null) === (b ?? null);
    if (same(value, this.value)) return;
    if (!this.isChanged) {
      this.set(value);
      this.#tell("Another person changed this. The field shows the new value.");
      return;
    }
    const mine = this.input.value;
    const text = textOf(value, this.type);
    this.value = value;
    this.other = text;
    const decide = (isMine) => {
      this.set(value);
      if (isMine) this.input.value = mine;
      this.input.disabled = false;
      this.other = null;
      this.#tell(isMine ? `Yours replaces "${text}" when you save.` : "You took the saved value.");
      onChoice();
    };
    this.input.disabled = true;
    this.note.replaceChildren(make("p", { textContent: "Another person changed this too." }),
      make("p", {}, "Saved now: ", make("strong", { textContent: text || "empty" })),
      make("p", {}, "Yours: ", make("strong", { textContent: mine || "empty" })),
      button({ text: "Take the saved one", look: "quiet" }, () => decide(false)),
      button({ text: "Keep mine", look: "quiet" }, () => decide(true)));
    this.note.hidden = false;
  }

  #tell(text) {
    this.note.replaceChildren(make("p", { textContent: text }));
    this.note.hidden = false;
  }
}

/** Reads the fields of one record. Returns null when it is not there any more. */
async function read(collection, id, names, requests) {
  const query = `${collection} | where id = $id | select ${["id", ...names].join(", ")}`;
  const { rows: [row] } = await requests.call("/api/query", { query, params: { id: idOf(id) } });
  return row ? Object.fromEntries(names.map((name, i) => [name, row[i + 1]])) : null;
}

/** The fields that a form can change. */
const formFields = (schema, collection, id) => (
  schema.fields(collection).filter(({ type }) => id === null ? type !== "file" : !FIXED.includes(type)));

export class Editor {
  #isSaving = false;
  /** The answer to a save did not come, so the same save must not go out again. */
  #isUnknown = false;
  /** The last change that went out, unless the server refused it. */
  #sent = null;
  /** The new record is saved, and only its files can still go out. */
  #isAdded = false;
  #isStopped = false;

  /** Makes a form. Without an `id`, it is for a new record. `done(id)` follows a save, a deletion and Cancel.
   * `requests` belong to the screen, and stop with it. `seen` has the value of each stored file that the person saw. */
  static async open(schema, collection, id, done, requests, seen = {}) {
    const known = formFields(schema, collection, id);
    const record = id === null ? {} : await read(collection, id, known.map(({ name }) => name), requests);
    return record && new Editor(schema, collection, id, known, record, done, requests, seen);
  }

  constructor(schema, collection, id, known, record, done, requests, seen) {
    Object.assign(this, { collection, id, done, requests, seen });
    this.name = id === null ? `A new record in ${collection}` : `${collection} ${id}`;
    this.problem = makeProblem();
    this.fields = known.map((field) => (
      new Field(schema, field, id === null, record[field.name] ?? null, () => this.#update(), requests)));
    this.save = make("button", { className: "main", id: "save", textContent: id === null ? "Add" : "Save" });
    const tools = make("footer", {}, button({ text: "Cancel", look: "quiet" }, () => this.#end(id)), this.save);
    const files = schema.fields(collection).filter(({ type }) => type === "file");
    // A file needs a record that exists, so a new one gets its files after the save.
    this.files = (id === null ? files : []).map((field) => this.#picker(field));
    const parts = [...this.fields, ...this.files].map(({ element }) => element);
    const rest = schema.fields(collection).filter(({ name, type }) => type !== "file" && !known.some((field) => field.name === name));
    this.hasJson = rest.length > 0;
    const say = (text) => parts.push(make("p", { className: "note", textContent: text }));
    if (rest.length) say(`This form cannot change ${rest.map(({ name }) => name).join(", ")}.`);
    if (files.length && id !== null) say(`Close this form to change the file in ${files.map(({ name }) => name).join(", ")}.`);
    this.element = make("form", { className: "edit" }, ...parts, this.problem, tools);
    if (id !== null) {
      this.element.append(button({ text: "Delete this record", look: "danger", id: "delete" }, () => this.#askDelete()));
    }
    this.element.addEventListener("submit", (event) => {
      event.preventDefault();
      this.#save();
    });
    this.#update();
  }

  /** Adds the fields that came to the collection while the form for a new record was open, and keeps all
   * texts in it. Returns their names. A form for a saved record goes on without them. */
  grow(schema) {
    // The files of a saved record go out now, and a new field has none.
    if (this.id !== null || this.#isStopped || this.#isAdded) return [];
    const fresh = schema.fields(this.collection)
      .filter(({ name }) => ![...this.fields, ...this.files].some((one) => one.name === name));
    for (const field of fresh) {
      const [all, added] = field.type === "file" ? [this.files, this.#picker(field)]
        : [this.fields, new Field(schema, field, true, null, () => this.#update(), this.requests)];
      const last = all.at(-1) ?? this.fields.at(-1);
      if (last) last.element.after(added.element);
      else this.element.prepend(added.element);
      all.push(added);
    }
    return fresh.map(({ name }) => name);
  }

  #picker({ name, type }) {
    const label = make("label", { htmlFor: `field-${name}`, title: type }, icon(typeIcon(type)), name);
    return new FilePicker(name, label, () => this.#update());
  }

  get #changed() {
    return this.fields.filter((field) => field.isChanged);
  }

  #update() {
    // A late answer must not put the name of this edit into the list of the next page.
    if (this.#isStopped) return;
    const isChanged = !this.#isAdded && (this.#changed.length > 0 || this.files.some(({ file }) => file));
    // A save on its way has its own entry, because nobody knows yet if this edit is saved.
    if (isChanged && this.#sent?.name !== this.name) unsaved.add(this.name);
    else unsaved.delete(this.name);
    this.element.classList.toggle("changed-form", isChanged);
    this.save.disabled = this.#isSaving || this.#isUnknown || this.#isAdded || this.fields.some(({ other }) => other !== null)
      || this.files.some(({ isReading }) => isReading)
      || (this.id !== null && !isChanged);
  }

  /** All values that the person saw, because a decision can come from another field. Without a field to
   * compare, it is undefined, so the request does not have it: the server refuses an empty one. */
  get #expected() {
    if (!this.fields.length) return undefined;
    return Object.fromEntries(this.fields.map(({ name, value }) => [name, value]));
  }

  /** A deletion takes the files with it, so the server compares them too. */
  get #expectedAll() {
    const files = Object.entries(this.seen).map(([name, file]) => [name, file?.sha256 ?? null]);
    return files.length ? { ...this.#expected, ...Object.fromEntries(files) } : this.#expected;
  }

  async #save() {
    if (this.save.disabled) return;
    let change;
    try {
      const record = Object.fromEntries(this.#changed.map(({ name, type, input }) => [name, valueOf(input.value, type)]));
      change = this.id === null ? { op: "insert", collection: this.collection, record }
        : { op: "update", collection: this.collection, id: this.id, expected: this.#expected, record };
    } catch (error) {
      showError(this.problem, error);
      return;
    }
    const answer = await this.#write(change, this.problem);
    if (!answer) return;
    const id = this.id ?? answer.inserted_ids[0];
    if (this.id !== null || await this.#addFiles(id)) this.#end(id, true);
  }

  /** Gives a new record its files. Returns false when one of them is not there, and says so. */
  async #addFiles(id) {
    this.#isAdded = true;
    this.#update();
    const status = make("p", { className: "note" });
    status.setAttribute("role", "status");
    // Nobody can stop the record any more, or add it a second time.
    this.element.replaceChildren(status, this.problem);
    const failures = [];
    const waiting = this.files.filter(({ file }) => file).map(({ name, file }) => (
      { name, file, label: `The file ${file.name} for ${this.collection} ${id}` }));
    // The page asks before somebody leaves them behind, and names them when the session ends.
    waiting.forEach(({ label }) => unsaved.add(label));
    for (const { name, file, label } of waiting) {
      unsaved.delete(label);
      if (this.#isStopped) continue;
      status.textContent = `The record is saved. Uploading ${file.name}`;
      const place = { collection: this.collection, id: String(id), field: name };
      await changeFile(place, file, null, this.requests.signal).catch((error) => failures.push({ file, error }));
    }
    if (this.#isStopped) return false;
    if (!failures.length) return true;
    status.textContent = "";
    showError(this.problem, { message: `The record is saved as ${this.collection} ${id}, but not with all its files.` });
    const open = button({ text: "Open the record", look: "main", id: "open-saved" }, () => this.#end(id, true));
    this.element.append(make("ul", {}, ...failures.map(({ file, error }) => make("li", {
      textContent: `${file.name} ${isRefused(error) ? "is not saved" : "can be saved or not"}: ${error.message}`,
    }))), make("p", { className: "note", textContent: "You can add a file in the open record." }), open);
    open.focus();
    return false;
  }

  /** Sends one change. Returns nothing after an error, which `place` shows. */
  async #write(change, place) {
    showError(place, null);
    this.#isSaving = true;
    this.#sent?.stop();
    this.#sent = new Save(change.op === "delete" ? `The deletion of ${this.name}` : this.name);
    this.#update();
    try {
      return await this.#sent.run(() => call("/api/write", { changes: [change] }));
    } catch (error) {
      if (isRefused(error)) this.#sent = null;
      if (this.#isStopped) return null;
      if (error.code === "record_changed") await this.#meet(place);
      else {
        showError(place, error);
        // Another person can have added a field that this form does not have yet.
        const now = error.code === "required" && this.id === null ? await readSchema().catch(() => null) : null;
        const added = now ? this.grow(now) : [];
        if (added.length) {
          const text = `The collection has new fields. This form has them now: ${added.join(", ")}.`;
          place.append(make("span", { className: "hint", textContent: text }));
        }
        if (!isRefused(error)) {
          this.#isUnknown = true;
          place.append(make("span", { textContent: "Look at the record before you try again: the change can be saved." }));
        }
      }
      return null;
    } finally {
      this.#isSaving = false;
      this.#update();
    }
  }

  /** Reads the record again after another person changed it. */
  async #meet(place) {
    let now;
    const files = Object.keys(this.seen);
    try {
      now = await read(this.collection, this.id, [...this.fields.map(({ name }) => name), ...files], this.requests);
    } catch (error) {
      showError(place, error);
      return;
    }
    if (!now) {
      showError(place, { message: "This record is not there any more. Nothing was saved.", hint: "Copy what you need from this form." });
      this.#isUnknown = true;
      return;
    }
    for (const field of this.fields) field.meet(now[field.name], () => this.#update());
    const others = files.filter((name) => now[name]?.sha256 !== this.seen[name]?.sha256);
    for (const name of others) this.seen[name] = now[name];
    showError(place, { message: "Another person changed this record. Nothing was saved.",
      hint: others.length ? `Close this form to look at the file in ${others.join(", ")}.` : "Look at the marked fields, and save again." });
  }

  #askDelete() {
    const problem = makeProblem();
    const cancel = button({ text: "Cancel", look: "quiet" }, () => dialog.close());
    const confirm = button({ text: "Delete", look: "main" }, async () => {
      confirm.disabled = true;
      const change = { op: "delete", collection: this.collection, id: this.id, expected: this.#expectedAll };
      const answer = await this.#write(change, problem);
      if (!answer) return;
      dialog.close();
      this.#end(null, true);
    });
    const dialog = make("dialog", { className: "ask" }, make("h2", { id: "ask-title", textContent: `Delete ${this.name}?` }),
      make("p", { className: "note", textContent: "History keeps it when your database has one, and there you can take the deletion back." }),
      ...(this.hasJson ? [make("p", { className: "note",
        textContent: "The JSON in this record can have changed since you opened it. The app cannot check that." })] : []),
      problem, make("footer", {}, cancel, confirm));
    dialog.setAttribute("aria-labelledby", "ask-title");
    dialog.addEventListener("close", () => dialog.remove());
    document.body.append(dialog);
    dialog.showModal();
    cancel.focus();
  }

  #end(id, isSaved = false) {
    this.stop();
    this.done(id, isSaved);
  }

  /** The form goes away. */
  stop() {
    this.#isStopped = true;
    unsaved.delete(this.name);
    this.#sent?.stop();
  }
}
