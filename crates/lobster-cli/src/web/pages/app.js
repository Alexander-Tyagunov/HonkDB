import {
  canSignIn, clocks, cover, elapsed, endAll, forget, isSeen, LONGEST, resume, signIn, signOut, uncover, whoIsIt,
} from "./session.js";
import { Scene } from "./scene.js";
import { make, NO_ANSWER, openExports, unsaved } from "./ui.js";
import { Workspace } from "./workspace.js";

const app = document.querySelector("#app");
let workspace = null;
/** A value of the server for the account of the workspace. A new account with the same name has another one. */
let account = "";
/** The picture of a page without data. */
let scene = null;
/** Who was here and where, when the time of a session was over. The text of a query can have data, so
 * no page shows it. Only the same account comes back to this place, and each other end deletes it. */
let earlier = null;
const isOld = () => elapsed(earlier.time) >= LONGEST;
setInterval(() => earlier && isOld() && (earlier = null), 60_000);

/** Runs a step that can fail. Its error goes to the console, and the next steps still run. */
function attempt(work) {
  try {
    return work();
  } catch (error) {
    reportError(error);
    return null;
  }
}

function keepPlace() {
  const place = attempt(() => workspace.place);
  earlier = place ? { account, place, time: clocks() } : null;
}

/** Takes all data out of the page. This comes before each step that runs the code of a screen: when such
 * a step fails, nobody can read the data any more. */
function clear() {
  app.replaceChildren();
  document.querySelectorAll("dialog:not(#lost, #cover)").forEach((dialog) => dialog.remove());
  // A chart hides its last value, and leaves it in the page.
  document.querySelectorAll(".tip").forEach((tip) => {
    tip.replaceChildren();
    tip.remove();
  });
}

/** Replaces everything on the page. */
function put(element) {
  clear();
  const [last, picture] = [workspace, scene];
  workspace = scene = null;
  attempt(() => last?.stop());
  attempt(() => picture?.stop());
  // A screen that failed to stop can leave the name of its edit here.
  unsaved.clear();
  openExports.clear();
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
  // The style sheet hides the data also when the window does not open.
  classList.add("covered");
  if (coverText.textContent !== detail) coverText.textContent = detail;
  if (!curtain.isConnected) document.body.append(curtain);
  if (!curtain.open) curtain.showModal();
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
  for (const [id, text, names] of openEdits()) {
    const list = names.map((name) => make("li", { textContent: name }));
    parts.push(make("div", { className: "edits" }, make("p", { textContent: `${text}:` }), make("ul", { id }, ...list)));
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

/** The time of the session is over, or nobody confirmed it for too long. The data goes at once. */
addEventListener("lobster-unconfirmed", ({ detail }) => {
  if (!workspace) return uncover();
  const lost = notSaved(true);
  clear();
  if (document.querySelector("#lost")) {
    // This page never goes on, so nobody comes back to a place.
    document.querySelectorAll("#lost .behind").forEach((part) => part.remove());
    putEmpty(gate(make("p", { role: "status", textContent: `This page has no data any more.${lost}` })));
    return;
  }
  keepPlace();
  if (detail.isByTime) {
    putEmpty(gate(make("p", { role: "status", textContent: "Checking your session" })));
    start(`Your session ended. Sign in again.${lost}`);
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
    make("p", { id: "error", role: "alert", textContent: allowed(message) }), again));
  again.focus();
}

addEventListener("lobster-signed-out", ({ detail }) => {
  if (!workspace) return uncover();
  const { error, isByTime } = detail;
  // The data leaves the page now, so the person must know what is gone.
  const lost = notSaved(isByTime);
  clear();
  if (isByTime) keepPlace();
  else earlier = null;
  endAll(isByTime);
  const isPlanted = error.code === "cookies_changed";
  showSignIn((isPlanted ? error.message : "Your session ended. Sign in again.") + lost);
});

/** Another tab signed in or out. The data here belongs to the last session, so it goes at once. */
addEventListener("lobster-other-tab", ({ detail }) => {
  // After a sign-out, the next person must not see where the last one was.
  if (detail !== "expired") {
    earlier = null;
    hideNames();
  }
  if (!workspace) return uncover();
  const lost = notSaved(detail === "expired");
  clear();
  if (detail === "expired") keepPlace();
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

/** The names of the open edits in two groups. Nobody may think that a change is not saved, and make it
 * two times, while its save can still arrive. A third group has the files that the browser did not get. */
function openEdits() {
  const isSent = (name) => name.includes(NO_ANSWER);
  const names = [...unsaved];
  return [
    ["unsaved", "Not saved", names.filter((name) => !isSent(name))],
    ["unanswered", "Perhaps saved", names.filter(isSent)],
    ["unexported", "Not exported, so export it again", [...openExports]],
  ].filter(([, , group]) => group.length);
}

const WITHOUT_NAMES = {
  unsaved: "Some of your changes were not saved.",
  unanswered: "A save had no answer yet, so look at the data before you make the change again.",
  unexported: "An export did not finish.",
};
/** The last text with names, and the same without them. */
const told = { named: "", plain: "", isHidden: false };

/** Says what is lost. A name can have the text of a query or of a file. So it is there only when nobody
 * else can be at this browser: the time of a session is over, or the server does not confirm it. */
function notSaved(hasNames) {
  const edits = openEdits();
  const plain = edits.map(([id]) => ` ${WITHOUT_NAMES[id]}`).join("");
  if (!hasNames) return plain;
  const named = edits.map(([, text, names]) => ` ${text}: ${names.join(", ")}.`).join("");
  Object.assign(told, { named, plain, isHidden: false });
  return named;
}

const allowed = (text) => (told.isHidden && told.named ? text.replace(told.named, () => told.plain) : text);

/** Takes the names out of a message that is on the page, and out of one that still comes. */
function hideNames() {
  told.isHidden = true;
  document.querySelectorAll("#lost .edits").forEach((part) => part.remove());
  for (const part of app.querySelectorAll("[role=alert], [role=status]")) {
    const text = allowed(part.textContent);
    if (text !== part.textContent) part.textContent = text;
  }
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
  const error = make("p", { id: "error", role: "alert", textContent: allowed(message) });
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
  const person = await whoIsIt();
  const next = new Workspace(person.name, leave, startAgain);
  const isSame = Boolean(earlier && person.account) && earlier.account === person.account && !isOld();
  const place = isSame ? earlier.place : null;
  earlier = null;
  put(next.element);
  workspace = next;
  account = person.account;
  // A tab in the background gets no event that covers it. No data is here before the next line.
  if (!isSeen()) cover();
  next.load(place);
}

/** A new password ends all sessions of the person, also this one. */
async function startAgain(message) {
  earlier = null;
  clear();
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

/** Goes on with the session of this browser, or asks for a sign-in. `ended` is the message after a
 * session whose time is over. Only then, the same account can come back to its place. */
async function start(ended = "") {
  try {
    if (!canSignIn()) {
      const text = "This browser cannot make the key that protects a session. Use a current Google Chrome.";
      const picture = new Scene();
      putEmpty(gate(picture.element, make("h1", { textContent: "LobsterDB" }),
        make("p", { id: "no-key", textContent: text })), picture);
    } else if (await resume()) {
      await showHome();
    } else {
      if (!ended) earlier = null;
      await (ended ? endAll(true) : forget());
      showSignIn(ended);
    }
  } catch (failure) {
    // The session can still be good when only the database server does not answer.
    if (failure.status >= 429) return askAgain(`${ended} ${failure.message}`.trim());
    earlier = null;
    showSignIn(ended || failure.message);
  }
}

await start();
