// The way to a database through the account of a person at a cloud: the cloud, then the project, then the database. A step
// that is done keeps its line, so that the person can change it. The desktop app has the same steps and the same texts.
// Others can write the names in a project, so a name always stays a text.

import { call } from "./session.js";
import { button, make } from "./ui.js";

/** There is one cloud now. The answers of the server have no part that only one cloud has. */
const PROVIDER = ["google", "Google Cloud"];
/** With more lines, a person writes a part of the name instead. */
const MANY = 8;
/** The last answers, because the program of a cloud needs seconds for them. */
const kept = { account: null, servers: new Map() };

const hint = (textContent) => make("p", { className: "hint", textContent });
const waiting = (textContent) => make("p", { className: "waiting", role: "status", textContent });

/** One of a few large buttons, with a name and a text. */
export function choice(id, name, text, action) {
  const element = make("button", { type: "button", className: "choice", id }, make("b", { textContent: name }), make("small", { textContent: text }));
  element.addEventListener("click", action);
  return element;
}

/** `current()` is the selected machine, `select(machine)` takes another one, whose name is empty after a change of the
 * project, `byHand()` shows the fields for the names, and `changed()` runs after each answer. `problem(text, help, signIn)`
 * makes the parts of an error. */
export function cloudPicker({ current, select, byHand, changed, problem }) {
  const [provider, providerName] = PROVIDER;
  const element = make("div", { className: "part", id: "cloud" });
  let project = "";
  let account = null;
  let servers = null;
  // The step that the person changes: "project" or "server". Then nothing is selected without a click.
  let changes = null;
  let hasBegun = false;
  // The account ended during the connection. The selected server stays, and only the sign-in is missing.
  let isOut = false;
  const searches = { account: null, servers: null };

  const stop = (name) => {
    searches[name]?.abort();
    searches[name] = null;
  };
  /** Asks the server. Returns `null` when a newer question took its place. */
  const ask = async (name, body) => {
    stop(name);
    const own = (searches[name] = new AbortController());
    let answer;
    try {
      answer = await call(`/api/${name}`, { provider, ...body }, own.signal);
    } catch (error) {
      answer = { failed: error.message };
    }
    if (own.signal.aborted) return null;
    searches[name] = null;
    return answer;
  };
  const show = () => {
    draw();
    changed();
  };

  /** Asks for the servers of the selected project, and of no other one. */
  async function lookIn() {
    stop("servers");
    servers = kept.servers.get(project) ?? null;
    if (!project) return;
    if (!servers) {
      const asked = project;
      const answer = await ask("servers", { project });
      if (!answer) return;
      servers = answer;
      if (!answer.failed) kept.servers.set(asked, answer);
    }
    // The only one that it can be needs no click.
    if (servers.only && !changes && !current().name) return select(servers.only);
    show();
  }

  async function lookFor(is_new) {
    account = null;
    const answer = await ask("account", { is_new });
    if (!answer) return;
    account = answer;
    if (!answer.failed) {
      kept.account = answer;
      const { projects, is_cut } = answer;
      isOut = false;
      if (project && !is_cut && !projects.some(({ id }) => id === project)) {
        // The project of the last time belongs to another account.
        [project, servers] = ["", null];
        stop("servers");
        if (current().name) select({ name: "", project, zone: "" });
      }
      if (!project && !changes && projects.length === 1) return take(projects[0].id);
      // The question before the sign-in had no account.
      if (servers?.failed) lookIn();
    }
    show();
  }

  /** With `is_new`, the person first signs in with another account. */
  function look(is_new) {
    kept.account = null;
    kept.servers.clear();
    if (is_new) {
      [project, servers, changes] = ["", null, "project"];
      stop("servers");
    } else lookIn();
    lookFor(is_new);
    show();
  }

  /** The way out of an error. After an end during the connection, the selected server stays. */
  function signIn() {
    if (!isOut) return look(true);
    lookFor(true);
    show();
  }

  /** The person selected a project. */
  function take(id) {
    if (id === project) {
      changes = null;
      return show();
    }
    [project, changes] = [id, null];
    // The next form starts there. Without this, the person only selects it again.
    call("/api/project", { provider, project }).catch(() => {});
    select({ name: "", project, zone: "" });
    lookIn();
    show();
  }

  /** A step that is done. */
  const done = (id, name, value, detail, change) => make("div", { className: "chosen", id }, make("small", { textContent: name }), make("b", { textContent: value }),
    ...(detail ? [make("small", { textContent: detail })] : []), ...(change ? [button({ text: change[0], look: "link" }, change[1])] : []));
  /** The step of now. */
  const open = (name, ...parts) => make("div", { className: "part step" }, make("small", { textContent: name }), ...parts);
  /** The rows, with a field for a part of the name when there are many. `row(one)` makes a button. */
  const rows = (all, text, row) => {
    const items = all.map((one) => {
      const line = make("li", {}, row(one));
      return { line, words: `${one.name}\n${one.id ?? one.zone}`.toLowerCase() };
    });
    const list = make("ul", { className: "machines" }, ...items.map(({ line }) => line));
    const filter = (value) => {
      const part = value.trim().toLowerCase();
      let count = 0;
      for (const { line, words } of items) {
        line.hidden = !words.includes(part);
        if (!line.hidden) count += 1;
      }
      return count;
    };
    return { list, filter };
  };
  const finder = (name, count, filter) => {
    if (count <= MANY) return [];
    const input = make("input", { type: "search", placeholder: name, ariaLabel: name, autocomplete: "off", spellcheck: false, id: "find" });
    const none = make("p", { hidden: true, role: "status", textContent: "Nothing has this name." });
    // The form does not take this field for a change of the connection.
    input.addEventListener("input", (event) => {
      event.stopPropagation();
      none.hidden = filter(input.value) > 0;
    });
    input.addEventListener("keydown", (event) => event.key === "Enter" && event.preventDefault());
    return [input, none];
  };

  function projectStep() {
    if (project && changes !== "project") {
      const name = account?.projects?.find(({ id }) => id === project)?.name || project;
      return done("chosen-project", "Project", name, name === project ? "" : project, ["Change the project", () => {
        changes = "project";
        if (!account) {
          account = kept.account;
          if (!account) lookFor(false);
        }
        show();
      }]);
    }
    if (!account || account.failed) return open("Project");
    const { projects, is_cut } = account;
    if (!projects.length) return open("Project", make("p", { textContent: "This account sees no project. Use another account, or ask the owner of the project for access." }));
    const { list, filter } = rows(projects, "", ({ id, name }) => choice("", name || id, id, () => take(id)));
    return open("Project", make("p", { textContent: "Select your project:" }), ...finder("Find a project", projects.length, filter), list,
      ...(is_cut ? [hint("Only the first projects are here. Enter the names by hand for another one.")] : []));
  }

  function serverStep() {
    const { name, zone } = current();
    if (name && changes !== "server") {
      return done("chosen", "Database", name, zone, ["Change the database", () => {
        changes = "server";
        if (!servers) lookIn();
        show();
      }]);
    }
    if (searches.servers) return open("Database", waiting("Looking for the databases of this project."));
    if (!servers || servers.failed) return open("Database");
    const all = servers.servers;
    if (!all.length) return open("Database", make("p", { textContent: "No machine runs in this project. Select another project, or start your server in Google Cloud." }));
    const row = (one) => choice("", one.name, one.zone, () => {
      changes = null;
      select({ name: one.name, project, zone: one.zone });
    });
    const honk = all.filter(({ has_honk }) => has_honk);
    // The cloud lists computers, and nothing says what runs there.
    if (!honk.length) {
      const { list, filter } = rows(all, "", row);
      return open("Database", make("p", { textContent: "Google does not say which machine has HonkDB. Select yours:" }), ...finder("Find a machine", all.length, filter), list);
    }
    const [first, others] = [honk, all.filter(({ has_honk }) => !has_honk)].map((part) => rows(part, "", row));
    const count = all.length - honk.length;
    const title = make("summary", { textContent: `Other machines (${count})` });
    const more = make("details", { id: "others", hidden: !count }, title, others.list);
    const filter = (value) => {
      const found = others.filter(value);
      // A name that the person looks for can be there.
      more.open = Boolean(value.trim());
      more.hidden = !found;
      title.textContent = `Other machines (${found})`;
      return first.filter(value) + found;
    };
    return open("Database", make("p", { textContent: "Select your database:" }), ...finder("Find a machine", all.length, filter), first.list, more);
  }

  function draw() {
    const failed = searches.account ? null : [account, servers].find((answer) => answer?.failed);
    // A server of a saved connection is there before anybody asks for the account.
    const isDone = !failed?.help && !searches.account && (account?.name || !account);
    const parts = [isDone ? done("chosen-provider", "Provider", providerName, account?.name ?? "", account?.name ? ["Use another account", () => look(true)] : null)
      : open("Provider", make("b", { textContent: providerName }))];
    if (searches.account) parts.push(waiting("Looking for your projects. If a page opens in your browser, sign in there."));
    if (failed) parts.push(...problem(failed.failed, isOut ? "sign_in" : failed.help, signIn));
    parts.push(projectStep());
    if (project && changes !== "project") parts.push(serverStep());
    if ((!current().name || changes) && !searches.account) {
      parts.push(make("div", { className: "row" }, button({ text: "Look again", look: "quiet", id: "look-again" }, () => look(false)),
        button({ text: "Enter the names by hand", look: "link", id: "by-hand" }, byHand)));
    }
    element.replaceChildren(...parts);
  }

  return {
    element,
    draw,
    /** The first questions of a form. The one for the project of the last time goes out together with the one for all
     * projects, so a person who comes back waits only for the longer one. */
    begin(last) {
      if (hasBegun) return;
      hasBegun = true;
      if (current().name) {
        project = current().project;
        return;
      }
      project = last ?? "";
      account = kept.account;
      if (!account) lookFor(false);
      lookIn();
    },
    /** Ends the searches that go on. */
    leave() {
      if (searches.account || searches.servers) hasBegun = false;
      stop("account");
      stop("servers");
    },
    /** Opens the first step again after an error of the connection. */
    signOut(failed) {
      kept.account = null;
      kept.servers.clear();
      project = current().project;
      account = { failed, help: "sign_in" };
      [isOut, hasBegun, changes] = [true, true, null];
      show();
    },
    /** The next step of the person. Empty when all is selected. */
    missing() {
      if (current().name && !changes) return !isOut ? "" : searches.account ? "Sign in on the page in your browser." : "Sign in to Google.";
      const help = [account, servers].find((answer) => answer?.failed)?.help;
      if (help?.startsWith("https:")) return "Install Google's program, and then look again.";
      if (help === "sign_in") return "Sign in, and select your project.";
      if (changes === "project" || !project) {
        if (account?.projects) return account.projects.length ? "Select your project above." : "Use an account with a project.";
        return searches.account ? "Your projects appear above." : "Sign in, and select your project.";
      }
      if (searches.servers) return "Your databases appear above.";
      return servers?.servers?.length === 0 ? "Select a project with a machine that runs." : "Select your database above.";
    },
  };
}
