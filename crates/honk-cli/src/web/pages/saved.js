// The saved connections on the start page: the list, the form, and the questions about a new server. A name can be from
// a file that others can change, so it always stays a text.

import { ADDRESS, call } from "./session.js";
import { button, make, showError } from "./ui.js";
import { showUsers } from "./users.js";

const PORT = "7600";
const SSH_PORT = "22";
const HERE = "localhost";
const ADDRESS_HINT = "203.0.113.10 or db.example.com";
const GUIDE = "https://honkdb.com/docs/web#your-saved-connections";
const TOKENS = "https://honkdb.com/docs/server#where-the-token-comes-from";
const LAST_TIME = "This connection has no saved token yet. Give it one last time, and HonkDB keeps it.";

/** An input with its name above it. */
function field(id, text, values = {}) {
  const input = make("input", { id, autocomplete: "off", spellcheck: false, ...values });
  return { input, line: make("div", { className: "field" }, make("label", { htmlFor: id, textContent: text }), input) };
}

const secret = (id, text, values = {}) => field(id, text, { type: "password", autocomplete: "new-password", ...values });
const pair = (...fields) => make("div", { className: "pair" }, ...fields.map(({ line }) => line));

/** All of the form. `known` is the answer to `/api/connection`, for a connection that is there, and `keys` has the files
 * of `ssh` on this computer. */
function connectionForm(known, keys) {
  const { host = "", port = PORT, ssh = null } = known?.fields ?? {};
  const before = ssh;
  const saved = (has) => (has ? "saved. Leave this empty to keep it" : "");
  const parts = {
    host: field("host", "Host", { value: host, placeholder: ADDRESS_HINT }),
    port: field("port", "Port", { value: port, inputMode: "numeric" }),
    token: secret("token", "Token", { placeholder: saved(known?.has_token) || "hnk_…", maxLength: 1000 }),
    sshHost: field("ssh-host", "SSH host", { value: ssh?.host ?? "", placeholder: ADDRESS_HINT }),
    sshPort: field("ssh-port", "SSH port", { value: ssh?.port ?? SSH_PORT, inputMode: "numeric" }),
    user: field("ssh-user", "SSH user", { value: ssh?.user ?? "", placeholder: "anna" }),
    secret: secret("ssh-secret", "SSH password, or passphrase of the key", {
      placeholder: saved(known?.has_secret) || "only if it needs one", maxLength: 1000 }),
    key: field("ssh-key", "File with the private key, optional", { value: ssh?.key ?? "", placeholder: "~/.ssh/id_ed25519" }),
    name: field("connection-name", "Name in HonkDB, as you like. No other computer uses it", { value: known?.name ?? "", maxLength: 60, placeholder: "my website" }),
  };
  const choice = make("datalist", { id: "keys" }, ...keys.map((value) => make("option", { value })));
  parts.key.input.setAttribute("list", "keys");
  parts.key.line.append(choice);
  const tokenHelp = make("p", { className: "hint" }, "The key to this database. The person who runs it makes a token there, and sees it one time. ",
    make("a", { href: TOKENS, target: "_blank", rel: "noopener noreferrer", textContent: "Where do I get one?" }));
  const file = make("input", { type: "file", id: "token-file", hidden: true });
  file.addEventListener("change", async () => {
    // The page reads the file. Only its token goes to the server, with the rest of the form.
    const text = (await file.files[0]?.slice(0, 65536).text()) ?? "";
    parts.token.input.value = text.match(/hnk_[A-Za-z0-9_]+/)?.[0] ?? "";
    file.value = "";
    parts.token.input.setCustomValidity(parts.token.input.value ? "" : "This file has no token of honk serve.");
    parts.token.input.reportValidity();
  });
  parts.token.input.addEventListener("input", () => parts.token.input.setCustomValidity(""));
  const check = (id, text, checked) => {
    const input = make("input", { id, type: "checkbox", checked });
    return { input, line: make("label", { className: "check" }, input, text) };
  };
  const hasSsh = check("has-ssh", "Connect through SSH", Boolean(ssh));
  const keeps = check("keeps", "Save the token and the password on this computer", true);
  const sshPart = make("div", { className: "part" }, pair(parts.sshHost, parts.sshPort), pair(parts.user, parts.secret), parts.key.line);
  const draw = () => {
    sshPart.hidden = !hasSsh.input.checked;
    parts.host.line.firstChild.textContent = hasSsh.input.checked ? "Database host, as the SSH host sees it" : "Host";
    parts.host.input.placeholder = hasSsh.input.checked ? HERE : ADDRESS_HINT;
  };
  // The first address that a person writes is the one of the computer, so it stays the one to reach.
  hasSsh.input.addEventListener("change", () => {
    const [host, sshHost] = [parts.host.input, parts.sshHost.input];
    if (!hasSsh.input.checked) {
      if (host.value === HERE) host.value = sshHost.value;
    } else if (!sshHost.value || !host.value) {
      sshHost.value ||= host.value;
      host.value = HERE;
    }
    draw();
  });
  draw();
  const value = (part) => part.input.value;
  return {
    parts,
    lines: [parts.name.line, hasSsh.line, sshPart, pair(parts.host, parts.port), parts.token.line, tokenHelp,
      button({ text: "Use a file with the token", look: "quiet", id: "choose-token" }, () => file.click()), file,
      keeps.line],
    draft(id) {
      // A way from before stays with its host. A new connection needs a real address.
      const kept = before && value(parts.sshHost).trim() === before.host ? before : null;
      const ssh = hasSsh.input.checked
        ? { host: value(parts.sshHost), port: value(parts.sshPort), user: value(parts.user), key: value(parts.key).trim() || null, proxy: kept?.proxy ?? null, settings: kept?.settings ?? false } : null;
      return { id, name: value(parts.name), fields: { host: value(parts.host), port: value(parts.port), ssh },
        token: value(parts.token), secret: ssh ? value(parts.secret) : "", keeps: keeps.input.checked };
    },
  };
}

