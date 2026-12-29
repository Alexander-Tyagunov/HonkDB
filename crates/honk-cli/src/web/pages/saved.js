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
const WHERE = "In the Google Cloud console, Compute Engine > VM instances shows the name and the zone of the machine. The list of projects at the top of the page has the project ID.";
const COMMAND = "For your safety, only the desktop app can set or change this command. This page then connects with it.";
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
function connectionForm(known, keys, note) {
  const { host = "", port = PORT, ssh = null } = known?.fields ?? {};
  const before = ssh;
  const { google = null, command = null } = ssh?.proxy ?? {};
  const saved = (has) => (has ? "saved. Leave this empty to keep it" : "");
  const parts = {
    host: field("host", "Host", { value: host, placeholder: ADDRESS_HINT }),
    port: field("port", "Port", { value: port, inputMode: "numeric" }),
    token: secret("token", "Token", { placeholder: saved(known?.has_token) || "hnk_…", maxLength: 1000 }),
    machine: field("machine", "Name of the machine", { value: google ? ssh.host : "", placeholder: "my-machine" }),
    project: field("project", "Project ID", { value: google?.project ?? "", placeholder: "my-project-123" }),
    zone: field("zone", "Zone", { value: google?.zone ?? "", placeholder: "us-central1-a" }),
    sshHost: field("ssh-host", "SSH host", { value: google ? "" : ssh?.host ?? "", placeholder: ADDRESS_HINT }),
    sshPort: field("ssh-port", "SSH port", { value: ssh?.port ?? SSH_PORT, inputMode: "numeric" }),
    user: field("ssh-user", "SSH user", { value: ssh?.user ?? "", placeholder: "anna" }),
    secret: secret("ssh-secret", "SSH password, or passphrase of the key", {
      placeholder: saved(known?.has_secret) || "only if it needs one", maxLength: 1000 }),
    key: field("ssh-key", "File with the private key, optional", { value: ssh?.key ?? "", placeholder: "~/.ssh/id_ed25519" }),
    name: field("connection-name", "Name (shown only in this app)", { value: known?.name ?? "", maxLength: 60, placeholder: "my website" }),
  };
  const choice = make("datalist", { id: "keys" }, ...keys.map((value) => make("option", { value })));
  parts.key.input.setAttribute("list", "keys");
  parts.key.line.append(choice);
  const tokenText = make("span");
  const tokenHelp = make("p", { className: "hint" }, tokenText, " ",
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
  const ways = { direct: "Direct", google: "Google Cloud tunnel", command: "Custom tunnel command" };
  const start = google ? "google" : command ? "command" : "direct";
  const radios = Object.entries(ways).map(([value, text]) => {
    const input = make("input", { type: "radio", name: "way", id: `way-${value}`, value, checked: value === start });
    input.addEventListener("change", () => draw());
    return { input, line: make("label", { className: "check" }, input, text) };
  });
  const way = () => radios.find(({ input }) => input.checked).input.value;
  const machines = make("div", { className: "part", id: "machines" });
  const wayHint = make("p", { className: "hint", textContent: "Only for a server without a public address." });
  // The account of Google knows all that is necessary, so the fields are there only for a person who wants them.
  const byHand = check("by-hand", "Enter by hand", Boolean(google && !known.has_token));
  byHand.input.addEventListener("change", () => draw());
  const machinePart = make("div", { className: "part" }, parts.machine.line, pair(parts.project, parts.zone), make("p", { className: "hint", textContent: WHERE }));
  const googlePart = make("div", { className: "part" }, machines, byHand.line, machinePart);
  const loginPart = make("div", { className: "part" }, pair(parts.user, parts.sshPort), parts.secret.line, parts.key.line);
  const isGoogle = () => hasSsh.input.checked && way() === "google";
  const commandPart = make("p", { className: "hint" }, ...(command ? [make("code", { textContent: command }), " "] : []), COMMAND);
  const sshPart = make("div", { className: "part" }, make("div", { className: "ways", role: "radiogroup", ariaLabel: "The way to the SSH host" }, ...radios.map(({ line }) => line)),
    wayHint, googlePart, parts.sshHost.line, commandPart, loginPart);
  const databasePart = make("div", { className: "part" }, pair(parts.host, parts.port), parts.token.line, tokenHelp,
    button({ text: "Use a file with the token", look: "quiet", id: "choose-token" }, () => file.click()), file);
  const current = () => ({ name: parts.machine.input.value, project: parts.project.input.value, zone: parts.zone.input.value });
  listMachines(machines, current, ({ name, project, zone }) => {
    // The person can write another name for the connection at each time.
    if ([current().name, ""].includes(parts.name.input.value)) parts.name.input.value = name;
    for (const [part, value] of [["machine", name], ["project", project], ["zone", zone]]) parts[part].input.value = value;
    parts.machine.input.dispatchEvent(new Event("change", { bubbles: true }));
  });
  const draw = () => {
    const isSimple = isGoogle() && !byHand.input.checked;
    for (const part of [machinePart, loginPart, databasePart]) part.hidden = isSimple;
    sshPart.hidden = !hasSsh.input.checked;
    wayHint.hidden = way() === "direct";
    googlePart.hidden = !isGoogle();
    parts.sshHost.line.hidden = isGoogle();
    commandPart.hidden = way() !== "command";
    parts.user.input.placeholder = isGoogle() ? "optional" : "anna";
    parts.key.input.placeholder = isGoogle() ? "Google's key" : "~/.ssh/id_ed25519";
    parts.token.input.placeholder = saved(known?.has_token) || (hasSsh.input.checked ? "optional: HonkDB can make one" : "hnk_…");
    tokenText.textContent = hasSsh.input.checked
      ? "You have none, and the server is yours? Leave this empty. HonkDB makes one there, after your yes."
      : "The key to this database. The person who runs it makes a token there, and sees it one time.";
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
    lines: [parts.name.line, hasSsh.line, sshPart, databasePart, keeps.line, ...(note ? [make("p", { className: "hint", textContent: note })] : [])],
    /** What only the person can correct. */
    problem() {
      if (hasSsh.input.checked && way() === "command" && !command) return COMMAND;
      if (!isGoogle() || current().name.trim()) return "";
      if (byHand.input.checked) return "Write the name of the machine.";
      return machines.querySelector("input") ? "Select your server above." : "Sign in with Google above and select your server.";
    },
    /** Shows all fields, when one of them needs a correction. */
    showAll() {
      byHand.input.checked ||= Boolean(current().name);
      draw();
    },
    draft(id) {
      // Only a connection of version 0.4.0 reads the settings files of ssh, and only for the same host.
      const host = way() === "google" ? value(parts.machine) : value(parts.sshHost);
      const settings = way() !== "google" && host.trim() === before?.host ? before.settings : false;
      const proxy = { direct: null, command: command && { command }, google: { google: { project: value(parts.project), zone: value(parts.zone) } } }[way()];
      const ssh = hasSsh.input.checked
        ? { host, port: value(parts.sshPort), user: value(parts.user), key: value(parts.key).trim() || null, proxy, settings } : null;
      return { id, name: value(parts.name).trim() || (isGoogle() ? value(parts.machine).trim() : ""), fields: { host: value(parts.host), port: value(parts.port), ssh },
        token: value(parts.token), secret: ssh ? value(parts.secret) : "", keeps: keeps.input.checked };
    },
  };
}

/** The button that finds the machines of a Google account. Google asks for the sign-in in a page of its own. The only
 * machine is selected at once. `current` gives the one of the form. */
function listMachines(place, current, select) {
  const look = async (is_new) => {
    place.replaceChildren(make("p", { role: "status", textContent: "Looking for your machines. If Google opens a page, sign in there." }));
    let found;
    try {
      found = await call("/api/google", { is_new });
    } catch (error) {
      found = { failed: error.message };
    }
    if (found.failed) return start(make("p", { className: "problem", role: "alert", textContent: found.failed }), ...helpOf(found.help, () => look(true)));
    if (found.machines.length === 1) select(found.machines[0]);
    const now = current();
    const rows = found.machines.map((machine) => {
      const checked = ["name", "project", "zone"].every((part) => machine[part] === now[part]);
      const input = make("input", { type: "radio", name: "one-machine", checked });
      input.addEventListener("change", () => select(machine));
      const where = make("span", { className: "hint", textContent: `${machine.zone}, ${machine.project}` });
      return make("li", {}, make("label", { className: "check" }, input, machine.name, where));
    });
    place.replaceChildren(make("p", { className: "hint", textContent: `Signed in as ${found.account}` }),
      ...(rows.length > 1 ? [make("p", { textContent: "Select your server:" })] : []),
      ...(rows.length ? [make("ul", { className: "machines" }, ...rows)] : [make("p", { textContent: "This account has no machine that runs." })]),
      button({ text: "Use another account", look: "quiet" }, () => look(true)));
  };
  const start = (...lines) => place.replaceChildren(...lines, button({ text: "Sign in with Google and select your server", look: "quiet", id: "google" }, () => look(false)));
  const { name, project, zone } = current();
  start(...(name ? [make("p", { textContent: `Your server: ${name} (${zone}, ${project})` })] : []));
}

/** What helps when Google's program is missing, or has no account. */
function helpOf(help, signIn) {
  if (!help) return [];
  if (help === "sign_in") return [button({ text: "Sign in to Google", look: "quiet", id: "sign-in-google" }, signIn)];
  return [make("a", { className: "link", href: help, target: "_blank", rel: "noopener noreferrer", textContent: "Get Google's program" })];
}

/** `put(...)` fills the page, `reason(error)` gives the text of an error, and `leave()` signs out. */
export function savedPage({ put, reason, leave, mascot }) {
  const problemLine = () => make("p", { className: "problem", id: "error", hidden: true, role: "alert" });
  const fail = (error) => showList(reason(error));
  let keys = [];
  let note = null;

  async function showList(message = "") {
    const { saved, ...found } = await call("/api/saved");
    ({ keys, note } = found);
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
    const form = old ?? connectionForm(known, keys, note);
    const problem = problemLine();
    if (message) {
      showError(problem, { message });
      form.showAll();
    }
    const send = (path) => {
      const mistake = form.problem();
      if (mistake) return showError(problem, { message: mistake });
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
    // A message is about what was there before.
    element.addEventListener("change", () => showError(problem, null));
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
    const { unknown, needs_token, failed, access, help, renews } = answer;
    if (needs_token) return edit(one, LAST_TIME).catch(fail);
    if (unknown?.secret) {
      const text = `SSH needs an answer, or refused the one that it got: ${unknown.secret.question}`;
      return edits ? edits(text) : edit(one, text).catch(fail);
    }
    if (unknown) return askTrust(unknown, again, back);
    if (access) return askAccess(access, again, back);
    showProblem({ failed, help, renews }, again, edits ? () => edits("") : one?.can_edit ? () => edit(one).catch(fail) : null);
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
  function askAccess({ user, days, google }, again, back) {
    const changes = [];
    if (google) changes.push("Google accepts an SSH key of this computer for your account or project. When this computer has none, Google's program makes one, without a passphrase. A key of the project opens each machine there that takes the keys of the project.");
    if (user) changes.push(`The database gets a new user, ${user}. It can read and change the data, and ends after ${days} days.`);
    changes.push("This computer saves the access, so you do not have to look for a key or a token.");
    put(make("h1", { textContent: "Connect to your server" }), make("p", { textContent: "With Connect, HonkDB does this:" }),
      make("ul", { id: "changes" }, ...changes.map((textContent) => make("li", { textContent }))),
      button({ text: "Connect", look: "main", id: "agree" }, () => again({ access: user ?? "" })),
      button({ text: "Back", look: "quiet", id: "cancel" }, back));
  }

  function showProblem({ failed: text, help, renews }, again, edits) {
    const signIn = async () => {
      put(make("h1", { textContent: "Sign in to Google" }), make("p", { role: "status", textContent: "Sign in on the page that Google opens." }),
        button({ text: "Cancel", look: "quiet", id: "cancel" }, () => showList().catch(fail)));
      const { failed } = await call("/api/google", { is_new: true });
      return failed ? showProblem({ failed }, again, edits) : again();
    };
    put(make("h1", { textContent: "There is no connection" }), make("p", { id: "error", className: "long", role: "alert", textContent: text }),
      ...helpOf(help, () => signIn().catch(fail)),
      ...(renews ? [button({ text: "Get a new access", look: "main", id: "renew" }, () => again({ renews: true, access: undefined }))] : []),
      button({ text: "Try again", look: renews ? "quiet" : "main", id: "again" }, () => again()),
      ...(edits ? [button({ text: "Edit", look: "quiet", id: "edit" }, edits)] : []),
      button({ text: "Back to the list", look: "quiet", id: "cancel" }, () => showList().catch(fail)));
  }

  return { showList };
}
