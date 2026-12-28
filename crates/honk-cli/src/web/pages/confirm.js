// A window that changes the structure in two steps: a form, and then what the server is going to do.

import { call } from "./session.js";
import { button, isRefused, make, makeProblem, MAYBE_SAVED, Save, showError } from "./ui.js";

/** The definition of a collection as a text. The number of its records is not a part of it. */
function definition(collections, name) {
  const found = collections.find((one) => one.name === name);
  return JSON.stringify({ ...found, count: null });
}

/**
 * Gives a check for a window that replaces a whole list, for example all rules of a field. It throws
 * when the collection is not the one that the window shows, so that no change of another person gets
 * lost. `refresh()` then reads the new one for the next window.
 */
export function sameAs(schema, collection, refresh) {
  const shown = definition(schema.collections, collection);
  return async (signal) => {
    const { collections } = await call("/api/schema", {}, signal);
    if (definition(collections, collection) === shown) return;
    refresh();
    throw Object.assign(new Error(`The structure of ${collection} changed in the meantime. Nothing was saved.`),
      { hint: "Close this window and open it again to see the change." });
  };
}

/**
 * Gives a check for a window that only adds to a collection. It throws when the name now belongs to
 * another collection or to none, for example after a rename. New fields of other people don't matter.
 */
export function stillThere(schema, collection, refresh) {
  const shown = schema.fields(collection);
  return async (signal) => {
    const { collections } = await call("/api/schema", {}, signal);
    const found = collections.find(({ name }) => name === collection);
    const has = (field) => found.fields.some(({ name, type }) => name === field.name && type === field.type);
    if (found && shown.every(has)) return;
    refresh();
    throw Object.assign(new Error(found
      ? `The fields of ${collection} changed in the meantime. Nothing was saved.`
      : `The collection ${collection} is not there any more. It can have another name now. Nothing was saved.`),
    { hint: "Close this window and look at the list of collections." });
  };
}

const CHANGED = { message: "This changed in the meantime. Nothing was saved.", hint: "You see how it is now. Look at it again before you save." };

/**
 * Opens the window. `parts` is the form, and `changes()` makes the changes from it. After the server
 * checked them, `describe(changes, answer, allow)` gives the elements that show them. `answer` is the
 * one of the dry run, and `allow(false)` keeps the save off until `allow(true)`. `check(signal)` can stop
 * both steps. `done(changes)` follows after the save. `name(changes)` names the save in the message after
 * a session that ended before the answer.
 *
 * With `isRepeated`, the save starts with another dry run, and a new answer is shown before anything is
 * saved. `agreed(changes)` adds what the person agreed to. `explain(error, changes)` can give an error
 * other words.
 */
export function askInSteps({ id, title, action, parts, changes, describe, name, check = () => {}, done,
  isRepeated = false, agreed = (list) => list, explain = (error) => error }) {
  const request = new AbortController();
  const { signal } = request;
  let isSaving = false;
  let sent = null;
  const preview = (list) => call("/api/write", { changes: list, dry_run: true }, signal);
  const problem = makeProblem();
  const next = make("button", { className: "main", id: `${id}-check`, textContent: "Next" });
  const form = make("form", {}, ...parts,
    make("footer", {}, button({ text: "Cancel", look: "quiet" }, () => dialog.close()), next));
  const summary = make("div", { hidden: true });
  const dialog = make("dialog", { className: "ask form wide" }, make("h2", { id: `${id}-title`, textContent: title }), form, summary, problem);
  dialog.setAttribute("aria-labelledby", `${id}-title`);
  // The person must see the answer of a save.
  dialog.addEventListener("cancel", (event) => isSaving && event.preventDefault());
  dialog.addEventListener("close", () => {
    sent?.stop();
    request.abort();
    dialog.remove();
  });

  const show = async (list, answer, reason = null) => {
    /** A save is on its way, or nobody knows its result. */
    let isBlocked = false;
    let isAllowed = true;
    const update = () => (save.disabled = isBlocked || !isAllowed);
    const back = button({ text: "Back", look: "quiet" }, () => {
      showError(problem, null);
      summary.hidden = true;
      form.hidden = false;
      form.querySelector("input, textarea, select")?.focus();
    });
    const save = button({ text: action, look: "main", id: `${id}-save` }, async () => {
      back.disabled = isBlocked = true;
      update();
      showError(problem, null);
      let isSent = false;
      try {
        await check(signal);
        if (isRepeated) {
          const now = await preview(list);
          if (JSON.stringify(now) !== JSON.stringify(answer)) {
            await show(list, now, CHANGED);
            return;
          }
        }
        // The window can be closed before its `close` event comes, which Chrome sends with the next frame.
        if (signal.aborted || !dialog.open) return;
        isSent = isSaving = true;
        sent?.stop();
        sent = new Save(name(list));
        // Exactly the changes that the person saw.
        await sent.run(() => call("/api/write", { changes: agreed(list) }, signal));
      } catch (error) {
        if (signal.aborted) return;
        isSaving = false;
        let failure = error;
        // A role came after the dry run. Only the person can agree to it, so the same request does not go out again.
        if (isRepeated && error.code === "roles_can_use") {
          try {
            await show(list, await preview(list), CHANGED);
            return;
          } catch (next) {
            if (signal.aborted) return;
            failure = next;
          }
        }
        back.disabled = false;
        isBlocked = isSent && !isRefused(error);
        update();
        showError(problem, explain(failure, list));
        if (isBlocked) problem.append(make("span", { textContent: MAYBE_SAVED }));
        return;
      }
      dialog.close();
      done(list);
    });
    const elements = await describe(list, answer, (isYes) => {
      isAllowed = isYes;
      update();
    });
    if (signal.aborted) return;
    summary.replaceChildren(...elements, make("footer", {}, back, save));
    showError(problem, reason);
    form.hidden = true;
    summary.hidden = false;
    (save.disabled ? summary.querySelector("input") : save)?.focus();
  };

  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    showError(problem, null);
    next.disabled = true;
    let list = [];
    try {
      list = changes();
      await check(signal);
      await show(list, await preview(list));
    } catch (error) {
      if (!signal.aborted) showError(problem, explain(error, list));
    } finally {
      next.disabled = false;
    }
  });
  document.body.append(dialog);
  dialog.showModal();
  return { signal, problem };
}