/** `put(...)` fills the page, `reason(error)` gives the text of an error, and `leave()` signs out. */
export function savedPage({ put, reason, leave, mascot }) {
  const problemLine = () => make("p", { className: "problem", id: "error", hidden: true, role: "alert" });
  const fail = (error) => showList(reason(error));
  let keys = [];

  async function showList(message = "") {
    const { saved, keys: found } = await call("/api/saved");
    keys = found;
    const problem = problemLine();
    if (message) showError(problem, { message });
    const rows = saved.map((one) => {
      const title = make("span", { className: "names" }, make("b", { textContent: one.name }), make("small", { textContent: one.place }));
      const entry = make("button", { type: "button", className: "ghost" }, title);
      if (one.color) entry.dataset.color = one.color;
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
  function showForm(one, known, message = "", old = null) {
    const form = old ?? connectionForm(known, keys);
    const problem = problemLine();
    if (message) showError(problem, { message });
    const send = (path) => {
      const draft = form.draft(one?.id ?? null);
      if (path === "/api/save") return save(draft);
      return connect({ draft }, one, (text, need) => showForm(one, known, text, form, need));
    };
    const save = async (draft) => {
      try {
        await call("/api/save", draft);
        await showList();
      } catch (error) {
        showError(problem, { message: reason(error) });
      }
    };
    const element = make("form", { className: "users connection", noValidate: true },
      make("h1", { textContent: one ? "Edit the connection" : "Connect to a database" }), ...form.lines, problem,
      make("footer", {}, make("a", { className: "link", href: GUIDE, target: "_blank", rel: "noopener noreferrer", textContent: "Help" }),
        button({ text: "Cancel", look: "ghost", id: "cancel" }, () => showList().catch(fail)),
        button({ text: "Save", look: "quiet", id: "save" }, () => send("/api/save")),
        make("button", { className: "main", id: "connect", textContent: "Connect" })));
    element.addEventListener("submit", (event) => {
      event.preventDefault();
      send("/api/connect");
    });
    put(element);
    const empty = [form.parts.host, form.parts.token].find(({ input }) => !input.value);
    (known && !known.has_token ? form.parts.token : empty ?? form.parts.host).input.focus();
  }

  /** Opens a database. `edits(text)` shows the form again. */
  async function connect(wish, one, edits = null) {
    const end = new AbortController();
    const again = (more = {}) => connect({ ...wish, ...more }, one, edits);
    const back = () => (edits ? edits("") : showList().catch(fail));
    put(make("h1", { textContent: "Connecting" }), make("p", { role: "status", textContent: one?.name ?? wish.draft?.fields.host ?? "" }),
      button({ text: "Cancel", look: "quiet", id: "cancel" }, () => {
        end.abort();
        back();
      }));
    let answer;
    try {
      answer = await call("/api/connect", wish, end.signal);
      if (end.signal.aborted) return;
      if (answer.database !== undefined) return await visit(answer);
    } catch (error) {
      if (end.signal.aborted) return;
      return edits ? edits(reason(error)) : fail(error);
    }
    const { unknown, needs_token, failed } = answer;
    if (needs_token) return edit(one, LAST_TIME).catch(fail);
    if (unknown?.secret) {
      const text = `SSH needs an answer, or refused the one that it got: ${unknown.secret.question}`;
      return edits ? edits(text) : edit(one, text).catch(fail);
    }
    if (unknown) return askTrust(unknown, again, back);
    showProblem(failed, again, edits ? () => edits("") : one?.can_edit ? () => edit(one).catch(fail) : null);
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

  function showProblem(text, again, edits) {
    put(make("h1", { textContent: "There is no connection" }), make("p", { id: "error", className: "long", role: "alert", textContent: text }),
      button({ text: "Try again", look: "main", id: "again" }, () => again()),
      ...(edits ? [button({ text: "Edit", look: "quiet", id: "edit" }, edits)] : []),
      button({ text: "Back to the list", look: "quiet", id: "cancel" }, () => showList().catch(fail)));
  }

  return { showList };
}
