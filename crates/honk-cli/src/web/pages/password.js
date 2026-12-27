// The window for a new password. The server checks all rules again.

import { call } from "./session.js";
import { button, make, showError } from "./ui.js";

const LEAST = 12;

function field(id, text, autocomplete) {
  const input = make("input", { id, type: "password", autocomplete, required: true });
  return [make("label", { htmlFor: id, textContent: text }), input];
}

/** `done(message)` follows a change: all sessions of the person are over then. */
export function askNewPassword(name, done) {
  const [oldLabel, old] = field("old-password", "Password now", "current-password");
  const [newLabel, next] = field("new-password", "New password", "new-password");
  const [againLabel, again] = field("again-password", "New password again", "new-password");
  // A password manager needs the name to find the entry that changes.
  const user = make("input", { type: "text", autocomplete: "username", value: name, readOnly: true, hidden: true });
  const problem = make("p", { className: "problem", hidden: true });
  problem.setAttribute("role", "alert");
  const save = make("button", { className: "main", textContent: "Change password" });
  const form = make("form", {}, user, oldLabel, old, newLabel, next,
    make("p", { className: "note", textContent: `At least ${LEAST} characters, and without your name.` }),
    againLabel, again, problem,
    make("footer", {}, button({ text: "Cancel", look: "quiet" }, () => dialog.close()), save));
  const dialog = make("dialog", { className: "ask password" }, make("h2", { id: "password-title", textContent: "Change password" }),
    make("p", { className: "note", textContent: "This signs you out on all browsers. Then you sign in with the new password." }),
    form);
  dialog.setAttribute("aria-labelledby", "password-title");
  dialog.addEventListener("close", () => dialog.remove());
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    showError(problem, null);
    if (next.value !== again.value) {
      showError(problem, { message: "The two new passwords are different." });
      return;
    }
    save.disabled = true;
    try {
      const { complete } = await call("/api/password", { old: old.value, new: next.value });
      const rest = complete ? "" : " The database server did not confirm that the old access is removed. The next sign-in tries it again.";
      await done(`Your password is changed. Sign in with the new one.${rest}`);
    } catch (error) {
      showError(problem, error);
      save.disabled = false;
    } finally {
      for (const input of [old, next, again]) input.value = "";
    }
  });
  document.body.append(dialog);
  dialog.showModal();
}
