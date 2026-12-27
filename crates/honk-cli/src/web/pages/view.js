// The form of a live view: a chart as a web page that updates itself, for people without an account. The person
// first sees each name and the numbers that go out. The server checks all of it again.

import { allowButton } from "./enter.js";
import { call } from "./session.js";
import { button, isRefused, make, makeProblem, Save, showError } from "./ui.js";

const MOST_TITLE = 120;
export const EVERY = [
  [1, "Every minute"],
  [5, "Every 5 minutes"],
  [15, "Every 15 minutes"],
  [60, "Every hour"],
  [360, "Every 6 hours"],
  [1440, "Every day"],
  [10080, "Every week"],
];
const DAYS = [["30", "After 30 days"], ["90", "After 90 days"], ["365", "After one year"], ["", "Never"]];
const DEFAULT = { website: null, refresh_minutes: 60, is_exact: false, days: 365 };
const NOTHING_YET = "Look at the list of live views before you try again: it can be published.";

/** Says if a live view can show this plot of `of`. The server knows the last word. */
export const canBeView = (of, { kind, measure }) => (
  Boolean(of.collection) && !["points", "histogram"].includes(kind) && !["min", "max"].includes(measure));

export const titleFor = (title) => title.replace(/\p{Cc}/gu, "").slice(0, MOST_TITLE);

/** A line that a person copies, with its button. */
export function copyLine(text, name) {
  const status = make("span", { className: "note" });
  status.setAttribute("role", "status");
  const copy = button({ text: name, look: "quiet" }, async () => {
    const isCopied = await navigator.clipboard.writeText(text).then(() => true, () => false);
    status.textContent = isCopied ? "Copied" : "The browser did not permit it. Select the text and copy it.";
  });
  return make("div", { className: "copy" }, make("pre", { className: "code", textContent: text }),
    make("div", { className: "filter" }, copy, status));
}

/** What a person needs before they can publish, or `null` when all is there. */
export function whyNot({ is_on: isOn, can_publish: canPublish }) {
  if (!isOn) return "This database server makes no live views. Its owner can switch them on with the option --views.";
  if (!canPublish) return "This account cannot publish. The owner can permit it on the computer of the database, with honk token publish.";
  return null;
}

function rowsOf({ columns, rows, count }) {
  const cells = (kind, texts) => make("tr", {}, ...texts.map((textContent) => make(kind, { textContent })));
  const rest = count - rows.length;
  return [make("div", { className: "scroll" }, make("table", {}, make("thead", {}, cells("th", columns)),
    make("tbody", {}, ...rows.map((row) => cells("td", row))))),
  ...(rest > 0 ? [make("p", { className: "note", textContent: `And ${rest} more rows.` })] : [])];
}

/**
 * The form. `draft` has `title`, `collection` and `plot`, and all settings of a view that is there. `id` is its name.
 * The form stops with `signal`. `done(id)` follows after the publishing.
 */
