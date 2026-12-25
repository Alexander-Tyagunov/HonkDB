// Import a file: the tabs, the steps for each of them, a preview, a check, and then the save.
//
// The browser keeps the file and sends it with each step. The server stores nothing before the save.

import { button, HALF_SAVED, make, makeProblem, NO_ANSWER, plural, separated, showError, unsaved } from "./ui.js";
import { STEPS, TYPES } from "./steps.js";
import { isStop, nameOf, recipeButtons, Sender, Sheet, tabsWith } from "./recipe.js";

const MOST = 64 * 2 ** 20;
const KINDS = ".xlsx,.xlsm,.xls,.csv,.tsv,.txt,.json,.jsonl,.ndjson";

export class Import {
  #file = null;
  /** What a save did, for the label. It is empty when nothing is saved. */
  #state = "";
  #sheets = [];
  #open = 0;
  #isRunning = false;
  #isOld = false;
  /** The server cannot read the recipe, so the preview is from an earlier one. */
  #isWrong = false;
  /** The number of an added step that still has the names of the example. */
  #added = null;
  #pressed = Promise.resolve();
  #isStopped = false;
  /** The person stopped the preview, so it does not show the last change. */
  #isCancelled = false;
  #sender = new Sender();
  /** The rows before the steps, in place of the result. */
  #isRaw = false;

