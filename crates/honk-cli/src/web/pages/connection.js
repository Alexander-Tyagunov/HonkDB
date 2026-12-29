// The form for one connection, in steps: first the way to the database, then only what this way needs, and then it says
// that it is ready. All other fields are under Advanced. The desktop app has the same steps and the same texts.

import { call } from "./session.js";
import { button, make } from "./ui.js";

const PORT = "7600";
const SSH_PORT = "22";
const HERE = "localhost";
const ADDRESS_HINT = "203.0.113.10 or db.example.com";
const WHERE = "In the Google Cloud console, Compute Engine > VM instances shows the name and the zone of the machine. The list of projects at the top of the page has the project ID.";
const OTHER = "A server that needs another tunnel, for example for AWS or Azure: add it in the desktop app or with honk connection add. Then it is in this list too.";
const COMMAND = "For your safety, only the desktop app and honk connection can change this command.";
const TOKENS = "https://honkdb.com/docs/server#where-the-token-comes-from";
const GOOGLE_KEY = "Google accepts an SSH key of this computer. The key can open other machines of the project too. If this computer has no key, Google's program makes one without a passphrase.";

const WAYS = {
  ssh: ["SSH", "You can sign in to the server with SSH. You need no token when HonkDB is there from our Linux package.", "Connect with SSH"],
  google: ["Google Cloud", "Sign in with Google and select your server. You need no address and no key, and no token when HonkDB is there from our Linux package.", "Connect through Google Cloud"],
  address: ["Address and token", "Somebody gave you the host and a token.", "Connect to an address"],
};

/** The last list of the machines, because Google's program needs seconds for it. */
let lastFound = null;

/** An input with its name above it. */
function field(id, text, values = {}) {
  const input = make("input", { id, autocomplete: "off", spellcheck: false, ...values });
  return { input, line: make("div", { className: "field" }, make("label", { htmlFor: id, textContent: text }), input) };
}

const secret = (id, text, values = {}) => field(id, text, { type: "password", autocomplete: "new-password", ...values });
const pair = (...fields) => make("div", { className: "pair" }, ...fields.map(({ line }) => line));
const hint = (textContent) => make("p", { className: "hint", textContent });

/** One of a few large buttons, with a name and a text. */
function choice(id, name, text, action) {
  const element = make("button", { type: "button", className: "choice", id }, make("b", { textContent: name }), make("small", { textContent: text }));
  element.addEventListener("click", action);
  return element;
}

/** What the next click changes outside of this computer. `user` is a new one of the database. */
export function changesOf({ user, days, google }) {
  return [
    ...(google ? [GOOGLE_KEY] : []),
    ...(user ? [`The database gets a new user, ${user}. It can read and change the data for ${days} days. After that, one click on Get a new access makes a new one.`] : []),
  ];
}

/** An error. The text of a program is closed under the words for a person. */
export function problemOf(text, values) {
  const [words, details] = text.split("\n\nDetails:\n");
  return make("div", { className: "problem", role: "alert", ...values }, make("p", { textContent: words }),
    ...(details ? [make("details", {}, make("summary", { textContent: "Details" }), make("p", { className: "hint", textContent: details }))] : []));
}

/** What helps when Google's program is missing, or has no account. */
export function helpOf(help, signIn) {
  if (!help || help === "token") return [];
  if (help === "sign_in") return [button({ text: "Sign in to Google", look: "main", id: "sign-in-google" }, signIn)];
  return [make("a", { className: "button", href: help, target: "_blank", rel: "noopener noreferrer", textContent: "Get Google's program" })];
}

/** `known` is the answer to `/api/connection`, for a connection that is there. `keys` has the files of `ssh` on this
 * computer, and `access` has the name of the user that a server without a token gets. `changed()` runs after each
 * change of the person. */
