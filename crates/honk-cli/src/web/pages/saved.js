// The saved connections on the start page: the list, the way to a database, and the questions about a new server. A name can be from
// a file that others can change, so it always stays a text.

import { changesOf, connectionForm, helpOf, problemOf } from "./connection.js";
import { ADDRESS, call } from "./session.js";
import { button, make, showError } from "./ui.js";
import { showUsers } from "./users.js";

const GUIDE = "https://honkdb.com/docs/web#your-saved-connections";
const ORIGIN = "Where the database is. It comes from the way of the connection.";
const LAST_TIME = "This connection has no saved token yet. Give it one last time, and HonkDB keeps it.";

/** `put(...)` fills the page, `reason(error)` gives the text of an error, and `leave()` signs out. */
export function savedPage({ put, reason, leave, mascot }) {
  const problemLine = () => make("p", { className: "problem", id: "error", hidden: true, role: "alert" });
  const fail = (error) => showList(reason(error));
  let keys = [];
  let note = null;
  let access = {};
  let project = null;

  async function showList(message = "") {
    const { saved, ...found } = await call("/api/saved");
    ({ keys, note, access, project } = found);
    const problem = problemLine();
    if (message) showError(problem, { message });
    const rows = saved.map((one) => {
      const title = make("span", { className: "names" }, make("b", { textContent: one.name }), make("small", { textContent: one.place }));
      const entry = make("button", { type: "button", className: "ghost" }, title);
      if (one.color) entry.dataset.color = one.color;
      entry.append(make("span", { className: "origin", textContent: ` ${one.origin}`, title: ORIGIN }));
      if (one.at !== null) entry.append(make("span", { className: "count open", textContent: "open" }));
      entry.addEventListener("click", () => connect({ id: one.id }, one));
      const more = [];
      if (one.can_edit) more.push(button({ text: "Edit", look: "link", title: `Changes the connection ${one.name}.` }, () => edit(one).catch(fail)));
      else if (one.at !== null) {
        more.push(button({ text: "Users", look: "link", title: `Shows and changes the users of ${one.name}.` }, () => users(one).catch(fail)));
      }
      more.push(button({ text: "Remove", look: "link", title: `Takes ${one.name} out of this list.` }, () => askForget(one)));
      return make("li", {}, entry, make("span", { className: "more" }, ...more));
    });
    const empty = make("p", { textContent: "You have no connection yet. Add one, and it stays here." });
    put(mascot(), make("h1", { textContent: "Your databases" }), ...(rows.length ? [make("ul", { className: "home-list saved" }, ...rows)] : [empty]), problem,
      button({ text: "Add a connection", look: "main", id: "add" }, () => showForm(null, null)),
      button({ text: "Sign out", look: "quiet", id: "sign-out" }, leave));
  }

  async function users(one) {
    await showUsers({ at: one.at, name: one.name, put, reason, back: () => showList().catch(fail) });
  }

  function askForget(one) {
    const yes = button({ text: "Remove", look: "main", id: "forget" }, async () => {
      yes.disabled = true;
      try {
        await call("/api/forget", { id: one.id });
        await showList();
      } catch (error) {
        await fail(error);
      }
    });
    put(make("h1", { textContent: `Remove ${one.name} from the list?` }),
      make("p", { textContent: "Its saved token goes away too. The database and its data stay as they are." }),
      yes, button({ text: "Cancel", look: "quiet", id: "cancel" }, () => showList().catch(fail)));
    yes.focus();
  }

  async function edit(one, message) {
    showForm(one, await call("/api/connection", { id: one.id }), message);
  }

  /** `old` is what the person wrote before a question of the server, so nothing is lost. */
  function showForm(one, known, message = "", old = null, asksToken = false, signedOut = "") {
    const problem = problemLine();
    const title = make("h1");
    const changes = make("div", { id: "changes" });
    const next = make("p", { id: "next", role: "status" });
    const back = button({ text: "Back", look: "link", id: "back", title: "Another way to connect" }, () => form.back());
    const open = make("button", { id: "connect", textContent: "Connect" });
    const keep = button({ text: "Save", look: "quiet", id: "save" }, () => save());
    // One line says what comes next, and only the button for it stands out.
    const update = (mistake = "") => {
      showError(problem, mistake ? { message: mistake } : null);
      const missing = form.missing();
      const all = missing ? [] : changesOf(form.changes());
      title.textContent = form.title();
      back.hidden = !form.hasWay();
      changes.replaceChildren(...(all.length ? [make("p", { textContent: "Connect also does this, one time:" }),
        make("ul", {}, ...all.map((textContent) => make("li", { textContent })))] : []));
      const text = missing || "Ready to connect";
      if (next.textContent !== text) next.textContent = text;
      next.className = missing ? "" : "ready";
      next.hidden = !form.hasWay() || Boolean(mistake);
      open.hidden = !form.hasWay();
      open.className = missing ? "quiet" : "main";
      // Without a token there is nothing to save yet.
      keep.hidden = Boolean(missing || all.length);
    };
    const own = old ?? { form: null, update: null };
    own.update = update;
    own.form ??= connectionForm({ known, keys, note, access, project, changed: (mistake) => own.update?.(mistake) });
    const { form } = own;
    const leave = () => {
      form.leave();
      showList().catch(fail);
    };
    const save = async () => {
      try {
        await call("/api/save", form.draft(one?.id ?? null));
        await showList();
      } catch (error) {
        update(reason(error));
      }
    };
    const element = make("form", { className: "users connection", noValidate: true }, back, title, ...form.lines, problem, changes,
      make("footer", {}, next, make("a", { className: "link", href: GUIDE, target: "_blank", rel: "noopener noreferrer", textContent: "Help" }),
        button({ text: "Cancel", look: "ghost", id: "cancel" }, leave), keep, open));
    // A message is about what was there before.
    element.addEventListener("input", () => update());
    element.addEventListener("submit", (event) => {
      event.preventDefault();
      const missing = form.missing();
      if (missing) return update(form.hasWay() ? missing : "");
      const { user, google } = form.changes();
      // The person sees these changes above the button, so the click is the yes.
      const agreed = user || google ? { access: access.user } : {};
      form.leave();
      connect({ draft: form.draft(one?.id ?? null), ...agreed }, one, (text, asksToken, signedOut) => showForm(one, known, text, own, asksToken, signedOut));
    });
    put(element);
    form.draw();
    if (message) {
      form.showAll();
      update(message);
    }
    if (signedOut) form.signOut(signedOut);
    if (asksToken) form.askToken();
    else form.focus();
  }

  /** Shows each part of a connection with its time, until `isOver()`. */
  async function follow(run, list, isOver) {
    while (!isOver()) {
      const { steps } = await call("/api/progress", { run }).catch(() => ({ steps: [] }));
      if (isOver()) return;
      steps.forEach(({ text, is_running, seconds }, index) => {
        const line = list.children[index] ?? list.appendChild(make("li", {}, make("span"), make("small", { ariaHidden: "true" })));
        const [name, time] = line.children;
        if (name.textContent !== text) name.textContent = text;
        line.className = is_running ? "waiting" : seconds === null ? "" : "ready";
        time.textContent = seconds === null ? "" : `${seconds.toFixed(1)} s`;
      });
      await new Promise((done) => setTimeout(done, 300));
    }
  }

  /** Opens a database. `edits(text)` shows the form again. */
  async function connect(wish, one, edits = null) {
    const end = new AbortController();
    const again = (more = {}) => connect({ ...wish, ...more }, one, edits);
    const back = () => (edits ? edits("") : showList().catch(fail));
    const run = crypto.randomUUID();
    const list = make("ul", { id: "steps", role: "status" });
    const { ssh, host } = wish.draft?.fields ?? {};
    put(make("h1", { textContent: "Connecting" }), make("p", { textContent: one?.name ?? (wish.draft?.name || ssh?.host || host || "") }), list,
      ...(ssh?.proxy?.google ? [make("p", { className: "hint", textContent: "The first time can take a minute, because Google sends the key to the server." })] : []),
      button({ text: "Cancel", look: "quiet", id: "cancel" }, () => {
        end.abort();
        back();
      }));
    let isOver = false;
    follow(run, list, () => isOver || end.signal.aborted);
    let answer;
    try {
      answer = await call("/api/connect", { ...wish, run }, end.signal);
      isOver = true;
      if (end.signal.aborted) return;
      if (answer.database !== undefined) return await visit(answer);
    } catch (error) {
      isOver = true;
      if (end.signal.aborted) return;
      return edits ? edits(reason(error)) : fail(error);
    }
    const { unknown, question, needs_token, failed, access, help, renews } = answer;
    if (needs_token) return edit(one, LAST_TIME).catch(fail);
    if (unknown?.secret) {
      return edits ? edits(question) : edit(one, question).catch(fail);
    }
    if (unknown) return askTrust(unknown, again, back);
    if (access) return askAccess(access, again, back);
    showProblem({ failed, help, renews }, again, edits ? (asksToken) => edits("", asksToken, help === "sign_in" ? failed : "") : one?.can_edit ? () => edit(one).catch(fail) : null);
  }

  async function visit({ database, problem }) {
    const { databases } = await call("/api/databases");
    const { address } = databases[database] ?? {};
    if (!address || !ADDRESS.test(address)) throw Object.assign(new Error("The database stopped. Open it again."), { status: 409 });
    if (!problem) return location.assign(address);
    put(make("h1", { textContent: "The database is open, but it is not saved" }), make("p", { className: "problem", role: "alert", textContent: problem }),
      button({ text: "Go on", look: "main", id: "go-on" }, () => location.assign(address)));
  }

  /** Asks one time about a computer or a server that this one does not know. */
  function askTrust(unknown, again, back) {
    const { fingerprint, is_changed } = unknown.server ?? unknown.computer;
    const [title, text] = unknown.computer
      ? ["Is this your SSH computer?", "This computer connects to it for the first time. Compare this fingerprint of its key with the one that its owner has."]
      : is_changed
        ? ["The server has another certificate", "It is not the one from the last time. Somebody can be between you and the database. Go on only when you know that the server got a new certificate."]
        : ["Is this your server?", "No public authority proves its certificate, and this computer connects to it for the first time. Compare this fingerprint with the one of the server."];
    put(make("h1", { textContent: title }), make("p", { textContent: text }), make("code", { id: "secret", textContent: fingerprint }),
      button({ text: "Trust it and connect", look: is_changed ? "quiet" : "main", id: "trust" }, () => again(unknown.computer
        ? { trust: fingerprint } : { proof: fingerprint })),
      button({ text: "Cancel", look: is_changed ? "main" : "quiet", id: "cancel" }, back));
  }

  /** Shows what changes outside of this computer, before anything changes. */
  function askAccess(wanted, again, back) {
    const changes = [...changesOf(wanted), "This computer saves the access, so you do not have to look for a key or a token."];
    put(make("h1", { textContent: "Connect to your server" }), make("p", { textContent: "With Connect, HonkDB does this:" }),
      make("ul", { id: "changes" }, ...changes.map((textContent) => make("li", { textContent }))),
      button({ text: "Connect", look: "main", id: "agree" }, () => again({ access: wanted.user ?? "" })),
      button({ text: "Back", look: "quiet", id: "cancel" }, back));
  }

  function showProblem({ failed: text, help, renews }, again, edits) {
    const signIn = async () => {
      put(make("h1", { textContent: "Sign in to Google" }), make("p", { role: "status", textContent: "Sign in on the page that Google opens." }),
        button({ text: "Cancel", look: "quiet", id: "cancel" }, () => showList().catch(fail)));
      const { failed } = await call("/api/account", { provider: "google", is_new: true });
      return failed ? showProblem({ failed }, again, edits) : again();
    };
    put(make("h1", { textContent: "There is no connection" }), problemOf(text, { id: "error", className: "problem long" }),
      ...helpOf(help, () => signIn().catch(fail)),
      ...(renews ? [button({ text: "Get a new access", look: "main", id: "renew" }, () => again({ renews: true, access: undefined }))] : []),
      button({ text: "Try again", look: renews || help ? "quiet" : "main", id: "again" }, () => again()),
      ...(edits && help === "token" ? [button({ text: "Enter a token", look: "main", id: "enter-token" }, () => edits(true))] : []),
      ...(edits ? [button({ text: "Edit", look: "quiet", id: "edit" }, () => edits())] : []),
      button({ text: "Back to the list", look: "quiet", id: "cancel" }, () => showList().catch(fail)));
  }

  return { showList };
}
