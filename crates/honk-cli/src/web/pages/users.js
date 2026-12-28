// The users of one database, on the start page. No page of a database can do this. Each name here is from a file
// that others can change, so it always stays a text.

import { call } from "./session.js";
import { button, make, plural } from "./ui.js";

const ROLES = {
  read: "Reads everything",
  write: "Reads and writes everything",
  admin: "Admin",
  backup: "Makes backups, and nothing else",
};
const NOTES = { none: "", use: "Can use agent knowledge", add: "Can use and add agent knowledge" };
/** The choice that makes a new role. No role has this name, because of the space. */
const SOME = "some collections";
const ADMIN = "Only the command honk user changes an admin.";

const access = (user) => (user.role ? ROLES[user.role] : `Role ${user.database_role}`);
const kind = (user) => (user.person ? "person" : "app");

function field(text, input) {
  return [make("label", { htmlFor: input.id, textContent: text }), input];
}

function select(id, options, value) {
  const list = make("select", { id }, ...options.map(([value, textContent]) => make("option", { value, textContent })));
  if (value !== undefined) list.value = value;
  return list;
}

/** The rule for some collections, or null when the person selected none. */
function ruleOf(choices) {
  const names = (right) => choices.filter(({ value }) => value === right).map(({ dataset }) => dataset.name);
  const parts = ["read", "write"].map((right) => [right, names(right)]).filter(([, names]) => names.length);
  return parts.map(([right, names]) => `${right} ${names.join(", ")}`).join("; ") || null;
}

/** A name for the new role. `taken` also has the missing roles of users: such a user would get the new one. */
function freeName(user, taken) {
  const start = `${user.replace(/[^A-Za-z0-9]+/g, "_").replace(/^([^A-Za-z]|$)/, "user_$1").slice(0, 40)}_access`;
  const isTaken = (name) => taken.some((other) => other.toLowerCase() === name.toLowerCase());
  let name = start;
  for (let number = 2; isTaken(name); number++) name = `${start}_${number}`;
  return name;
}

/** The parts of the form that say what a user can see. `read()` gives the order for them, and `rule` for a new role. */
function rights(found, user) {
  const { roles, collections, memory } = found;
  const own = roles.filter((role) => !role.is_broken).map((role) => [role.name, `Role ${role.name}: ${role.rule}`]);
  const now = user?.role ?? user?.database_role;
  // A role that is missing or does not work gives no access. Only a choice of the person may change this.
  if (now && !ROLES[now] && !own.some(([name]) => name === now)) own.unshift([now, `As now: role ${now}, which does not work`]);
  const all = [["read", ROLES.read], ["write", ROLES.write], ...(collections.length || memory ? [[SOME, "Only some collections"]] : []),
    ["backup", ROLES.backup], ...own];
  const role = select("role", all, now ?? "read");
  const choices = [...collections, ...(memory ? [memory] : [])].map((name) => {
    const choice = select(`right-${name}`, [["none", "No access"], ["read", "Reads"], ["write", "Reads and writes"]]);
    choice.dataset.name = name;
    return choice;
  });
  const lines = choices.map((choice) => make("div", { className: "line" },
    ...field(choice.dataset.name === memory ? `Agent knowledge (${memory})` : choice.dataset.name, choice)));
  const some = make("fieldset", { className: "some" }, make("legend", { textContent: "Collections" }), ...lines);
  const notes = select("knowledge", [["none", "Hidden"], ["use", "Can use it"], ["add", "Can use it and add to it"]], user?.knowledge ?? "none");
  const notesLine = make("div", { className: "part" }, ...field("Agent knowledge", notes));
  const draw = () => {
    some.hidden = role.value !== SOME;
    notesLine.hidden = !["read", "write"].includes(role.value);
    notes.lastElementChild.disabled = role.value !== "write";
    if (notes.value === "add" && role.value !== "write") notes.value = "use";
  };
  role.addEventListener("change", draw);
  draw();
  return {
    parts: [...field("Access", role), some, notesLine],
    /** For a user that is there, `null` is as it is now, also when somebody else changed it in the meantime. */
    changes() {
      const { rule, role, knowledge } = this.read();
      return { rule, role: role === now ? null : role, knowledge: knowledge === user.knowledge ? null : knowledge };
    },
    read() {
      const rule = role.value === SOME ? ruleOf(choices) : null;
      if (role.value === SOME && !rule) throw Object.assign(new Error("Select at least one collection."), { status: 400 });
      return { rule, role: role.value, knowledge: notesLine.hidden ? "none" : notes.value };
    },
  };
}

