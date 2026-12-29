// The databases that one `honk web-view` opened. Each one has its own page at its own address, so this list
// is only a way to go there. It never has data of another database.

import { button, make, showError, unsaved } from "./ui.js";
import { ADDRESS, call, findHome } from "./session.js";

const TITLE = "HonkDB";

/** The list for the side. It is hidden when there is one database. `leave(go)` asks before an edit gets lost,
 * and `signal` ends with the workspace. */
export function databaseList(leave, signal) {
  const list = make("ul", {});
  const problem = make("p", { className: "stopped", hidden: true });
  problem.setAttribute("role", "alert");
  const users = button({ text: "Users", id: "users", title: "Opens the start page, where you change the users of this database." },
    () => leave(goUsers));
  const element = make("section", { className: "databases", hidden: true },
    make("h2", { id: "databases-title", textContent: "Databases" }), list, users, problem);
  element.setAttribute("aria-labelledby", "databases-title");
  signal.addEventListener("abort", () => (document.title = TITLE));

  function draw({ here, databases }) {
    // A web app without a start page has no list.
    element.hidden = !databases.length;
    if (element.hidden) return;
    document.title = `${databases[here].name} - ${TITLE}`;
    list.replaceChildren(...databases.map(({ name, address, origin }, at) => {
      const entry = at === here
        ? make("span", { className: "here", textContent: name })
        : button({ text: name, title: address ? `Opens the page of ${name}.` : `${name} stopped.` }, () => leave(() => go(at)));
      if (at === here) entry.setAttribute("aria-current", "true");
      entry.append(make("span", { className: "origin", textContent: ` ${origin}` }));
      if (!address) entry.append(make("span", { className: "count", textContent: "stopped" }));
      return make("li", {}, entry);
    }));
  }

  /** Only the start page can change users, so this page never has the right for it. */
  async function goUsers() {
    showError(problem, null);
    try {
      const { home, here } = await findHome();
      if (signal.aborted) return;
      unsaved.clear();
      location.assign(`${home}#users=${here}`);
    } catch (error) {
      if (!signal.aborted) showError(problem, error);
    }
  }

  const ask = () => call("/api/databases", {}, signal);

  /** Asks again before it goes there: after the end of a database, another program can have its port. */
  async function go(at) {
    showError(problem, null);
    try {
      const found = await ask();
      if (signal.aborted) return;
      draw(found);
      const { name, address } = found.databases[at] ?? {};
      if (!address || !ADDRESS.test(address)) {
        showError(problem, { message: `${name ?? "This database"} stopped. Start honk web-view again to open it.` });
        return;
      }
      // The person said that an edit can go, so the browser does not ask a second time.
      unsaved.clear();
      location.assign(address);
    } catch (error) {
      if (signal.aborted) return;
      showError(problem, error);
    }
  }

  /** Without the list, the page of this database still works. */
  const load = () => ask().then((found) => signal.aborted || draw(found), () => {});
  return { element, load };
}
