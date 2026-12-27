// The search in the documents, and the buttons that copy an example. The pages work without it.

import { copyButtons } from "./copy.js";

const MOST = 12; // results
// The folder of the website, also on the page for a wrong address.
const home = new URL(".", import.meta.url);

copyButtons(document.querySelectorAll("pre.code:not(.wrong)"));

const open = document.createElement("button"), key = document.createElement("kbd");
open.type = "button";
open.className = "find";
open.append("Search");
key.textContent = "/";
open.append(key);
document.querySelector(".bar nav").before(open);

const dialog = document.createElement("dialog"), field = document.createElement("input");
const list = document.createElement("ul"), state = document.createElement("p"), close = document.createElement("button");
dialog.className = "search";
dialog.setAttribute("aria-label", "Search the documents");
field.type = "search";
field.placeholder = "Search the documents";
field.setAttribute("aria-label", "Search the documents");
field.autocomplete = "off";
field.spellcheck = false;
state.setAttribute("role", "status");
close.type = "button";
close.textContent = "Close";
const top = document.createElement("div");
top.append(field, close);
dialog.append(top, state, list);
document.body.append(dialog);

let sections = null, wanted = null;

/** Loads the text of all sections at the first search, and not with each page. */
function load() {
  wanted ??= fetch(new URL("docs/search.json", home))
    .then((answer) => (answer.ok ? answer.json() : Promise.reject(new Error(answer.status))))
    .then((rows) => {
      sections = rows.map(([address, title, text]) => ({
        address, title, text, inTitle: title.toLowerCase(), inText: text.toLowerCase(),
      }));
      show();
    })
    .catch(() => {
      wanted = null;
      state.textContent = "The search could not load. Try again, or look at the list of all documents.";
    });
}

/** All words must be there. A word in the title counts more, and at the start of a word more than inside. */
function find(words) {
  const start = (text, word) => new RegExp(`(^|[^\\p{L}\\p{N}])${word.replace(/[^\p{L}\p{N}]/gu, "\\$&")}`, "u").test(text);
  const found = [];
  for (const section of sections) {
    let points = 0;
    const fits = words.every((word) => {
      const inTitle = section.inTitle.includes(word), at = section.inText.indexOf(word);
      if (inTitle) points += start(section.inTitle, word) ? 12 : 5;
      if (at >= 0) points += (start(section.inText, word) ? 3 : 1) + Math.min(section.inText.split(word).length - 1, 5) * 0.4;
      return inTitle || at >= 0;
    });
    if (fits) found.push({ section, points: points - section.title.split(" > ").length * 0.6 });
  }
  return found.sort((a, b) => b.points - a.points);
}

function show() {
  const words = field.value.toLowerCase().split(/\s+/).filter(Boolean);
  list.replaceChildren();
  state.textContent = words.length && !sections ? "Loading" : "";
  if (!words.length || !sections) return;
  const found = find(words);
  const count = found.length > MOST ? `The best ${MOST} of ${found.length}` : `${found.length}`;
  state.textContent = found.length ? `${count} ${found.length === 1 ? "section" : "sections"}` : "Nothing has all of these words.";
  for (const { section } of found.slice(0, MOST)) {
    const item = document.createElement("li"), link = document.createElement("a");
    const name = document.createElement("strong"), part = document.createElement("span");
    const near = Math.max(section.inText.indexOf(words[0]) - 40, 0);
    const at = near && section.text.indexOf(" ", near) + 1;
    link.href = new URL(`docs/${section.address}`, home);
    name.textContent = section.title;
    part.textContent = (at ? "… " : "") + section.text.slice(at, at + 140);
    link.append(name, part);
    item.append(link);
    list.append(item);
  }
}

function start() {
  if (dialog.open) return;
  dialog.showModal();
  field.select();
  load();
}

open.addEventListener("click", start);
close.addEventListener("click", () => dialog.close());
field.addEventListener("input", show);
list.addEventListener("click", (event) => event.target.closest("a") && dialog.close());
dialog.addEventListener("click", (event) => event.target === dialog && dialog.close());
dialog.addEventListener("keydown", (event) => {
  const links = [...list.querySelectorAll("a")], at = links.indexOf(document.activeElement);
  if (event.key === "Enter" && document.activeElement === field) links[0]?.click();
  else if (event.key === "ArrowDown") (links[at + 1] ?? links[at])?.focus();
  else if (event.key === "ArrowUp") (links[at - 1] ?? field).focus();
  else return;
  event.preventDefault();
});
addEventListener("keydown", (event) => {
  const typing = event.target.closest?.("input, textarea, [contenteditable]");
  if (event.key === "/" && !typing && !event.ctrlKey && !event.metaKey && !event.altKey) {
    event.preventDefault();
    start();
  }
});
