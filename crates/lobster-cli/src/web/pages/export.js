// The window that writes records to a file. The server makes the file, with the rights of the person.

import { call, whenConfirmed } from "./session.js";
import { button, make, makeProblem, openExports, showError } from "./ui.js";
import { STEPS } from "./steps.js";

const KINDS = [["xlsx", "Excel"], ["csv", "CSV"], ["json", "JSON"], ["jsonl", "JSON, one record in each line"]];

/** Gives a file to the browser. The browser never opens it as a page. */
export function download(content, name) {
  const address = URL.createObjectURL(content);
  make("a", { href: address, download: name }).click();
  // The browser reads the address after this function ends. The file must not outlive the data of the page.
  const forget = () => URL.revokeObjectURL(address);
  setTimeout(forget, 60_000);
  addEventListener("lobster-cleared", forget, { once: true });
}

/** Exports all rows of a query. `name` is a start for the name of the file. */
export function askExport(query, name) {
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
  const save = make("button", { className: "main", textContent: "Export" });
  const form = make("form", {},
    make("label", { htmlFor: "export-name", textContent: "Name of the file" }), file,
    make("label", { htmlFor: "export-kind", textContent: "Format" }), kind,
    make("details", {}, make("summary", { textContent: "Change the data on its way" }),
      make("label", { htmlFor: "export-steps", textContent: "One step in each line. Your records stay as they are." }), steps,
      make("p", { className: "note" }, "For example ", make("code", { textContent: STEPS.drop.example }), " or ",
        make("code", { textContent: STEPS.rename.example }))),
    confirm, status, problem,
    make("footer", {}, button({ text: "Cancel", look: "quiet" }, () => dialog.close()), save));
  const dialog = make("dialog", { className: "ask form" },
    make("h2", { id: "export-title", textContent: "Export to a file?" }),
    make("p", { className: "note", textContent: "The file has all records of this list that you can see, and it has no password. "
      + "Everybody who gets the file can read it." }),
    make("pre", { className: "code", textContent: query }), form);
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
    const target =`${file.value}.${kind.value}`;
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
      const job = { query, kind: kind.value, name: file.value, steps: lines };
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
