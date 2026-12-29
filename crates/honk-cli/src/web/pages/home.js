// The start page of `honk web-view` with several databases: one sign-in for all of them. It shows no data of a
// database, and it is the only page that asks for a password.

import { ADDRESS, call, canSignIn, endAll, resume, signIn, signOut, uncover } from "./session.js";
import { savedPage } from "./saved.js";
import { button, make, showError } from "./ui.js";
import { showUsers } from "./users.js";

/** The status when a database needs the password of the key ring. */
const LOCKED = 423;
const app = document.querySelector("#app");
/** The password from the private start file, until this page used it. */
let given = "";
/** What a page of a database wants: `{ kind: "open", at, flow }`, `{ kind: "allow", at }` or
 * `{ kind: "users", at }`. */
let wanted = null;
let isLost = false;
/** The page comes from the private start file, or from its password. */
let isStart = false;

/** Takes everything out of the address before anything else happens. It is after the #, so no server gets it. */
function takeWish() {
  const { hash, pathname } = location;
  if (!hash) return false;
  history.replaceState(null, "", pathname);
  const [, password] = hash.match(/^#web-view=([0-9a-f]{32})$/) ?? [];
  const [, at, flow] = hash.match(/^#open=(\d{1,2})\.([0-9a-f]{64})$/) ?? [];
  const [, kind, place] = hash.match(/^#(allow|users)=(\d{1,2})$/) ?? [];
  // The browser keeps the last text that a pattern fits.
  /^/.test("");
  given = password ?? "";
  isStart = Boolean(password);
  wanted = flow ? { kind: "open", at: Number(at), flow } : place ? { kind, at: Number(place) } : null;
  return true;
}

function put(...parts) {
  if (isLost) return;
  app.replaceChildren(make("div", { className: "gate" }, make("div", {}, ...parts)));
}

const say = (text) => put(make("p", { role: "status", textContent: text }));
const mascot = () => make("img", { className: "home-mark", src: "/mark.svg", alt: "" });

/** The texts of the errors are from this server. An error without a status is from the browser. */
const reason = ({ status, message }) => (status === undefined ? "This page had an error. Try again." : message);

function showProblem(error) {
  const again = button({ text: "Try again", look: "main", id: "again" }, () => start());
  put(make("h1", { textContent: "This did not work" }), make("p", { id: "error", role: "alert", textContent: reason(error) }), again);
  again.focus();
}

function showSignIn(message = "") {
  const name = make("input", { id: "name", autocomplete: "username", required: true });
  const password = make("input", { id: "password", type: "password", autocomplete: "current-password", required: true });
  const error = make("p", { id: "error", role: "alert", textContent: message });
  const send = make("button", { textContent: "Sign in" });
  const form = make("form", { className: "sign-in" }, mascot(), make("h1", { textContent: "HonkDB" }),
    make("label", { htmlFor: "name", textContent: "Name" }), name,
    make("label", { htmlFor: "password", textContent: "Password" }), password, error, send);
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    send.disabled = true;
    error.textContent = "";
    try {
      await signIn(name.value, password.value);
      isStart = true;
      await go();
    } catch (failure) {
      error.textContent = reason(failure);
      send.disabled = false;
    } finally {
      password.value = "";
    }
  });
  if (isLost) return;
  app.replaceChildren(make("div", { className: "gate" }, form));
  name.focus();
}

/** Does what the other page wants, or shows the list. */
async function go() {
  uncover();
  // The command that opens one database leads to it.
  const isFirst = isStart && !wanted;
  isStart = false;
  const only = isFirst ? await readList() : [];
  if (only.length === 1 && ADDRESS.test(only[0].address)) location.replace(only[0].address);
  else if (wanted?.kind === "open") await openPage(wanted);
  else if (wanted?.kind === "allow") await askAllow(wanted);
  else if (wanted?.kind === "users") await users(wanted.at);
  else await showList();
}

/** Does the work, and first asks for the password of the key ring when a database needs it. */
async function unlocked(work) {
  try {
    await work();
  } catch (error) {
    if (error.status !== LOCKED) throw error;
    askRing(work);
  }
}

/** One password opens all databases of the key ring, until the person signs out. */
function askRing(work) {
  const password = make("input", { id: "ring", type: "password", autocomplete: "current-password", required: true });
  const error = make("p", { id: "error", role: "alert" });
  const send = make("button", { textContent: "Open my databases" });
  const form = make("form", { className: "sign-in" }, mascot(), make("h1", { textContent: "Your key ring" }),
    make("p", { textContent: "This computer has your keys for these databases. The password is the one from honk login." }),
    make("label", { htmlFor: "ring", textContent: "Password of your key ring" }), password, error, send,
    button({ text: "Cancel", look: "quiet", id: "cancel" }, () => {
      wanted = null;
      showList().catch(showProblem);
    }));
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    send.disabled = true;
    error.textContent = "";
    try {
      await call("/api/unlock", { password: password.value });
      await work();
    } catch (failure) {
      error.textContent = reason(failure);
      send.disabled = false;
    } finally {
      password.value = "";
    }
  });
  put(form);
  password.focus();
}

