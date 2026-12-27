import {
  canSignIn, clocks, cover, elapsed, endAll, findHome, isSeen, LONGEST, REPLACED, reset, resume, signIn, signInWithCode,
  signOut, uncover, whoIsIt,
} from "./session.js";
import { citationText, forgetCitation, keepCitation, takeCitation } from "./citation.js";
import { goHome, takeCode } from "./enter.js";
import { Scene } from "./scene.js";
import { HALF_SAVED, make, NO_ANSWER, openExports, unsaved } from "./ui.js";
import { Workspace } from "./workspace.js";

const app = document.querySelector("#app");
let workspace = null;
/** A value of the server for the account of the workspace. A new account with the same name has another one. */
let account = "";
/** The password from the start page of `honk web-view`, until the page used it. */
let given = "";
/** The start page of `honk web-view` signs the person in, so this page never asks for a password. */
let isLed = false;
/** The code of the start page, until the page used it. */
let code = null;
/** The picture of a page without data. */
let scene = null;
/** Who was here, and on which screen and collection, when the time of a session was over. It has no text
 * that a person typed. Only the same account comes back to this place, and each other end deletes it. */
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

/** The browser keeps the last text that a pattern fits, for example a query. After this, it is an empty one. */
const forgetMatch = () => void /^/.test("");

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
  forgetMatch();
  // An answer that came just before the end can still go through its last steps.
  setTimeout(forgetMatch);
  dispatchEvent(new CustomEvent("honk-cleared"));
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
curtain.setAttribute("aria-label", "HonkDB");
curtain.addEventListener("cancel", (event) => event.preventDefault());

/** As a modal window, the cover takes the focus, and gives it back at its end. The style sheet hides
 * all the rest, also from a screen reader and from the search of the browser. */