  constructor(schema, go) {
    this.schema = schema;
    this.go = go;
    this.problem = makeProblem();
    this.status = make("p", { className: "note", id: "import-status" });
    this.status.setAttribute("role", "status");
    this.cancel = button({ text: "Cancel", look: "quiet", id: "import-cancel" }, () => this.#sender.stop());
    this.cancel.hidden = true;
    this.area = make("div");
    this.element = make("section", { className: "import" }, this.status, this.cancel, this.problem, this.area);
    // A new drawing between press and release would take the button away from the pointer.
    this.element.addEventListener("pointerdown", () => {
      // Only one of the two comes. A listener that stays would keep the rows after the end of the session.
      const over = new AbortController();
      this.#pressed = new Promise((done) => {
        for (const name of ["pointerup", "pointercancel"]) {
          addEventListener(name, () => (over.abort(), setTimeout(done)), { signal: over.signal });
        }
      });
    });
    this.#drawStart();
  }

  get place() {
    return { screen: "import" };
  }

  stop() {
    this.#isStopped = true;
    this.#sender.stop();
    if (this.#file) unsaved.delete(this.#label);
  }

  /** Shows what the server does now, with a way to stop it. Without a text, it does nothing. */
  #show(text) {
    this.status.textContent = text;
    this.cancel.hidden = !text;
  }

  get #label() {
    return `The import of ${this.#file.name}${this.#state}`;
  }

  /** The page after the end of a session gets no answer to a save any more. The label tells it what can be saved. */
  #mark(state) {
    unsaved.delete(this.#label);
    this.#state = state;
    unsaved.add(this.#label);
  }

  #drawStart() {
    const input = make("input", { type: "file", id: "file", accept: KINDS, autocomplete: "off" });
    const area = make("label", { className: "drop", htmlFor: "file" },
      make("strong", { textContent: "Drop a file here, or choose one" }),
      make("span", { className: "note", textContent: "Excel, CSV or JSON, up to 64 MiB. You see each tab before anything is saved." }), input);
    input.addEventListener("change", () => input.files[0] && this.#read(input.files[0]));
    area.addEventListener("dragover", (event) => {
      event.preventDefault();
      area.classList.add("over");
    });
    area.addEventListener("dragleave", () => area.classList.remove("over"));
    area.addEventListener("drop", (event) => {
      event.preventDefault();
      area.classList.remove("over");
      const [file] = event.dataTransfer.files;
      if (file) this.#read(file);
    });
    this.area.replaceChildren(area);
  }

  #send(act, recipe) {
    return this.#sender.send(this.#file, act, recipe);
  }

  async #read(file) {
    showError(this.problem, null);
    if (file.size > MOST) {
      showError(this.problem, { message: "This file is larger than 64 MiB.", hint: "Split it, or use the lobster import command." });
      return;
    }
    this.#file = file;
    this.#isWrong = false;
    this.#added = null;
    this.#show(`Reading ${file.name}`);
    this.element.setAttribute("aria-busy", "true");
    try {
      const { tabs, notes, offers } = await this.#send("look", null);
      if (this.#isStopped) return;
      this.#sheets = tabs.map((tab) => new Sheet(tab));
      for (const sheet of this.#sheets) {
        // The suggestions for a file with one tab do not name it.
        const isFor = ({ tab }) => tab === sheet.name || tabs.length === 1;
        sheet.notes = notes.filter(isFor).map(({ text }) => text);
        sheet.offers = offers.filter(isFor);
      }
      this.#open = Math.max(0, this.#sheets.findIndex(({ isUsed }) => isUsed));
      unsaved.add(this.#label);
      this.#draw();
    } catch (error) {
      if (!this.#isStopped && !isStop(error)) showError(this.problem, error);
    } finally {
      // A second file can be here before the first one is ready.
      if (this.#file === file) {
        this.#show("");
        this.element.removeAttribute("aria-busy");
      }
    }
  }

  /** Takes the tabs, steps and links from a recipe. After an error, the import stays as it was. */
  async #useRecipe(source) {
    // A preview that runs would change the tabs of the recipe.
    if (this.#isRunning) return showError(this.problem, { message: "The preview is not ready yet. Try again in a moment." });
    this.#isRunning = this.area.inert = true;
    this.#show(`Reading ${source.name}`);
    let failure = null;
    try {
      const tabs = await tabsWith(source, (text) => this.#send("look", text));
      this.#sheets = tabs.map((tab) => new Sheet(tab));
      this.#open = this.#sheets.findIndex(({ isUsed }) => isUsed);
      this.#isWrong = false;
      this.#added = null;
      this.#isCancelled = false;
    } catch (error) {
      failure = isStop(error) ? null : error;
    }
    this.#isRunning = this.area.inert = false;
    this.#show("");
    if (this.#isStopped) return undefined;
    showError(this.problem, failure);
    return this.#draw();
  }

  get #recipe() {
    const used = this.#sheets.filter(({ isUsed }) => isUsed);
    return used.map((sheet) => sheet.lines(this.#sheets.length === 1)).join("\n\n");
  }

  /** Reads the preview again after a change. A change stops the preview of the one before it. */
  async #refresh() {
    this.#isOld = true;
    this.#isCancelled = false;
    this.#added = null;
    const check = document.getElementById("import-check");
    if (check) check.disabled = true;
    if (this.#isRunning) {
      // While a recipe comes in, the screen takes no change.
      if (!this.area.inert) this.#sender.stop();
      return;
    }
    this.#isRunning = true;
    while (this.#isOld && this.#file && !this.#isStopped) {
      this.#isOld = false;
      const recipe = this.#recipe;
      if (!recipe) break;
      this.#show("Reading the preview again");
      try {
        const { tabs } = await this.#send("look", recipe);
        if (this.#isOld || !this.#file) continue;
        tabs.forEach(({ table, header, limits = [] }, i) => Object.assign(this.#sheets[i], { table, limits, found: header }));
        this.#isWrong = false;
        showError(this.problem, null);
      } catch (error) {
        if (this.#isStopped || this.#isOld || !this.#file) continue;
        this.#isWrong = true;
        this.#isCancelled = isStop(error);
        showError(this.problem, this.#isCancelled ? null : error);
      }
      await this.#pressed;
    }
    this.#isRunning = false;
    this.#show("");
    if (!this.#isStopped && this.#file) this.#draw();
  }

  /** Shows a click at once, and then the new preview. */
  #change() {
    this.#draw();
    this.#refresh();
  }

  #draw() {
    const active = document.activeElement?.id;
    const sheet = this.#sheets[this.#open];
    const list = make("ul", { className: "sheets" }, ...this.#sheets.map((one, i) => {
      // Before the first preview, only the place of the names is known.
      const count = one.table?.count ?? Math.max(0, one.rows - (one.header ?? one.found ?? 0));
      const goal = one.isUsed ? `to ${one.into}` : "not imported";
      const entry = make("button", { type: "button", id: `sheet-${i}` }, make("strong", { textContent: one.name }),
        make("span", { className: "note", textContent: `${plural(count, "row")}, ${goal}` }));
      if (i === this.#open) entry.setAttribute("aria-current", "true");
      if (one.isUsed && (one.table?.error || one.limits.some(({ stops }) => stops))) entry.append(make("span", { className: "problem", textContent: "Needs a change" }));
      entry.addEventListener("click", () => {
        this.#open = i;
        this.#draw();
      });
      return make("li", {}, entry);
    }));
    const used = this.#sheets.filter(({ isUsed }) => isUsed);
    const next = button({ text: "Check the import", look: "main", id: "import-check" }, () => this.#check(next));
    next.disabled = !used.length || this.#isRunning || this.#isWrong || this.#added !== null || used.some(({ table, limits }) => !table || table.error || limits.some(({ stops }) => stops));
    const other = button({ text: "Another file", look: "quiet" }, () => {
      this.#forget();
      showError(this.problem, null);
      this.#drawStart();
    });
    const recipe = recipeButtons(this.#file.name, { use: (file) => this.#useRecipe(file), text: () => this.#recipe,
      isGood: used.length && !this.#isWrong && this.#added === null });
    this.area.replaceChildren(
      make("div", { className: "head" }, make("p", {}, make("strong", { textContent: this.#file.name }),
        ` has ${plural(this.#sheets.length, "tab")}. Nothing is saved yet.`), make("div", { className: "tools" }, ...recipe, other, next)),
      ...(this.#isCancelled ? [make("p", { className: "note", id: "import-cancelled" }, "You stopped the preview, so it does not show your last change. ",
        button({ text: "Read the preview again", look: "quiet" }, () => this.#refresh()))] : []),
      make("div", { className: "sheet-split" }, list, this.#drawSheet(sheet)));
    if (active) document.getElementById(active)?.focus();
  }

  #drawSheet(sheet) {
    const use = make("input", { type: "checkbox", id: "use", checked: sheet.isUsed });
    use.addEventListener("change", () => {
      sheet.isUsed = use.checked;
      this.#change();
    });
    const parts = [make("label", { className: "check" }, use, "Import this tab")];
    if (sheet.isUsed) parts.push(...this.#drawGoal(sheet), ...this.#drawLimits(sheet), ...this.#drawSteps(sheet));
    parts.push(this.#drawTable(sheet));
    return make("div", { className: "sheet" }, ...parts);
  }

  #drawGoal(sheet) {
    const names = new Set(this.schema.collections.map(({ name }) => name));
    const into = make("input", { type: "text", id: "into", value: sheet.into, autocomplete: "off", spellcheck: false });
    into.setAttribute("list", "collections");
    into.addEventListener("change", () => {
      sheet.into = into.value.trim() || nameOf(sheet.name);
      this.#refresh();
    });
    const header = make("input", { type: "number", id: "header", min: 1, value: sheet.header ?? sheet.found });
    header.addEventListener("change", () => {
      sheet.header = Math.max(1, Math.trunc(Number(header.value)) || 1);
      this.#refresh();
    });
    const columns = sheet.table?.columns ?? [];
    const key = make("select", { id: "update-by" }, make("option", { value: "", textContent: "Always add new records" }),
      ...columns.map(({ name }) => make("option", { value: name, textContent: `Change the record with the same ${name}` })));
    if (sheet.updateBy && !columns.some(({ name }) => name === sheet.updateBy)) {
      key.append(make("option", { value: sheet.updateBy, textContent: sheet.updateBy }));
    }
    key.value = sheet.updateBy;
    key.addEventListener("change", () => {
      sheet.updateBy = key.value;
      this.#refresh();
    });
    const isKnown = names.has(sheet.into);
    return [
      make("div", { className: "goal" },
        make("label", {}, "Goes to the collection", into),
        make("label", {}, "Row with the names", header),
        make("label", {}, "When a record is there already", key),
        make("datalist", { id: "collections" }, ...[...names].map((value) => make("option", { value })))),
      make("p", { className: "note", textContent: isKnown
        ? `${sheet.into} is in your database. Its records stay, and these come in addition.`
        : this.schema.caller.database_role ? `There is no collection ${sheet.into}.` : `${sheet.into} is a new collection. The import makes it.` }),
    ];
  }

  /** What this account cannot do, and the way without it. */
  #drawLimits(sheet) {
    return sheet.limits.map(({ text, column, stops }) => {
      const box = make("div", { className: "offer limit" }, make("span", { className: stops ? "problem" : "", textContent: text }));
      if (column) {
        box.append(button({ text: `Leave out ${column}`, look: "quiet" }, () => {
          sheet.leaveOut(column);
          this.#change();
        }));
      }
      return box;
    });
  }

  #drawSteps(sheet) {
    const line = (step, i) => {
      const input = make("input", { type: "text", id: `step-${i}`, className: "code", value: step, autocomplete: "off", spellcheck: false });
      input.setAttribute("aria-label", `Step ${i + 1}`);
      input.title = STEPS[step.split(" ")[0]]?.text ?? "";
      input.addEventListener("change", () => {
        sheet.steps[i] = input.value;
        this.#refresh();
      });
      input.addEventListener("blur", () => this.#added === i && this.#refresh());
      return make("li", {}, input, button({ name: "close", title: `Remove step ${i + 1}` }, () => {
        sheet.steps.splice(i, 1);
        this.#change();
      }));
    };
    const add = make("select", { id: "add-step" }, make("option", { value: "", textContent: "Add a step" }),
      ...Object.entries(STEPS).map(([name, { text }]) => make("option", { value: name, textContent: `${name}: ${text}` })));
    add.addEventListener("change", () => {
      sheet.steps.push(STEPS[add.value].example);
      const last = sheet.steps.length - 1;
      // An example has other names, so the person changes it before the preview reads it.
      if (add.value === "trim") return this.#change();
      this.#added = last;
      this.#draw();
      return document.getElementById(`step-${last}`).select();
    });
    const links = sheet.links.map((link, i) => make("li", {}, make("code", { textContent: link }),
      button({ name: "close", title: `Remove link ${i + 1}` }, () => {
        sheet.links.splice(i, 1);
        this.#change();
      })));
    const parts = [make("h3", { textContent: "Steps" }),
      make("ol", { className: "steps" }, ...sheet.steps.map(line), make("li", {}, add))];
    if (links.length) {
      parts.push(make("h3", { textContent: "Links to other records" }), make("ul", { className: "steps" }, ...links));
    }
    for (const text of sheet.notes ?? []) parts.push(make("p", { className: "note", textContent: text }));
    for (const offer of sheet.offers ?? []) {
      const accept = button({ text: "Change to a number", look: "quiet" }, () => {
        sheet.offers = sheet.offers.filter((one) => one !== offer);
        sheet.steps.push(offer.step);
        this.#change();
      });
      const text = `All values of ${offer.column} are whole numbers, and the file has them as text. Keep them as text if they are codes.`;
      parts.push(make("div", { className: "offer" }, make("span", { textContent: text }), accept));
    }
    return parts;
  }

  #drawTable(sheet) {
    const { table } = sheet;
    const isResult = sheet.isUsed && table && !this.#isRaw;
    const choose = (text, isRaw) => {
      const entry = button({ text }, () => {
        this.#isRaw = isRaw;
        this.#draw();
      });
      entry.setAttribute("aria-pressed", String(this.#isRaw === isRaw));
      return entry;
    };
    const place = make("div", { className: "sheet-table" });
    if (sheet.isUsed) {
      const tabs = make("div", { className: "tabs" }, choose("After the steps", false), choose("As in the file", true));
      tabs.setAttribute("role", "group");
      tabs.setAttribute("aria-label", "Preview");
      place.append(tabs);
    }
    if (isResult && table.error) {
      const problem = makeProblem();
      showError(problem, table.error);
      place.append(problem);
      return place;
    }
    const cells = (row, name) => row.map((cell) => make(name, { textContent: cell ?? "" }));
    const rows = isResult ? table.rows : sheet.first;
    const head = isResult ? [make("tr", {}, ...table.columns.map((column) => this.#drawColumn(sheet, column)))] : [];
    const body = rows.map((row, i) => {
      const line = make("tr", {}, ...cells(row, "td"));
      if (!isResult && i + 1 === (sheet.header ?? sheet.found)) line.className = "names";
      return line;
    });
    // The rows of the file include the names and what is above them.
    const text = isResult ? `The first ${rows.length} of ${plural(table.count, "row")}.`
      : `The first ${plural(rows.length, "row")} of the file, with the names.`;
    const shown = make("div", { className: "scroll", tabIndex: 0 },
      make("table", {}, make("thead", {}, ...head), make("tbody", {}, ...body)));
    shown.setAttribute("role", "region");
    shown.setAttribute("aria-label", `Preview of ${sheet.name}`);
    place.append(shown, make("p", { className: "note", textContent: text }));
    return place;
  }

  /** The name and the type of a column. A field that exists already keeps its type. */
  #drawColumn(sheet, { name, field, type, is_missing: isMissing }) {
    const head = make("th", {}, make("span", { textContent: field }));
    const isFree = sheet.table.is_new || isMissing;
    const isKnown = TYPES.some(([value]) => value === type);
    if (!isFree || type === "id" || type.startsWith("link ")) {
      head.append(make("span", { className: "note", textContent: type }));
      return head;
    }
    const select = make("select", { id: `type-${name}` }, ...TYPES.map(([value, text]) => make("option", { value, textContent: text })));
    if (!isKnown) select.append(make("option", { value: type, textContent: type }));
    select.setAttribute("aria-label", `Type of ${field}`);
    select.value = type;
    select.addEventListener("change", () => {
      sheet.cast(name, select.value);
      this.#refresh();
    });
    head.append(select);
    return head;
  }

  /** Lets the server check all records, and asks before the save. */
  async #check(next) {
    next.disabled = true;
    showError(this.problem, null);
    this.#show("Checking all records. Nothing is saved yet.");
    // The save must use exactly what the person saw in the check.
    const recipe = this.#recipe;
    try {
      const answer = await this.#send("check", recipe);
      if (!this.#isStopped) this.#ask(recipe, answer);
    } catch (error) {
      if (!this.#isStopped && !isStop(error)) showError(this.problem, error);
    } finally {
      // A change during the check started a new preview, which has its own text and button.
      if (!this.#isRunning) {
        this.#show("");
        next.disabled = false;
      }
    }
  }

  #ask(recipe, { summary, is_complete: isComplete }) {
    const { inserted, updated, tabs } = summary;
    const isNew = new Set(summary.new);
    const problem = makeProblem();
    const cancel = button({ text: "Cancel", look: "quiet" }, () => dialog.close());
    const save = button({ text: `Save ${plural(inserted + updated, "record")}`, look: "main", id: "import-save" }, async () => {
      save.disabled = cancel.disabled = true;
      problem.hidden = true;
      this.#mark(` (${NO_ANSWER}, so all or a part of it can be saved)`);
      try {
        await this.#send("save", recipe);
      } catch (error) {
        // The session is over, and the next page told about this import already.
        if (this.#isStopped) return;
        if (error.code === "half_saved") {
          dialog.close();
          this.#stopHalf(error, summary);
          return;
        }
        cancel.disabled = false;
        showError(problem, error);
        // The server can have saved it before the error, so the button must not send it again.
        if (error.status !== 0 && error.status < 500) {
          save.disabled = false;
          this.#mark("");
        } else problem.append(make("span", { textContent: "Look at the records before you try again: they can be saved." }));
        return;
      }
      dialog.close();
      this.#finish(summary);
    });
    const list = tabs.map(({ into, records }) => make("li", {
      textContent: `${plural(records, "record")} to ${into}${isNew.has(into) ? ", a new collection" : ""}` }));
    const text = `${plural(inserted, "new record")}, and ${plural(updated, "changed record")}. History shows this import as one change, and you can take it back there.`;
    const dialog = make("dialog", { className: "ask" }, make("h2", { id: "ask-title", textContent: "Save this import?" }),
      make("ul", {}, ...list), make("p", { className: "note", textContent: isNew.size
        ? `${plural(inserted, "new record")}, and ${plural(updated, "changed record")}. An import with a new collection cannot be taken back in History.` : text }));
    if (!isComplete) {
      dialog.append(make("p", { textContent: "The import is large, so the server checked only the new collections. It checks the records during the save. "
        + "If one is wrong, it saves none of them, and the new collections stay empty." }));
    }
    dialog.append(problem, make("footer", {}, cancel, save));
    dialog.setAttribute("aria-labelledby", "ask-title");
    dialog.addEventListener("cancel", (event) => cancel.disabled && event.preventDefault());
    dialog.addEventListener("close", () => dialog.remove());
    document.body.append(dialog);
    dialog.showModal();
    cancel.focus();
  }

  /** The server saved the new collections, and not the records, or nobody knows. The same save must not
   * go out again, so the person starts with a new look at the file and at what is there now. */
  #stopHalf(error, summary) {
    const isKnown = error.status < 500 || error.status === 503;
    this.#mark(` (${HALF_SAVED}, ${isKnown ? "without" : "and perhaps"} its records)`);
    const problem = makeProblem();
    this.area.replaceChildren(make("div", { className: "examples", id: "import-half" },
      make("h2", { textContent: "The import stopped after its first step" }), problem,
      ...summary.new.map((name) => button({ name: "layers", text: `Open ${name}`, look: "quiet" }, () => this.go.browse(name))),
      button({ name: "import", text: "Start again" }, () => {
        this.#forget();
        this.#drawStart();
      })));
    showError(problem, error);
    this.go.changed();
  }

  #forget() {
    this.#sender.stop();
    this.#isCancelled = false;
    unsaved.delete(this.#label);
    this.#file = null;
    this.#state = "";
    this.#sheets = [];
  }

  #finish({ inserted, updated, tabs }) {
    this.#forget();
    const names = [...new Set(tabs.map(({ into }) => into))];
    this.area.replaceChildren(make("div", { className: "examples", id: "import-done" },
      make("h2", { textContent: `Saved ${separated(inserted)} new and ${separated(updated)} changed records` }),
      ...names.map((name) => button({ name: "layers", text: `Open ${name}`, look: "quiet" }, () => this.go.browse(name))),
      button({ name: "import", text: "Import another file" }, () => this.#drawStart())));
    this.go.changed();
  }
}