/**
 * Shows the users of the database `at`. `put(...)` fills the page, `back()` leaves it, and `reason(error)` gives the
 * text of an error.
 */
export async function showUsers({ at, name, put, back, reason }) {
  const place = { database: at };
  const again = () => showUsers({ at, name, put, back, reason });
  const show = (...parts) => put(make("div", { className: "users" }, ...parts));
  const title = (text) => make("h1", { textContent: text, tabIndex: -1 });
  const found = await call("/api/users", place);
  const { users, roles } = found;
  /** The key ring signs each change on a server, and only its password opens this key. */
  const password = found.wants_password
    ? make("input", { id: "ring", type: "password", autocomplete: "current-password", required: true }) : null;
  const signed = () => (password ? { password: password.value } : {});

  /** Sends what a form wants. Each error stays in the form. */
  function form(heading, parts, action, work) {
    const problem = make("p", { id: "error", role: "alert" });
    const send = make("button", { className: "main", textContent: action });
    if (password) password.value = "";
    const element = make("form", { className: "users" }, title(heading), ...parts,
      ...(password ? field("Password of your key ring", password) : []), problem,
      make("footer", {}, button({ text: "Cancel", look: "quiet" }, () => again().catch(fail)), send));
    const fail = (error) => (problem.textContent = reason(error));
    element.addEventListener("submit", async (event) => {
      event.preventDefault();
      send.disabled = true;
      problem.textContent = "";
      try {
        await work();
      } catch (error) {
        fail(error);
        send.disabled = false;
      }
    });
    put(element);
    element.querySelector("input, select, button")?.focus();
  }

  const change = (order) => call("/api/change-user", { ...place, order, ...signed() });

  /** Makes the role first. When the user then fails, a second try uses the same role. */
  function roleMaker() {
    let made = null;
    return async (user, { rule, role }) => {
      if (!rule) return role;
      if (made?.rule !== rule) {
        const taken = [...roles, ...(made ? [made] : [])].map(({ name }) => name);
        const name = freeName(user, [...taken, ...users.map((user) => user.database_role).filter(Boolean)]);
        await call("/api/add-role", { ...place, name, rule, ...signed() });
        made = { name, rule };
      }
      return made.name;
    };
  }

  /** Shows a new token or a one-time password. Nobody can read it again. */
  function showSecret(user, { token, password }) {
    const secret = token ?? password;
    const text = token
      ? `This is the token of ${user}. You see it only now, so copy it to the app.`
      : `This is the one-time password of ${user}. It works one time in the next 24 hours, with the command honk login add.`;
    const said = make("p", { role: "status" });
    const copy = button({ text: "Copy", look: "main", id: "copy" }, async () => {
      try {
        await navigator.clipboard.writeText(secret);
        said.textContent = "Copied.";
      } catch {
        said.textContent = "The browser did not permit the copy. Select the text above.";
      }
    });
    show(title(token ? "New token" : "One-time password"), make("p", { textContent: text }),
      make("code", { id: "secret", textContent: secret }), said,
      make("footer", {}, button({ text: "Done", look: "quiet", id: "done" }, () => again().catch(problem)), copy));
    copy.focus();
  }

  function add() {
    const user = make("input", { id: "name", autocomplete: "off", required: true, maxLength: 64, pattern: "[A-Za-z0-9_.@+\\-]+",
      title: "Letters, digits and - _ . @ +", spellcheck: false });
    const type = select("kind", [["app", "An app, which gets a token"], ["person", "A person, who gets a one-time password"]]);
    const days = select("days", [["30", "After 30 days"], ["90", "After 90 days"], ["365", "After one year"], ["", "Never"]], "90");
    type.addEventListener("change", () => (days.value = type.value === "person" ? "" : "90"));
    const part = rights(found);
    const reuse = make("input", { id: "again", type: "checkbox" });
    const reuseLine = make("label", { className: "check", hidden: true }, reuse,
      "Use the name of a removed user again. A role can give the new user the records of the earlier one.");
    const roleOf = roleMaker();
    form(`Add a user to ${name}`, [...field("Name", user), ...field("Who is it?", type), ...part.parts, ...field("Stops", days), reuseLine],
      "Add the user", async () => {
        const wish = part.read();
        const role = await roleOf(user.value, wish);
        try {
          showSecret(user.value, await change({ op: "add", name: user.value, person: type.value === "person", role,
            knowledge: wish.knowledge, days: days.value ? Number(days.value) : null, again: reuse.checked }));
        } catch (error) {
          if (!/--again/.test(error.message)) throw error;
          reuseLine.hidden = false;
          throw Object.assign(new Error("A user that is removed had this name. Use another name, or select the box."), { status: 400 });
        }
      });
  }

  function edit(user) {
    const part = rights(found, user);
    const days = select("days", [["keep", user.last_day ? `As now, on ${user.last_day}` : "As now, never"], ["30", "In 30 days"], ["90", "In 90 days"],
      ["365", "In one year"], ["", "Never"]]);
    const roleOf = roleMaker();
    form(`Change ${user.name}`, [...part.parts, ...field("Stops", days)], "Save", async () => {
      const wish = part.changes();
      if (!wish.role && !wish.knowledge && days.value === "keep") return again();
      const role = await roleOf(user.name, wish);
      // The rule of a role decides about the notes.
      const isOwn = !ROLES[role ?? user.role];
      await change({ op: "change", name: user.name, role, knowledge: isOwn ? null : wish.knowledge,
        days: Number(days.value) || null, no_end: days.value === "" });
      await again();
    });
  }

  function remove(user) {
    form(`Remove ${user.name}?`, [make("p", { textContent: `The ${kind(user)} ${user.name} can do nothing in ${name} from its next request.` })],
      "Remove", async () => {
        await change({ op: "remove", name: user.name });
        await again();
      });
  }

  function renew(user) {
    const text = user.person
      ? `${user.name} gets a one-time password for one more computer. The other computers go on.`
      : `The token that ${user.name} has now stops at once.`;
    form(user.person ? `Add a computer for ${user.name}?` : `New token for ${user.name}?`, [make("p", { textContent: text })], "Go on", async () =>
      showSecret(user.name, await change(user.person ? { op: "invite", name: user.name } : { op: "token", name: user.name })));
  }

  function forget(user, computer) {
    form(`Remove the computer ${computer.name}?`, [make("p", { textContent: `${user.name} cannot use ${name} on it any more.` })], "Remove", async () => {
      await change({ op: "forget", name: user.name, computer: computer.name });
      await again();
    });
  }

  function entry(user) {
    const rule = roles.find((role) => role.name === user.database_role);
    const facts = [rule?.rule, rule?.is_broken && "This role does not work now, so the user can do nothing.",
      user.role !== "admin" && NOTES[user.knowledge], user.publish && "Can publish live views",
      user.last_day ? `Stops on ${user.last_day}` : "Has no end", user.used && `Used or made on ${user.used}`,
      user.can_join_until && "Has a one-time password that nobody used yet"];
    const computers = user.computers.map((computer) => make("li", { className: "line" }, `Computer ${computer.name}, used or made on ${computer.used}`,
      ...(user.role === "admin" ? [] : [button({ text: "Remove", look: "link" }, () => forget(user, computer))])));
    const actions = user.role === "admin" ? [make("p", { className: "note", textContent: ADMIN })] : [make("footer", {},
      button({ text: "Remove", look: "quiet" }, () => remove(user)),
      button({ text: user.person ? "Add a computer" : "New token", look: "quiet" }, () => renew(user)),
      button({ text: "Change", look: "quiet" }, () => edit(user)))];
    return make("li", {}, make("details", {},
      make("summary", {}, make("b", { textContent: user.name }), make("span", { textContent: `${kind(user)}, ${access(user)}` })),
      make("ul", {}, ...facts.filter(Boolean).map((textContent) => make("li", { textContent })), ...computers), ...actions));
  }

  const problem = (error) => show(title("This did not work"), make("p", { id: "error", role: "alert", textContent: reason(error) }),
    button({ text: "Try again", look: "main" }, () => again().catch(problem)));

  const heading = title(`Users of ${name}`);
  const when = password ? "" : " A user counts when a server opens this database, with honk serve.";
  show(heading,
    make("p", { className: "note", textContent: users.length
      ? `${plural(users.length, "user")}.${when}`
      : `There is no user yet. Give each app its own, with only the access that it needs.${when}` }),
    make("ul", { className: "user-list" }, ...users.map(entry)),
    make("footer", {}, button({ text: "All databases", look: "quiet", id: "back" }, back), button({ text: "Add a user", look: "main", id: "add" }, add)));
  heading.focus();
}