addEventListener("honk-cover", ({ detail }) => {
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
    make("h1", { id: "lost-title", textContent: "HonkDB has stopped" }),
    make("p", { textContent: "This page has no connection to honk web any more." }),
    make("p", { textContent: "Start honk web again, and open the address that it prints. "
      + "This page cannot continue. Do not enter your password here." }),
  ];
  if (detail.wasWrite) {
    parts.push(make("p", { textContent: "The last change did not get an answer. Look at the data "
      + "before you make it again: it can be saved." }));
  }
  parts.push(...openWork().map(([id, textContent]) => make("p", { id, textContent })));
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
addEventListener("honk-lost", showLost);

/** The time of the session is over, or nobody confirmed it for too long. The data goes at once. */
addEventListener("honk-unconfirmed", ({ detail }) => {
  if (!workspace) return uncover();
  const lost = notSaved();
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
  putEmpty(gate(make("h1", { textContent: "HonkDB does not answer" }),
    make("p", { id: "error", role: "alert", textContent: message }), again));
  again.focus();
}

addEventListener("honk-signed-out", ({ detail }) => {
  forgetCitation();
  if (!workspace) return uncover();
  const { error, isByTime } = detail;
  // The data leaves the page now, so the person must know what is gone.
  const lost = notSaved();
  clear();
  if (isByTime) keepPlace();
  else earlier = null;
  endAll(isByTime);
  const isPlanted = error.code === "cookies_changed";
  showSignIn((isPlanted ? error.message : "Your session ended. Sign in again.") + lost);
});

/** Another tab signed in or out. The data here belongs to the last session, so it goes at once. */
addEventListener("honk-other-tab", ({ detail }) => {
  forgetCitation();
  // After a sign-out, the next person must not see where the last one was.
  if (detail !== "expired") earlier = null;
  if (!workspace) return uncover();
  const lost = notSaved();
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

/** Open work by its state: the text for one, and the text after the number of more. The next person at this
 * page can read them, so they are fixed and name nothing. Nobody may think that a change is not saved, and
 * make it two times, while its save can still arrive. */
const OPEN_WORK = {
  unsaved: ["One change was not saved.", "changes were not saved."],
  half: ["One import stopped after its first step: its new collections are saved, and perhaps not its records. "
    + "Look at them before you import the file again.",
  "imports stopped after their first step: their new collections are saved, and perhaps not their records. "
    + "Look at them before you import the files again."],
  unanswered: ["One change had no answer yet, so all or a part of it can be saved. Look at the data before you make it again.",
    "changes had no answer yet, so all or a part of them can be saved. Look at the data before you make them again."],
  chart: ["One chart was not exported. Export it again.", "charts were not exported. Export them again."],
  records: ["One list of records was not exported. Export it again.", "lists of records were not exported. Export them again."],
};

/** The state of an edit or an import, from its name in `unsaved`. */
function stateOf(name) {
  if (name.includes(HALF_SAVED)) return "half";
  return name.includes(NO_ANSWER) ? "unanswered" : "unsaved";
}

/** The states of the open edits and exports, each with its text. */
function openWork() {
  const states = [...[...unsaved].map(stateOf), ...openExports.values()];
  return Object.entries(OPEN_WORK).flatMap(([state, [one, more]]) => {
    const count = states.filter((other) => other === state).length;
    return count ? [[state, count === 1 ? one : `${count} ${more}`]] : [];
  });
}

function notSaved() {
  return openWork().map(([, text]) => ` ${text}`).join("");
}

/** The page after the end of a session that came from the start page. */
function showEnter(message) {
  const enterAgain = make("button", { id: "enter", className: "main", textContent: "Open the database again" });
  const error = make("p", { id: "error", role: "alert", textContent: message });
  enterAgain.addEventListener("click", async () => {
    enterAgain.disabled = true;
    try {
      await goHome(citationText());
    } catch (failure) {
      error.textContent = reason(failure);
      enterAgain.disabled = false;
    }
  });
  const picture = new Scene();
  putEmpty(gate(picture.element, make("h1", { textContent: "HonkDB" }), error, enterAgain), picture);
  enterAgain.focus();
}

function showSignIn(message = "") {
  if (document.querySelector("#lost")) return;
  if (isLed) return showEnter(message);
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
    make("h1", { textContent: "HonkDB" }),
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
    let isIn = false;
    try {
      await signIn(name.value, password.value);
      isIn = true;
      await showHome();
    } catch (failure) {
      // The sign-in worked, here or in another tab. Only the server knows which session the browser has now.
      if (isIn || failure.code === REPLACED) {
        password.value = "";
        await start("", "Your session ended. Sign in again.");
        return;
      }
      error.textContent = reason(failure);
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
  isLed = person.isLed;
  const next = new Workspace(person.name, leave, startAgain, isLed);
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
  forgetCitation();
  earlier = null;
  clear();
  await endAll();
  showSignIn(message);
}

/** Signs out. The data leaves the page at once, also when the server does not confirm. */
async function leave() {
  forgetCitation();
  earlier = null;
  putEmpty(gate(make("p", { role: "status", textContent: "Signing out" })));
  try {
    await signOut();
    showSignIn(isLed ? "You signed out of all databases." : "");
  } catch (failure) {
    const again = make("button", { id: "again", className: "main", textContent: "Try again" });
    again.addEventListener("click", leave);
    putEmpty(gate(
      make("h1", { textContent: "You are not signed out yet" }),
      make("p", { id: "error", role: "alert", textContent: reason(failure) }),
      make("p", { textContent: "The server did not confirm the sign-out. Keep this page open and try "
        + "again. Without this, the session ends after 30 minutes without a request." }),
      again,
    ));
    again.focus();
  }
}

/** The reason of an error on a page without data. The web server writes the texts of these answers. In
 * another one, a text of the database server can repeat a name or a value. An error without a status is
 * from the browser, and it can quote an answer that the page cannot read. */
function reason({ status, message }) {
  if (status === undefined) return "This page had an error. Try again.";
  return [0, 401, 429, 500, 502, 503].includes(status) ? message : "The server refused the request.";
}

/** Takes the password out of the address before anything else happens, so that nobody can read or copy it there.
 * It is after the #, and a browser sends that part to no server. */
function takePassword() {
  const mark = "#web-view=";
  const { hash, pathname } = location;
  if (!hash.startsWith(mark)) return "";
  history.replaceState(null, "", pathname);
  const password = hash.slice(mark.length);
  const isGood = /^[0-9a-f]{32}$/.test(password);
  forgetMatch();
  return isGood ? password : "";
}

async function signInGiven() {
  const password = given;
  given = "";
  try {
    await signIn("web-view", password);
  } catch (failure) {
    // The page asks again after such an error.
    if (failure.status >= 429) given = password;
    throw failure;
  }
}

/** A page without a session. With a start page, it goes there and comes back with a code. It goes by itself only
 * when there is nothing to tell the person, and a code that did not work never leads to a next one. */
async function startLed(message) {
  const brought = code;
  code = null;
  if (brought) {
    await signInWithCode(brought);
    if (brought.note) keepCitation(brought.note);
    await showHome();
  } else if (message) {
    showEnter(message);
  } else {
    await goHome(citationText());
  }
}

// A code belongs to a tab that waits for it, and such a tab loads the page. Any other one only leaves the address.
addEventListener("hashchange", () => takeCode());

// Somebody opened the start page again in this tab. A session that runs goes on.
addEventListener("hashchange", () => {
  const password = takePassword();
  if (!password || !document.querySelector(".sign-in")) return;
  given = password;
  start();
});

/** Goes on with the session of this browser, or asks for a sign-in. `ended` is the message after a
 * session whose time is over. Only then, the same account can come back to its place. `message` is the text
 * above the sign-in when there is no session. */
async function start(ended = "", message = ended) {
  try {
    if (!canSignIn()) {
      const text = "This browser cannot make the key that protects a session. Use a current Google Chrome.";
      const picture = new Scene();
      putEmpty(gate(picture.element, make("h1", { textContent: "HonkDB" }),
        make("p", { id: "no-key", textContent: text })), picture);
    } else if (await resume()) {
      given = "";
      if (code?.note) keepCitation(code.note);
      code = null;
      await showHome();
    } else if ((await findHome()).home) {
      isLed = true;
      await reset();
      await startLed(message);
    } else if (given) {
      await signInGiven();
      await showHome();
    } else {
      if (!ended) earlier = null;
      await (ended ? endAll(true) : reset());
      showSignIn(message);
    }
  } catch (failure) {
    // Somebody signed in while this page asked, so it goes on with the new session.
    if (failure.code === REPLACED) return start(ended, message);
    // The session can still be good when only the database server does not answer.
    if (failure.status >= 429) return askAgain(`${ended} ${reason(failure)}`.trim());
    earlier = null;
    showSignIn(ended || reason(failure));
  }
}

// A click on a citation in this tab. Without a workspace, it waits for the sign-in.
addEventListener("hashchange", () => takeCitation() && workspace?.showCitation());

code = takeCode();
given = takePassword();
takeCitation();
await start();
