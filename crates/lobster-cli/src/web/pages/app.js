import { call, canSignIn, forget, resume, signIn, signOut } from "./session.js";

const app = document.querySelector("#app");

/** Makes an element. A text always stays a text: nothing here reads HTML. */
function make(name, values = {}, ...children) {
  const element = Object.assign(document.createElement(name), values);
  element.append(...children);
  return element;
}

/** The names of the edits that are not saved. An editor adds its edit, and removes it later. */
export const unsaved = new Set();
addEventListener("beforeunload", (event) => {
  if (unsaved.size) event.preventDefault();
});

/** Covers the page after the server is gone. It never asks for a password: another program can
 * have the port now. The page behind it stays, so that a person can copy an edit. */
function showLost({ detail }) {
  const parts = [
    make("h1", { id: "lost-title", textContent: "LobsterDB has stopped" }),
    make("p", { textContent: "This page has no connection to lobster web any more." }),
    make("p", { textContent: "Start lobster web again, and open the address that it prints. "
      + "This page cannot continue. Do not enter your password here." }),
  ];
  if (detail.wasWrite) {
    parts.push(make("p", { textContent: "The last change did not get an answer. Look at the data "
      + "before you make it again: it can be saved." }));
  }
  if (unsaved.size) {
    const list = [...unsaved].map((name) => make("li", { textContent: name }));
    parts.push(make("p", { textContent: "Not saved:" }), make("ul", { id: "unsaved" }, ...list));
  }
  const close = make("button", { textContent: "Show the page behind" });
  const dialog = make("dialog", { id: "lost" }, ...parts, close);
  dialog.setAttribute("aria-labelledby", "lost-title");
  close.addEventListener("click", () => dialog.close());
  document.querySelector("#name")?.closest("form").remove();
  document.body.append(dialog);
  dialog.showModal();
}
addEventListener("lobster-lost", showLost);

function showSignIn(message = "") {
  if (document.querySelector("#lost")) return;
  const name = make("input", { id: "name", autocomplete: "username", required: true });
  const password = make("input", {
    id: "password",
    type: "password",
    autocomplete: "current-password",
    required: true,
  });
  const error = make("p", { id: "error", role: "alert", textContent: message });
  const button = make("button", { textContent: "Sign in" });
  const form = make(
    "form",
    {},
    make("h1", { textContent: "LobsterDB" }),
    make("label", { htmlFor: "name", textContent: "Name" }),
    name,
    make("label", { htmlFor: "password", textContent: "Password" }),
    password,
    error,
    button,
  );
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    button.disabled = true;
    error.textContent = "";
    try {
      await signIn(name.value, password.value);
      await showHome();
    } catch (failure) {
      error.textContent = failure.message;
      button.disabled = false;
    } finally {
      password.value = "";
    }
  });
  app.replaceChildren(form);
  name.focus();
}

async function showHome() {
  const { name } = await call("/api/me");
  const button = make("button", { id: "sign-out", textContent: "Sign out" });
  button.addEventListener("click", leave);
  app.replaceChildren(make("p", { id: "who", textContent: `Signed in as ${name}` }), button);
}

/** Signs out. The data leaves the page at once, also when the server does not confirm. */
async function leave() {
  app.replaceChildren(make("p", { role: "status", textContent: "Signing out" }));
  try {
    await signOut();
    showSignIn();
  } catch (failure) {
    const again = make("button", { id: "again", textContent: "Try again" });
    again.addEventListener("click", leave);
    app.replaceChildren(
      make("h1", { textContent: "You are not signed out yet" }),
      make("p", { id: "error", role: "alert", textContent: failure.message }),
      make("p", { textContent: "The server did not confirm the sign-out. Keep this page open and try "
        + "again. Without this, the session ends after 30 minutes without a request." }),
      again,
    );
    again.focus();
  }
}

try {
  if (!canSignIn()) {
    const text = "This browser cannot make the key that protects a session. Use a current Google Chrome.";
    app.replaceChildren(make("h1", { textContent: "LobsterDB" }), make("p", { id: "no-key", textContent: text }));
  } else if (await resume()) {
    await showHome();
  } else {
    await forget();
    showSignIn();
  }
} catch (failure) {
  showSignIn(failure.message);
}