async function users(at) {
  wanted = null;
  const name = (await readList())[at]?.name;
  if (name === undefined) return showList();
  await unlocked(() => showUsers({ at, name, put, reason, back: () => showList().catch(showProblem) }));
}

/** Sends this tab back to the page of a database, with a code for it. */
const openPage = (wish) => unlocked(() => sendBack(wish));

async function sendBack({ at, flow }) {
  say("Opening the database");
  const ask = () => call("/api/open", { database: at, flow });
  const { address, code } = await ask().catch(async (error) => {
    // A page that loads two times in one second gets one more try.
    if (error.status !== 429) throw error;
    await new Promise((done) => setTimeout(done, 1200));
    return ask();
  });
  if (!ADDRESS.test(address) || !/^[0-9a-f]{64}$/.test(code)) throw new Error("no address");
  location.replace(`${address}#code=${code}`);
}

/** The command got no database, so the page has the connections that the person saved. */
let saves = false;

async function readList() {
  const answer = await call("/api/databases");
  saves = answer.saves;
  return answer.databases;
}

async function askAllow({ at }) {
  const name = (await readList())[at]?.name;
  wanted = null;
  if (name === undefined) return showList();
  const problem = make("p", { className: "problem", hidden: true, role: "alert" });
  const yes = button({ text: "Allow for 15 minutes", look: "main", id: "allow" }, async () => {
    yes.disabled = true;
    try {
      await call("/api/confirm", { database: at });
      put(make("h1", { textContent: "Allowed" }), make("p", { role: "status", textContent: `Go back to the tab of ${name}, and try it again there. You can close this tab.` }));
    } catch (error) {
      showError(problem, error);
      yes.disabled = false;
    }
  });
  put(mascot(), make("h1", { textContent: `Export data from ${name}?` }),
    make("p", { textContent: `The page of ${name} asks for this. It can then export files and publish live views from ${name}. If you did not start this, select No.` }),
    problem, yes, button({ text: "No", look: "quiet", id: "refuse" }, () => showList().catch(showProblem)));
}

async function showList() {
  const now = await readList();
  if (saves) return saved.showList();
  const problem = make("p", { className: "problem", hidden: true, role: "alert" });
  const list = make("ul", { className: "home-list" });
  const draw = (databases) => list.replaceChildren(...databases.map(({ name, address, origin }, at) => {
    const entry = button({ text: name }, () => visit(at, name));
    entry.append(make("span", { className: "origin", textContent: ` ${origin}` }));
    entry.disabled = !address;
    if (!address) entry.append(make("span", { className: "count", textContent: "stopped" }));
    const more = button({ text: "Users", look: "link", title: `Shows and changes the users of ${name}.` }, async () => {
      showError(problem, null);
      try {
        await users(at);
      } catch (error) {
        showError(problem, { message: reason(error) });
      }
    });
    more.disabled = !address;
    return make("li", {}, entry, more);
  }));
  /** The address can be from before the end of a database, so this asks again. */
  const visit = async (at, name) => {
    showError(problem, null);
    try {
      const databases = await readList();
      draw(databases);
      const { address } = databases[at] ?? {};
      if (!address || !ADDRESS.test(address)) throw Object.assign(new Error(`${name} stopped. Start honk web-view again to open it.`), { status: 409 });
      location.assign(address);
    } catch (error) {
      showError(problem, { message: reason(error) });
    }
  };
  draw(now);
  put(mascot(), make("h1", { textContent: "Your databases" }), list, problem,
    button({ text: "Sign out", look: "quiet", id: "sign-out" }, leave));
}

const saved = savedPage({ put, reason, leave: () => leave(), mascot });

async function leave() {
  say("Signing out");
  try {
    await signOut();
    showSignIn("You signed out of all databases.");
  } catch (error) {
    const again = button({ text: "Try again", look: "main", id: "again" }, leave);
    put(make("h1", { textContent: "You are not signed out yet" }), make("p", { id: "error", role: "alert", textContent: reason(error) }), again);
    again.focus();
  }
}

async function start() {
  try {
    if (!canSignIn()) {
      put(make("h1", { textContent: "HonkDB" }), make("p", { id: "no-key",
        textContent: "This browser cannot make the key that protects a session. Use a current Google Chrome." }));
      return;
    }
    if (!(await resume())) {
      if (!given) return showSignIn();
      const password = given;
      given = "";
      await signIn("web-view", password);
    }
    given = "";
    await go();
  } catch (error) {
    showProblem(error);
  }
}

addEventListener("honk-lost", () => {
  app.replaceChildren(make("div", { className: "gate" }, make("div", {}, make("h1", { textContent: "HonkDB has stopped" }),
    make("p", { textContent: "Start honk web-view again. This page cannot continue. Do not enter your password here." }))));
  isLost = true;
  document.documentElement.classList.remove("covered");
});
addEventListener("honk-cover", ({ detail }) => document.documentElement.classList.toggle("covered", detail !== null));
addEventListener("honk-signed-out", async () => {
  await endAll();
  uncover();
  showSignIn("Your session ended. Sign in again.");
});
for (const name of ["honk-other-tab", "honk-unconfirmed"]) {
  addEventListener(name, () => {
    uncover();
    start();
  });
}
addEventListener("hashchange", () => takeWish() && start());

takeWish();
await start();
