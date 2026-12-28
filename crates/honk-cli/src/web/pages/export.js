// The window that writes records to a file. The server makes the file, with the rights of the person.

import { allowButton } from "./enter.js";
import { call, whenConfirmed } from "./session.js";
import { button, make, makeProblem, openExports, showError } from "./ui.js";
import { STEPS } from "./steps.js";
import { withValues } from "./values.js";

const KINDS = [["xlsx", "Excel"], ["csv", "CSV"], ["json", "JSON"], ["jsonl", "JSON, one record in each line"]];

/**
 * Gives a file to the browser. The browser never opens it as a page. A file with a `life` has no
 * address any more after this signal, or when the page covers its data.
 */
export function download(content, name, life) {
  if (life?.aborted) return;
  const address = URL.createObjectURL(content);
  make("a", { href: address, download: name }).click();
  // The browser reads the address after this function ends. The file must not outlive the data of the page.
  const forget = () => URL.revokeObjectURL(address);
  setTimeout(forget, 60_000);
  addEventListener("honk-cleared", forget, { once: true });
  if (!life) return;
  life.addEventListener("abort", forget, { once: true });
  addEventListener("honk-cover", forget, { once: true });
}

/**
 * Gives the file from `make()` to the browser after the server confirmed the session again, and then runs `done()` in
 * the same moment. Until then, the message at the end of a session counts the chart. `signal` ends with the window, and
 * `life` is for `download`.
 */
export async function giveFile(name, { make, done, signal, life }) {
  const forget = () => openExports.delete(signal);
  openExports.set(signal, "chart");
  // The session can be over. The message about its end counts the files before this timer.
  signal.addEventListener("abort", () => setTimeout(forget), { once: true });
  let content = null;
  try {
    content = await make();
  } catch (error) {
    if (!signal.aborted) forget();
    throw error;
  }
  try {
    await whenConfirmed(() => {
      download(content, name, life);
      done();
    }, signal);
    forget();
  } finally {
    // A window with the message about a dropped file must not hold this file.
    content = null;
  }
}

/** Exports all rows of a query. `name` is a start for the name of the file, and `values` come from `Values.read()`. */
export function askExport(query, name, values = { params: "", zone: "" }) {
  const request = new AbortController();
  const kind = make("select", { id: "export-kind" },
    ...KINDS.map(([value, text]) => make("option", { value, textContent: text })));
  const file = make("input", { id: "export-name", type: "text", value: name, required: true, autocomplete: "off" });
  const steps = make("textarea", { id: "export-steps", className: "code", rows: 3, spellcheck: false, autocomplete: "off" });
  const password = make("input", { id: "export-password", type: "password", autocomplete: "current-password" });
  const confirm = make("div", { hidden: true },
    make("label", { htmlFor: "export-password", textContent: "Your password" }), password);
  const status = make("p", { className: "note" });
  status.setAttribute("role", "status");
  const problem = makeProblem();
  const allow = allowButton((error) => showError(problem, error));
  allow.hidden = true;
  const save = make("button", { className: "main", textContent: "Export" });
  const form = make("form", {},
    make("label", { htmlFor: "export-name", textContent: "Name of the file" }), file,
    make("label", { htmlFor: "export-kind", textContent: "Format" }), kind,
    make("details", {}, make("summary", { textContent: "Change the data on its way" }),
      make("label", { htmlFor: "export-steps", textContent: "One step in each line. Your records stay as they are." }), steps,
      make("p", { className: "note" }, "For example ", make("code", { textContent: STEPS.drop.example }), " or ",
        make("code", { textContent: STEPS.rename.example }))),
    confirm, allow, status, problem,
    make("footer", {}, button({ text: "Cancel", look: "quiet" }, () => dialog.close()), save));
  const dialog = make("dialog", { className: "ask form" },
    make("h2", { id: "export-title", textContent: "Export to a file?" }),
    make("p", { className: "note", textContent: "The file has all records of this list that you can see, and it has no password. "
      + "Everybody who gets the file can read it." }),
    make("pre", { className: "code", textContent: query }),
    ...(values.params ? [make("pre", { className: "code", textContent: values.params })] : []),
    ...(values.zone ? [make("p", { className: "note", textContent: `Time zone: ${values.zone}` })] : []), form);
  dialog.setAttribute("aria-labelledby", "export-title");
  const forget = () => openExports.delete(request.signal);
  dialog.addEventListener("close", () => {
    forget();
    request.abort();
    password.value = "";
    dialog.remove();
  });
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    showError(problem, null);
    save.disabled = true;
    forget();
    const target = `${file.value}.${kind.value}`;
    let isDropped = false;
    try {
      if (!confirm.hidden) {
        const text = password.value;
        password.value = "";
        await call("/api/confirm", { password: text }, request.signal);
        confirm.hidden = true;
        password.required = false;
      }
      status.textContent = "Writing the file";
      const lines = steps.value.split("\n").map((line) => line.trim()).filter(Boolean);
      const job = withValues({ query, kind: kind.value, name: file.value, steps: lines }, values);
      openExports.set(request.signal, "records");
      const content = await call("/api/export", job, request.signal, "blob");
      status.textContent = "The file is ready. The page asks if your session is still good";
      isDropped = true;
      // The event of a closed window comes with the next picture, and a page out of sight has none.
      await whenConfirmed(() => dialog.open && download(content, target), request.signal);
      isDropped = false;
      dialog.close();
    } catch (error) {
      if (request.signal.aborted) return;
      showError(problem, error);
      if (error.code === "password_needed") {
        confirm.hidden = false;
        password.required = true;
        password.focus();
      }
      allow.hidden = error.code !== "home_needed";
    } finally {
      // A dropped file counts as long as its window is open, so the message at an end can still tell about it.
      if (!isDropped || !dialog.open) forget();
      status.textContent = "";
      save.disabled = false;
    }
  });
  document.body.append(dialog);
  dialog.showModal();
}