export function connectionForm({ known, keys, note, access, changed }) {
  const { host = "", port = PORT, ssh = null } = known?.fields ?? {};
  const before = ssh;
  const { google = null, command = null } = ssh?.proxy ?? {};
  const saved = (has) => (has ? "saved. Leave this empty to keep it" : "");
  const parts = {
    host: field("host", "Host", { value: host || (ssh ? HERE : "") }),
    port: field("port", "Port", { value: port, inputMode: "numeric" }),
    token: secret("token", "Token", { maxLength: 1000 }),
    machine: field("machine", "Name of the machine", { value: google ? ssh.host : "", placeholder: "my-machine" }),
    project: field("project", "Project ID", { value: google?.project ?? "", placeholder: "my-project-123" }),
    zone: field("zone", "Zone", { value: google?.zone ?? "", placeholder: "us-central1-a" }),
    sshHost: field("ssh-host", "SSH host", { value: google ? "" : ssh?.host ?? "", placeholder: ADDRESS_HINT }),
    sshPort: field("ssh-port", "SSH port", { value: ssh?.port ?? SSH_PORT, inputMode: "numeric" }),
    user: field("ssh-user", "SSH user", { value: ssh?.user ?? "" }),
    secret: secret("ssh-secret", "SSH password or passphrase", { placeholder: saved(known?.has_secret) || "only if it needs one", maxLength: 1000 }),
    key: field("ssh-key", "File with the private key", { value: ssh?.key ?? "" }),
    name: field("connection-name", "Name (shown only in this app), optional", { value: known?.name ?? "", maxLength: 60, placeholder: "my website" }),
  };
  const value = (name) => parts[name].input.value.trim();
  const set = (values) => Object.entries(values).forEach(([name, text]) => (parts[name].input.value = text));
  parts.key.input.setAttribute("list", "keys");
  parts.key.line.append(make("datalist", { id: "keys" }, ...keys.map((value) => make("option", { value }))));
  const file = make("input", { type: "file", id: "token-file", hidden: true });
  file.addEventListener("change", async () => {
    // The page reads the file. Only its token goes to the server, with the rest of the form.
    const text = (await file.files[0]?.slice(0, 65536).text()) ?? "";
    const token = text.match(/hnk_[A-Za-z0-9_]+/)?.[0] ?? "";
    set({ token });
    file.value = "";
    changed(token ? "" : "This file has no token of honk serve.");
  });
  const tokenHelp = make("p", { className: "hint" }, "The person who runs the database makes a token there, and sees it one time. ",
    make("a", { href: TOKENS, target: "_blank", rel: "noopener noreferrer", textContent: "Where do I get one?" }));
  const tokenPart = [parts.token.line, tokenHelp, button({ text: "Use a file with the token", look: "quiet", id: "choose-token" }, () => file.click()), file];
  // The color tells the databases apart. Its word is for a person who cannot see it.
  const colors = make("fieldset", { className: "colors", id: "colors" }, make("legend", { textContent: "Color, optional" }),
    ...["", "red", "amber", "green", "blue", "violet", "pink"].map((value) => {
      const name = value ? value[0].toUpperCase() + value.slice(1) : "No color";
      const input = make("input", { type: "radio", name: "color", value, checked: value === (known?.color ?? ""), ariaLabel: name, title: name });
      if (value) input.dataset.color = value;
      return input;
    }));
  const label = make("div", { className: "part", id: "label" }, parts.name.line, colors);
  const keeps = make("input", { id: "keeps", type: "checkbox", checked: true });
  const keepsLine = [make("label", { className: "check" }, keeps, "Save the token and the password on this computer"), ...(note ? [hint(note)] : [])];

  let way = google ? "google" : command ? "command" : ssh ? "ssh" : known ? "address" : null;
  let last = way;
  const hasSsh = () => way !== null && way !== "address";
  const main = make("div", { className: "part" });
  const more = make("div", { className: "part" });
  const advanced = make("details", { id: "advanced", open: Boolean(known && !known.has_token) }, make("summary", { textContent: "Advanced" }), more);

  // The machines of a Google account.
  const machines = make("div", { className: "part", id: "machines" });
  let found = null;
  let search = null;
  let byHand = false;
  let isChanging = false;
  const select = ({ name, project, zone }) => {
    // The person can write another name for the connection at each time.
    if (["", value("machine")].includes(value("name"))) set({ name });
    // Another machine can have another user.
    if (name !== value("machine") || project !== value("project") || zone !== value("zone")) set({ user: "", key: "", secret: "" });
    set({ machine: name, project, zone });
    isChanging = false;
    draw();
  };
  const look = async (is_new) => {
    search?.abort();
    const own = (search = new AbortController());
    [found, lastFound] = [null, null];
    showMachines();
    changed();
    let answer;
    try {
      answer = await call("/api/google", { is_new }, own.signal);
    } catch (error) {
      answer = { failed: error.message };
    }
    if (own.signal.aborted) return;
    search = null;
    found = answer;
    if (!answer.failed) lastFound = answer;
    if (answer.machines?.length === 1 && !value("machine")) return select(answer.machines[0]);
    showMachines();
    changed();
  };
  const hand = () => button({ text: "Enter the names by hand", look: "link", id: "by-hand" }, () => {
    [byHand, isChanging] = [true, false];
    draw();
  });
  function showMachines() {
    if (value("machine") && !isChanging) {
      const [name, where] = [value("machine"), `${value("zone")}, ${value("project")}`];
      return machines.replaceChildren(make("div", { className: "chosen", id: "chosen" }, make("b", { textContent: name }), make("small", { textContent: where }),
        ...(found?.account ? [make("small", { textContent: `Signed in as ${found.account}` })] : []),
        button({ text: "Change the server", look: "quiet", id: "change-server" }, () => {
          isChanging = true;
          draw();
        })));
    }
    if (search) return machines.replaceChildren(make("p", { className: "waiting", role: "status", textContent: "Looking for your servers. If Google opens a page, sign in there." }), hand());
    const again = make("div", { className: "row" }, button({ text: "Look again", look: "quiet", id: "google" }, () => look(false)),
      button({ text: "Use another account", look: "quiet" }, () => look(true)), hand());
    if (!found) return machines.replaceChildren(again);
    if (found.failed) return machines.replaceChildren(problemOf(found.failed), ...helpOf(found.help, () => look(true)), again);
    const rows = found.machines.map((one) => make("li", {}, choice("", one.name, `${one.zone}, ${one.project}`, () => select(one))));
    machines.replaceChildren(...(rows.length ? [make("p", { textContent: "Select your server:" }), make("ul", { className: "machines" }, ...rows)]
      : [make("p", { textContent: "This account has no machine that runs." })]), hint(`Signed in as ${found.account}`), again);
  }

  /** The first address that a person writes is the one of the computer, so it stays the one to reach. */
  function go(next) {
    const [old, now] = [last !== null && last !== "address", next !== "address"];
    if (old && !now && value("host") === HERE) set({ host: value("sshHost"), sshHost: "" });
    else if (now && !old && !(value("sshHost") && value("host"))) set({ sshHost: value("sshHost") || value("host"), host: HERE });
    [way, last] = [next, next];
    draw();
    main.querySelector("input")?.focus();
  }

  function draw() {
    if (way !== "google") {
      search?.abort();
      search = null;
    }
    advanced.hidden = way === null;
    // First the server, and then what the person calls it.
    label.hidden = way === null || (way === "google" && !value("machine"));
    if (way === null) {
      const choices = Object.entries(WAYS).map(([key, [name, text]]) => choice(`way-${key}`, name, text, () => go(key)));
      main.replaceChildren(make("p", { textContent: "How do you reach your database?" }), ...choices, hint(OTHER));
      return changed();
    }
    const isGoogle = way === "google";
    const login = [pair(parts.user, parts.secret), parts.key.line];
    const database = [parts.sshPort.line, pair(parts.host, parts.port), ...tokenPart];
    parts.host.line.firstChild.textContent = hasSsh() ? "Database host, as the SSH host sees it" : "Host";
    parts.host.input.placeholder = hasSsh() ? HERE : ADDRESS_HINT;
    parts.user.input.placeholder = isGoogle ? "the one of Google" : "anna";
    parts.key.input.placeholder = isGoogle ? "Google's key" : "the usual one";
    parts.token.input.placeholder = saved(known?.has_token) || (hasSsh() ? "optional: HonkDB can make one" : "hnk_…");
    if (way === "address") {
      main.replaceChildren(pair(parts.host, parts.port), ...tokenPart);
      more.replaceChildren(...keepsLine);
    } else if (isGoogle) {
      main.replaceChildren(...(byHand ? [parts.machine.line, pair(parts.project, parts.zone), hint(WHERE),
        button({ text: "Select it from a list", look: "quiet", id: "from-list" }, () => {
          [byHand, isChanging] = [false, true];
          draw();
        })] : [machines]));
      more.replaceChildren(...login, ...database, ...keepsLine);
      if (!byHand) {
        found ??= lastFound;
        if (!search && !found && (isChanging || !value("machine"))) look(false);
        else showMachines();
      }
    } else {
      const own = way === "command" ? [make("p", { className: "hint" }, "This connection uses the command ", make("code", { textContent: command }), ". ", COMMAND)] : [];
      main.replaceChildren(...own, parts.sshHost.line, ...login);
      more.replaceChildren(...database, ...keepsLine);
    }
    changed();
  }

  return {
    lines: [main, label, advanced],
    draw,
    focus: () => (known && !known.has_token ? parts.token.input : main.querySelector("input:not([hidden])"))?.focus(),
    title: () => (way === null ? "Connect to a cloud database" : known ? "Edit the connection" : WAYS[way][2]),
    /** Back to the choice of the way. The fields keep their texts. */
    back() {
      way = null;
      draw();
    },
    hasWay: () => way !== null,
    /** Ends a search that goes on. */
    leave() {
      search?.abort();
      search = null;
    },
    /** The wrong field can be there. */
    showAll() {
      advanced.open = true;
    },
    /** For a server that cannot make a token. */
    askToken() {
      advanced.open = true;
      parts.token.input.focus();
    },
    /** What the person has to do next. Empty when the page can connect. */
    missing() {
      if (way === null) return "Select how you reach your database.";
      if (way === "address") {
        if (!value("host")) return "Write the host.";
        return value("token") || known?.has_token ? "" : "Paste a token, or read it from a file.";
      }
      if (way !== "google") return value("sshHost") ? "" : "Write the SSH host.";
      if (value("machine") && !isChanging) return "";
      if (byHand) return "Write the name of the machine.";
      if (search) return "Your servers appear above.";
      if (found?.failed && found.help?.startsWith("https:")) return "Install Google's program, and then look again.";
      return found?.machines?.length ? "Select your server above." : "Sign in with Google and select your server.";
    },
    /** What Connect changes outside of this computer. */
    changes() {
      const user = hasSsh() && !value("token") && !known?.has_token ? access.user : null;
      return { user, days: access.days, google: way === "google" && !(value("user") && value("key")) };
    },
    draft(id) {
      // Only a connection of version 0.4.0 reads the settings files of ssh, and only for the same host.
      const host = way === "google" ? value("machine") : value("sshHost");
      const settings = way !== "google" && host === before?.host ? before.settings : false;
      const proxy = { ssh: null, command: { command }, google: { google: { project: value("project"), zone: value("zone") } } }[way];
      const ssh = hasSsh() ? { host, port: value("sshPort"), user: value("user"), key: value("key") || null, proxy, settings } : null;
      return { id, name: value("name") || (way === "google" ? host : ""), color: colors.querySelector(":checked").value || null, fields: { host: value("host"), port: value("port"), ssh },
        token: parts.token.input.value, secret: ssh ? parts.secret.input.value : "", keeps: keeps.checked };
    },
  };
}
