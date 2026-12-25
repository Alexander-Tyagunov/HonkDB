// The file in a field of a record: a preview, a download, and a new one in its place.
//
// The page never believes the name or the type of a file. The server finds out from the bytes if it is a
// picture, and the page shows it only in an image element, with a type from its own list.

import { call, whenConfirmed } from "./session.js";
import { download } from "./export.js";
import { PLACE_TEXTS, placeIn } from "./place.js";
import { button, isRefused, make, makeProblem, MAYBE_SAVED, Save, separated, showError } from "./ui.js";

const MIB = 2 ** 20;
const PICTURES = ["image/png", "image/jpeg", "image/gif", "image/webp"];
/** A browser never opens content of this type as a page. */
const NEUTRAL = "application/octet-stream";
const MOST_NAME = 120;
const MOST_ENDING = 16;

export function sizeOf({ size }) {
  if (size < 1024) return `${size} bytes`;
  return size < MIB ? `${separated(Math.round(size / 1024))} KiB` : `${(size / MIB).toFixed(1)} MiB`;
}

/** A name for the folder of the person: no path, no sign that nobody sees or that turns the text around,
 * and not too long. */
export function cleanName(name) {
  const last = name.split(/[/\\]/).at(-1).replace(/[\p{C}\p{Zl}\p{Zp}]/gu, "").replace(/[<>:"|?*]/g, "_");
  const text = last.replace(/^[. ]+|[. ]+$/g, "");
  const dot = text.lastIndexOf(".");
  const ending = dot > 0 && text.length - dot <= MOST_ENDING ? text.slice(dot) : "";
  const start = [...text.slice(0, text.length - ending.length)].slice(0, MOST_NAME).join("");
  return start + ending || "file";
}

/** The answer about the largest file, or null. All records of one session share it. */
let limit = null;
addEventListener("lobster-cleared", () => (limit = null));

/** The most bytes of a new file. The database server and the web server decide. */
function mostBytes() {
  if (!limit) {
    const asked = call("/api/limits").then((answer) => answer.file_bytes);
    limit = asked;
    // After an error, the next file asks again.
    asked.catch(() => limit === asked && (limit = null));
  }
  return limit;
}

/** The limit without a rounded value, as the server writes it. */
function limitText(most) {
  const [size, unit] = [[MIB, "MiB"], [1024, "KiB"]].find(([size]) => most && most % size === 0) ?? [1, "bytes"];
  return `A file can have at most ${most / size} ${unit}.`;
}

/** Tells the limit before the person selects a file. */
function limitNote(values = {}) {
  const note = make("p", { className: "note", ...values });
  // Without an answer, the selection of a file shows the error.
  mostBytes().then((most) => (note.textContent = limitText(most)), () => {});
  return note;
}

/** Reads a file that the person selected, so that a later change on the disk cannot break the upload. */
export async function take(file) {
  const most = await mostBytes();
  if (file.size > most) throw new Error(`${file.name} is too large. ${limitText(most)}`);
  const bytes = new Uint8Array(await file.arrayBuffer());
  return { name: file.name, size: bytes.length, content: new Blob([bytes]), place: placeIn(bytes) };
}

/** Says if the file tells where it was made. */
export function placeNote({ place }) {
  const isFound = place === "found";
  const note = make("p", { className: isFound ? "problem" : "note", textContent: PLACE_TEXTS[place] });
  if (isFound) note.setAttribute("role", "alert");
  return note;
}

/**
 * Saves a new file, or removes the one that is there when `file` is null. `seen` is the value that the
 * person saw: the server refuses the change when it has another one. `signal` ends with the screen that
 * shows the result. The change goes on without the screen, but not without the session.
 */
export async function changeFile(place, file, seen, signal) {
  const job = { place, name: file?.name ?? null, seen };
  const body = new Blob([JSON.stringify(job), "\n", ...(file ? [file.content] : [])]);
  body.isWrite = true;
  const record = `${place.collection} ${place.id}`;
  const save = new Save(file ? `The file ${file.name} for ${record}` : `The removal of ${seen.name} from ${record}`);
  const session = new AbortController();
  const end = () => session.abort();
  const leave = () => save.stop();
  addEventListener("lobster-cleared", end, { once: true });
  signal.addEventListener("abort", leave, { once: true });
  try {
    return await save.run(() => call("/api/file-change", body, session.signal));
  } finally {
    removeEventListener("lobster-cleared", end);
  }
}

/** The file of an open record. `requests` stop with the record, and `done()` follows a change. */
export class FileField {
  /** The preview or the download that is on its way. */
  #view = new AbortController();
  /** The address of the picture on the page. */
  #address = "";
  #isLoading = false;

  constructor(place, value, canWrite, requests, done) {
    Object.assign(this, { place, value, requests, done });
    this.status = make("p", { className: "note" });
    this.status.setAttribute("role", "status");
    this.problem = makeProblem();
    this.picture = make("div", { className: "picture" });
    this.question = make("div", { className: "question" });
    this.input = make("input", { type: "file", hidden: true });
    this.input.addEventListener("change", () => this.#select());
    const tools = [];
    const add = (text, action) => tools.push(button({ text, look: "quiet" }, action));
    if (value) {
      add("Preview", () => this.#load("picture"));
      add("Download", () => this.#load("download"));
    }
    if (canWrite) {
      add(value ? "Replace" : "Add a file", () => this.input.click());
      if (value) add("Remove", () => this.#askRemove());
    }
    this.tools = make("div", { className: "tools" }, ...tools);
    this.element = make("div", { className: "file" },
      make("p", { className: value ? "" : "note", textContent: value ? `${value.name}, ${sizeOf(value)}` : "empty" }),
      this.tools, ...(canWrite ? [limitNote()] : []), this.input, this.status, this.problem, this.question, this.picture);
    this.element.setAttribute("role", "group");
    this.element.setAttribute("aria-label", place.field);
    // Nothing of the file may stay on a page that nobody looks at, or that lost its session.
    const { signal } = requests;
    signal.addEventListener("abort", () => this.#clear(), { once: true });
    addEventListener("lobster-cleared", () => this.#clear(), { signal });
    addEventListener("lobster-cover", ({ detail }) => detail !== null && this.#cover(), { signal });
  }

  /** Ends what is on its way, and takes the picture out of the page and the memory. */
  #clear() {
    this.#view.abort();
    if (this.#address) URL.revokeObjectURL(this.#address);
    this.#address = "";
    this.picture.replaceChildren();
  }

  #cover() {
    const isWaiting = this.#isLoading;
    this.#clear();
    if (isWaiting) this.status.textContent = "This stopped when you left the page. Start it again.";
  }

  async #load(form) {
    // The server gives each person one file at a time.
    if (this.#isLoading) return;
    this.#clear();
    const { signal } = (this.#view = new AbortController());
    showError(this.problem, null);
    this.status.textContent = "Loading the file";
    this.#isLoading = true;
    try {
      const content = await this.requests.call("/api/file", { as: form, place: this.place }, signal, "blob");
      // An answer that comes too late makes no address and no picture.
      signal.throwIfAborted();
      this.requests.check();
      // A cover ends `signal`, so the file never waits behind one.
      await whenConfirmed(() => {
        if (form === "picture") this.#show(content);
        else download(new Blob([content], { type: NEUTRAL }), cleanName(this.value.name));
      }, signal);
      this.status.textContent = "";
    } catch (error) {
      if (signal.aborted || this.requests.signal.aborted) return;
      this.status.textContent = "";
      showError(this.problem, error);
    } finally {
      if (this.#view.signal === signal) this.#isLoading = false;
    }
  }

  #show(content) {
    const type = PICTURES.find((known) => known === content.type);
    if (!type) throw new Error("This file has no preview. You can download it.");
    this.#address = URL.createObjectURL(new Blob([content], { type }));
    const image = make("img", { src: this.#address, alt: `Preview of ${this.value.name}` });
    image.addEventListener("error", () => {
      if (!image.isConnected) return;
      this.#clear();
      showError(this.problem, { message: "The browser cannot show this picture. You can download it." });
    });
    const [preview] = this.tools.children;
    const close = button({ text: "Close the preview", look: "quiet" }, () => {
      this.#clear();
      preview.focus();
    });
    this.picture.replaceChildren(image, close);
  }

  async #select() {
    const [file] = this.input.files;
    // The same file can come again after an error.
    this.input.value = "";
    if (!file) return;
    showError(this.problem, null);
    try {
      const taken = await take(file);
      if (this.requests.signal.aborted) return;
      const text = `${taken.name}, ${sizeOf(taken)}.${this.value ? ` It replaces ${this.value.name}.` : ""}`;
      this.#ask([make("p", { textContent: text }), placeNote(taken)], "Upload", "Uploading the file", taken);
    } catch (error) {
      showError(this.problem, error);
    }
  }

  #askRemove() {
    showError(this.problem, null);
    const text = `Remove ${this.value.name} from this record? History keeps it when your database has one.`;
    this.#ask([make("p", { textContent: text })], "Remove the file", "Removing the file", null);
  }

  /** Asks before a change, and then makes it. */
  #ask(parts, yes, working, file) {
    const cancel = button({ text: "Cancel", look: "quiet" }, () => {
      this.question.replaceChildren();
      showError(this.problem, null);
      this.tools.lastElementChild.focus();
    });
    const go = button({ text: yes, look: "main" }, () => this.#change(file, working));
    this.question.replaceChildren(...parts, make("footer", {}, cancel, go));
    // The Enter key must not upload a place, or remove a file, before the person read the text.
    cancel.focus();
  }

  async #change(file, working) {
    const active = document.activeElement;
    const buttons = this.element.querySelectorAll("button");
    const setDisabled = (isDisabled) => buttons.forEach((one) => (one.disabled = isDisabled));
    setDisabled(true);
    showError(this.problem, null);
    this.status.textContent = working;
    try {
      await changeFile(this.place, file, this.value, this.requests.signal);
    } catch (error) {
      if (this.requests.signal.aborted) return;
      this.status.textContent = "";
      showError(this.problem, error);
      const again = button({ text: "Load the record again", look: "quiet" }, () => this.done());
      // After these two, the same change must not go out again.
      if (!isRefused(error)) this.problem.append(make("span", { textContent: ` ${MAYBE_SAVED} ` }), again);
      else if (error.code === "file_changed") this.problem.append(again);
      else setDisabled(false);
      // A disabled button lost the focus.
      (again.isConnected ? again : active).focus();
      return;
    }
    await this.done();
  }
}

/** Selects a file for a record that does not exist yet. `onChange()` follows each selection. */
export class FilePicker {
  /** What `take` read. */
  file = null;
  isReading = false;
  #turn = 0;

  constructor(name, label, onChange) {
    this.name = name;
    this.input = make("input", { type: "file", id: `field-${name}` });
    this.note = make("div", {});
    this.problem = makeProblem();
    const most = limitNote({ id: `most-${name}` });
    this.input.setAttribute("aria-describedby", most.id);
    this.element = make("div", { className: "field" }, label, this.input, most, this.note, this.problem);
    this.input.addEventListener("change", async () => {
      const turn = ++this.#turn;
      const [file] = this.input.files;
      this.file = null;
      this.isReading = Boolean(file);
      this.note.replaceChildren();
      showError(this.problem, null);
      onChange();
      if (!file) return;
      try {
        const taken = await take(file);
        if (turn !== this.#turn) return;
        this.file = taken;
        this.note.replaceChildren(placeNote(taken));
      } catch (error) {
        if (turn !== this.#turn) return;
        this.input.value = "";
        showError(this.problem, error);
      }
      this.isReading = false;
      onChange();
    });
  }
}