export function viewForm({ draft, id = null, signal, done }) {
  const own = { ...DEFAULT, ...draft };
  const field = (text, input) => make("label", {}, text, input);
  const list = (choices, value) => {
    const select = make("select", {}, ...choices.map(([value, textContent]) => make("option", { value, textContent })));
    select.value = value;
    return select;
  };
  // Without `autocomplete`, the browser can keep the title and offer it to the next person.
  const title = make("input", { type: "text", autocomplete: "off", maxLength: MOST_TITLE, value: titleFor(own.title) });
  const refresh = list(EVERY, own.refresh_minutes);
  const days = String(own.days ?? "");
  const end = list(DAYS.some(([value]) => value === days) ? DAYS : [[days, `After ${days} days`], ...DAYS], days);
  const website = make("input", { type: "url", autocomplete: "off", spellcheck: false, value: own.website ?? "" });
  const exact = make("input", { type: "checkbox", checked: own.is_exact });
  const problem = makeProblem();
  const summary = make("div", { className: "goes-out", hidden: true });
  const sent = new Save(`The live view ${title.value}`);
  signal.addEventListener("abort", () => sent.stop(), { once: true });

  const settings = () => ({
    title: title.value, collection: own.collection, plot: own.plot, website: website.value.trim() || null,
    refresh_minutes: Number(refresh.value), is_exact: exact.checked, days: end.value ? Number(end.value) : null,
  });

  const show = (draft, preview) => {
    const agree = make("input", { type: "checkbox" });
    const password = make("input", { type: "password", autocomplete: "current-password" });
    const confirm = make("div", { hidden: true }, field("Your password", password));
    const allow = allowButton((error) => showError(problem, error));
    allow.hidden = true;
    const publish = button({ text: id ? "Publish the change" : "Publish", look: "main" }, async () => {
      publish.disabled = true;
      showError(problem, null);
      let isSent = false;
      try {
        if (!confirm.hidden) {
          const text = password.value;
          password.value = "";
          await call("/api/confirm", { password: text }, signal);
          confirm.hidden = true;
        }
        signal.throwIfAborted();
        isSent = true;
        const change = { act: "publish", id, draft, confirmed: preview.confirmed, is_public: agree.checked };
        const answer = await sent.run(() => call("/api/views-change", change, signal));
        done(answer.id);
      } catch (error) {
        if (signal.aborted) return;
        showError(problem, error);
        const isKnown = !isSent || isRefused(error);
        if (!isKnown) problem.append(make("span", { textContent: NOTHING_YET }));
        publish.disabled = !isKnown;
        allow.hidden = error.code !== "home_needed";
        if (error.code === "password_needed") {
          confirm.hidden = false;
          password.focus();
        }
      }
    });
    publish.disabled = Boolean(preview.warning);
    agree.addEventListener("change", () => (publish.disabled = !agree.checked));
    const names = preview.names.length
      ? [make("h3", { textContent: "These names go out" }), make("p", { className: "fields", textContent: preview.names.join(", ") }),
        make("p", { className: "note", textContent: "A name that comes later goes into Other until you publish again." })]
      : [make("p", { className: "note", textContent: "The names above are periods of time or choices of a field, and no texts from records." })];
    summary.replaceChildren(make("h3", { textContent: "Readers see these numbers" }), ...rowsOf(preview),
      make("p", { className: "note", textContent: `${preview.rounding} Groups with fewer than 5 records are not shown.` }), ...names,
      make("p", { className: "warning", textContent: "Everybody who can reach the page can read and copy it, without an account. Your network decides who that is." }),
      ...(preview.warning ? [make("label", { className: "choice" }, agree, preview.warning)] : []), confirm, allow, publish);
    summary.hidden = false;
    publish.scrollIntoView({ block: "nearest" });
  };

  const check = button({ text: "See what goes out", look: "quiet" }, async () => {
    showError(problem, null);
    summary.hidden = check.disabled = true;
    try {
      const draft = settings();
      const preview = await call("/api/views-change", { act: "preview", draft }, signal);
      if (!signal.aborted) show(draft, preview);
    } catch (error) {
      if (!signal.aborted) showError(problem, error);
    } finally {
      check.disabled = false;
    }
  });
  const form = make("div", { className: "frame-form" }, field("Title that readers see", title), field("New numbers", refresh), field("Ends", end),
    field("The address of a website that shows it inside its own page, if there is one", website),
    make("label", { className: "choice" }, exact, "Show the digits of the chart, and not only two of each number"), check, problem, summary);
  // The person publishes exactly the settings that they saw.
  form.addEventListener("input", ({ target }) => summary.contains(target) || (summary.hidden = true));
  return form;
}

/** The form for a new live view, in the window that exports a chart. `open()` shows the list of all, and `published()` tells
 * that there is one more. */
export async function newView({ title, of, plot, signal, open, published }) {
  const listing = await call("/api/views", {}, signal);
  const reason = whyNot(listing);
  if (reason) return make("p", { textContent: reason });
  const place = make("div", { className: "new-view" });
  const done = (id) => {
    published();
    const link = listing.address ? [copyLine(`${listing.address}/${id}`, "Copy the link")] : [];
    place.replaceChildren(make("p", { textContent: "The live view is published." }), ...link,
      button({ name: "live", text: "Open the live views", look: "main" }, open));
  };
  place.append(viewForm({ draft: { title, collection: of.collection, plot }, signal, done }));
  return place;
}
