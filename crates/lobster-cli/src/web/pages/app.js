import { call, canSignIn, endAll, forget, resume, signIn, signOut } from "./session.js";
import { Scene } from "./scene.js";
import { make, unsaved } from "./ui.js";
import { Workspace } from "./workspace.js";

const app = document.querySelector("#app");
let workspace = null;
/** The picture of a page without data. */
let scene = null;
/** Who was here and where, when a session ended. Only the same person comes back to this place. */
let earlier = null;

/** Replaces everything on the page. `picture` is the scene in the new page. */
function put(element, picture = null) {
  workspace?.stop();
  workspace = null;
  scene?.stop();
  scene = picture;
  document.querySelectorAll("dialog:not(#lost)").forEach((dialog) => dialog.remove());
  app.replaceChildren(element);
}

/** A page without data, in the middle of the window. */
function gate(...children) {
  return make("div", { className: "gate" }, make("div", {}, ...children));
}

export { unsaved };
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
  document.querySelector("dialog.password")?.remove();
  document.body.append(dialog);
  dialog.showModal();
}
addEventListener("lobster-lost", showLost);
addEventListener("lobster-signed-out", ({ detail }) => {
  if (!workspace) return;
  earlier = { name: workspace.name, place: workspace.place };
  // The data leaves the page now, so the person must know what is gone.
  const lost = notSaved();
  endAll();
  const isPlanted = detail.code === "cookies_changed";
  showSignIn((isPlanted ? detail.message : "Your session ended. Sign in again.") + lost);
});

/** Another tab signed in or out. The data here belongs to the last session, so it goes at once. */
addEventListener("lobster-other-tab", ({ detail }) => {
  if (!workspace) return;
  // After a sign-out, the next person must not see where the last one was.
  earlier = detail === "ended" ? { name: workspace.name, place: workspace.place } : null;
  const lost = notSaved();
  if (detail === "started") {
    put(gate(make("p", { role: "status", textContent: `Another tab signed in.${lost}` })));
    start();
    return;
  }
  const message = (detail === "left" ? "You signed out in another tab." : "Your session ended. Sign in again.") + lost;
  // Without the server, no page asks for a password. The data goes in all cases.
  if (document.querySelector("#lost")) put(gate(make("p", { role: "status", textContent: message })));
  else showSignIn(message);
});

function notSaved() {
  return unsaved.size ? ` Not saved: ${[...unsaved].join(", ")}.` : "";
}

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
  const picture = new Scene();
  const form = make(
    "form",
    { className: "sign-in" },
    picture.element,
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
  put(make("div", { className: "gate" }, form), picture);
  name.focus();
}

async function showHome() {
  const { name } = await call("/api/me");
  const next = new Workspace(name, leave, startAgain);
  const place = earlier?.name === name ? earlier.place : null;
  earlier = null;
  put(next.element);
  workspace = next;
  next.load(place);
}

/** A new password ends all sessions of the person, also this one. */
async function startAgain(message) {
  earlier = { name: workspace.name, place: workspace.place };
  await endAll();
  showSignIn(message);
}

/** Signs out. The data leaves the page at once, also when the server does not confirm. */
async function leave() {
  earlier = null;
  put(gate(make("p", { role: "status", textContent: "Signing out" })));
  try {
    await signOut();
    showSignIn();
  } catch (failure) {
    const again = make("button", { id: "again", className: "main", textContent: "Try again" });
    again.addEventListener("click", leave);
    put(gate(
      make("h1", { textContent: "You are not signed out yet" }),
      make("p", { id: "error", role: "alert", textContent: failure.message }),
      make("p", { textContent: "The server did not confirm the sign-out. Keep this page open and try "
        + "again. Without this, the session ends after 30 minutes without a request." }),
      again,
    ));
    again.focus();
  }
}

/** Goes on with the session of this browser, or asks for a sign-in. */
async function start() {
  try {
    if (!canSignIn()) {
      const text = "This browser cannot make the key that protects a session. Use a current Google Chrome.";
      const picture = new Scene();
      put(gate(picture.element, make("h1", { textContent: "LobsterDB" }),
        make("p", { id: "no-key", textContent: text })), picture);
    } else if (await resume()) {
      await showHome();
    } else {
      await forget();
      showSignIn();
    }
  } catch (failure) {
    showSignIn(failure.message);
  }
}

await start();
