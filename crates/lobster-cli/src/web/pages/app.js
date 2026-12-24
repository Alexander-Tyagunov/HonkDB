import { call, canSignIn, cover, endAll, forget, isSeen, resume, signIn, signOut, uncover } from "./session.js";
import { Scene } from "./scene.js";
import { make, unsaved } from "./ui.js";
import { Workspace } from "./workspace.js";

const app = document.querySelector("#app");
let workspace = null;
/** The picture of a page without data. */
let scene = null;
/** Who was here and where, when the time of a session was over. The text of a query can have data, so
 * no page shows it. Only the same person comes back to this place, and each other end deletes it. */
let earlier = null;

/** Replaces everything on the page. */
function put(element) {
  workspace?.stop();
  workspace = null;
  scene?.stop();
  scene = null;
  document.querySelectorAll("dialog:not(#lost, #cover)").forEach((dialog) => dialog.remove());
  // A chart hides its last value, and leaves it in the page.
  document.querySelectorAll(".tip").forEach((tip) => {
    tip.replaceChildren();
    tip.remove();
  });
  dispatchEvent(new CustomEvent("lobster-cleared"));
  app.replaceChildren(element);
}

/** Shows a page without data. `picture` is the scene in it. */
function putEmpty(element, picture = null) {
  put(element);
  scene = picture;
  uncover();
}

/** A page without data, in the middle of the window. */
function gate(...children) {
  return make("div", { className: "gate" }, make("div", {}, ...children));
}

const coverText = make("p", {});
coverText.setAttribute("role", "status");
const curtain = make("dialog", { id: "cover" }, coverText);
curtain.setAttribute("closedby", "none");
curtain.setAttribute("aria-label", "LobsterDB");
curtain.addEventListener("cancel", (event) => event.preventDefault());

/** As a modal window, the cover takes the focus, and gives it back at its end. The style sheet hides
 * all the rest, also from a screen reader and from the search of the browser. */
addEventListener("lobster-cover", ({ detail }) => {
  const { classList } = document.documentElement;
  if (detail === null) {
    // An element that is hidden cannot get the focus back.
    classList.remove("covered");
    curtain.close();
    curtain.remove();
    return;
  }
  if (coverText.textContent !== detail) coverText.textContent = detail;
  if (!curtain.isConnected) document.body.append(curtain);
  if (!curtain.open) curtain.showModal();
  classList.add("covered");
});

export { unsaved };
addEventListener("beforeunload", (event) => {
  if (unsaved.size) event.preventDefault();
});

/** Covers the page after the server is gone. It never asks for a password: another program can
 * have the port now. The page behind it stays for some time, so that a person can copy an edit. */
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
  parts.push(make("p", { className: "behind", textContent: "You can still read the page behind this message. "
    + "Its data goes away when you leave this tab, and at the latest after 30 minutes." }));
  const close = make("button", { className: "behind", textContent: "Show the page behind" });
  const dialog = make("dialog", { id: "lost" }, ...parts, close);
  dialog.setAttribute("aria-labelledby", "lost-title");
  close.addEventListener("click", () => dialog.close());
  document.querySelector("#name")?.closest("form").remove();
  document.querySelector("dialog.password")?.remove();
  document.body.append(dialog);
  dialog.showModal();
}
addEventListener("lobster-lost", showLost);

/** Nobody confirmed the session for too long. The data goes, and a person can ask again. */
addEventListener("lobster-unconfirmed", () => {
  if (!workspace) return uncover();
  earlier = { name: workspace.name, place: workspace.place };
  const lost = notSaved();
  if (document.querySelector("#lost")) {
    document.querySelectorAll("#lost .behind").forEach((part) => part.remove());
    putEmpty(gate(make("p", { role: "status", textContent: `This page has no data any more.${lost}` })));
  } else {
    askAgain(`The server did not confirm your session, so the data left this page.${lost}`);
  }
});

function askAgain(message) {
  const again = make("button", { id: "again", className: "main", textContent: "Try again" });
  again.addEventListener("click", () => {
    again.disabled = true;
    start();
  });
  putEmpty(gate(make("h1", { textContent: "LobsterDB does not answer" }),
    make("p", { id: "error", role: "alert", textContent: message }), again));
  again.focus();
}

addEventListener("lobster-signed-out", ({ detail }) => {
  if (!workspace) return uncover();
  const { error, isByTime } = detail;
  earlier = isByTime ? { name: workspace.name, place: workspace.place } : null;
  // The data leaves the page now, so the person must know what is gone.
  const lost = notSaved();
  endAll(isByTime);
  const isPlanted = error.code === "cookies_changed";
  showSignIn((isPlanted ? error.message : "Your session ended. Sign in again.") + lost);
});

/** Another tab signed in or out. The data here belongs to the last session, so it goes at once. */
addEventListener("lobster-other-tab", ({ detail }) => {
  // After a sign-out, the next person must not see where the last one was.
  if (detail !== "expired") earlier = null;
  if (!workspace) return uncover();
  if (detail === "expired") earlier = { name: workspace.name, place: workspace.place };
  const lost = notSaved();
  if (detail === "started") {
    putEmpty(gate(make("p", { role: "status", textContent: `Another tab signed in.${lost}` })));
    start();
    return;
  }
  const message = (detail === "left" ? "You signed out in another tab." : "Your session ended. Sign in again.") + lost;
  // Without the server, no page asks for a password. The data goes in all cases.
  if (document.querySelector("#lost")) putEmpty(gate(make("p", { role: "status", textContent: message })));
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
  putEmpty(make("div", { className: "gate" }, form), picture);
  name.focus();
}

async function showHome() {
  const { name } = await call("/api/me");
  const next = new Workspace(name, leave, startAgain);
  const place = earlier?.name === name ? earlier.place : null;
  earlier = null;
  put(next.element);
  workspace = next;
  // A tab in the background gets no event that covers it.
  if (!isSeen()) cover();
  next.load(place);
}

/** A new password ends all sessions of the person, also this one. */
async function startAgain(message) {
  earlier = null;
  await endAll();
  showSignIn(message);
}

/** Signs out. The data leaves the page at once, also when the server does not confirm. */
async function leave() {
  earlier = null;
  putEmpty(gate(make("p", { role: "status", textContent: "Signing out" })));
  try {
    await signOut();
    showSignIn();
  } catch (failure) {
    const again = make("button", { id: "again", className: "main", textContent: "Try again" });
    again.addEventListener("click", leave);
    putEmpty(gate(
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
      putEmpty(gate(picture.element, make("h1", { textContent: "LobsterDB" }),
        make("p", { id: "no-key", textContent: text })), picture);
    } else if (await resume()) {
      await showHome();
    } else {
      earlier = null;
      await forget();
      showSignIn();
    }
  } catch (failure) {
    // The session can still be good when only the database server does not answer.
    if (failure.status >= 429) return askAgain(failure.message);
    earlier = null;
    showSignIn(failure.message);
  }
}

await start();
