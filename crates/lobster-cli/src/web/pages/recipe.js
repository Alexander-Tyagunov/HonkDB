// The recipe of an import: the tabs, the steps and the links. As a file, it is for the data of the next month.
//
// The desktop app and `lobster import --recipe` read and write the same files.

import { button, make } from "./ui.js";
import { download } from "./export.js";
import { call } from "./session.js";

/** A recipe is a short text. A larger file is something else. */
const MOST = 2 ** 20;
const TITLE = "A recipe keeps the tabs, the steps and the links for the next file.";

/** The name of a collection for a tab that has no suggestion. */
export function nameOf(text) {
  const name = text.toLowerCase().replace(/[^\p{L}\p{N}_]+/gu, "_").replace(/^_+|_+$/g, "");
  return /^[\p{L}_]/u.test(name) ? name : `tab_${name}`;
}

/** A tab with the lines of its recipe. A person changes the lines, and the server reads them. */
export class Sheet {
  constructor({ name, line, header, rows, first, recipe, table, limits = [] }) {
    Object.assign(this, { name, line, rows, first, table, limits });
    this.isUsed = Boolean(recipe);
    this.found = header;
    this.header = recipe?.header ?? null;
    this.steps = recipe?.steps ?? [];
    this.links = recipe?.links ?? [];
    this.indexes = recipe?.indexes ?? [];
    this.updateBy = recipe?.update_by ?? "";
    this.into = recipe?.into ?? nameOf(name);
  }

  /** The recipe of this tab as text. */
  lines(isOnly) {
    const lines = isOnly || !this.line ? [] : [this.line];
    if (this.header) lines.push(`header ${this.header}`);
    lines.push(...this.steps.filter((step) => step.trim()), ...this.links);
    if (this.indexes.length) lines.push(`index ${this.indexes.join(", ")}`);
    if (this.updateBy) lines.push(`update by ${this.updateBy}`);
    lines.push(`into ${this.into}`);
    return lines.join("\n");
  }

  /** Imports the rows without a column. Its link and the steps for its type go away with it. */
  leaveOut(column) {
    this.links = this.links.filter((link) => !link.startsWith(`link ${column} to `));
    this.steps = this.steps.filter((step) => !step.startsWith(`cast ${column} to `));
    this.steps.push(`drop ${column}`);
  }

  /** Sets the type of a column. The last step for a column decides, so an earlier one goes away. */
  cast(column, type) {
    this.steps = this.steps.filter((step) => !step.startsWith(`cast ${column} to `));
    this.steps.push(`cast ${column} to ${type}`);
  }
}

/** The requests of an import. The server works on one file of a person at a time, so a new look or check
 * stops the one before it. Nothing stops a save: without its answer, nobody knows what it saved. */
export class Sender {
  #work = new AbortController();

  /** Sends the file with one of the three acts: look, check or save. */
  send(file, act, recipe) {
    const { name } = file;
    const dot = name.lastIndexOf(".");
    const job = { act, name: dot > 0 ? name.slice(0, dot) : name, extension: dot > 0 ? name.slice(dot + 1) : "", recipe };
    const body = new Blob([JSON.stringify(job), "\n", file]);
    body.isWrite = act === "save";
    if (body.isWrite) return call("/api/import", body);
    this.stop();
    this.#work = new AbortController();
    return call("/api/import", body, this.#work.signal);
  }

  /** Closes the connection of a look or a check, and the server then ends its work. */
  stop() {
    this.#work.abort();
  }
}

/** Somebody stopped this request, so its error is no news. */
export const isStop = ({ name }) => name === "AbortError";

/** The buttons of the import. `use(file)` gets the selected file, and `text()` returns the recipe. */
export function recipeButtons(name, { use, text, isGood }) {
  const open = button({ text: "Use a recipe", title: TITLE, id: "recipe-use" }, () => {
    const input = make("input", { type: "file", accept: ".recipe", autocomplete: "off" });
    input.addEventListener("change", () => input.files[0] && use(input.files[0]));
    input.click();
  });
  const save = button({ text: "Save the recipe", title: TITLE, id: "recipe-save" }, () => {
    download(new Blob([text(), "\n"], { type: "text/plain" }), `${name.replace(/\.[^.]*$/, "")}.recipe`);
  });
  save.disabled = !isGood;
  return [open, save];
}

/**
 * Returns the tabs of the open file with a recipe. `look(text)` lets the server read the recipe. It fails
 * when a tab of the recipe is not in the file, because the import would leave out its records silently.
 */
export async function tabsWith(file, look) {
  if (file.size > MOST) throw new Error("This file is too large for a recipe. Nothing changed.");
  const { tabs, recipe } = await look(await file.text());
  // Each tab of a recipe has one line with its collection.
  const wanted = recipe.split("\n").filter((line) => line.startsWith("into ")).length;
  if (wanted !== tabs.filter((tab) => tab.recipe).length) {
    throw new Error("This recipe is for a file with other tabs. Nothing changed.");
  }
  return tabs;
}
