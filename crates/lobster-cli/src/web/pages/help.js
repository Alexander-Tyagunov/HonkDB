// Help: the documents of this version, for people. An agent gets the same sections with the same addresses
// from the tool `docs`, so a person can open what an agent cites. The text is in the program: it needs no
// network, and has no data of the database.

import { button, make, plural, shortened, showError } from "./ui.js";
import { markdown } from "./markdown.js";
import { readFile } from "./session.js";
import { citationIn } from "./citation.js";
import { HASH } from "./help-hash.js";

const MARK = "#help/";
const FIRST = "web-start";
const MOST_FOUND = 20;
const EXCERPT = 180;
/** Longer texts make a search slow, and no citation is so long. */
const LONGEST_SEARCH = 500;

/** A link writes the second # as %23. */
function decoded(text) {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
}

/** The section of the address in the browser, or null. It is only a key into the documents. */
export const wantedHelp = () => (location.hash.startsWith(MARK) ? decoded(location.hash.slice(MARK.length)) : null);

/** A link to a section, for another screen. */
export const helpLink = (address, text) => make("a", { className: "link", href: MARK + address, textContent: text });

let documents = null;

/** Reads the documents one time. They are the same for everybody. */
async function readDocuments() {
  const { version, pages, sections, moved } = JSON.parse(await readFile("/help.json", HASH));
  const byAddress = new Map(sections.map((section) => [section.address, section]));
  // A page without a text before its first heading starts with the section of that heading.
  for (const { page, sections: [first] } of pages) if (!byAddress.has(page)) byAddress.set(page, byAddress.get(first));
  return { version, pages, sections, byAddress, moved: new Map(Object.entries(moved)) };
}

function getDocuments() {
  documents ??= readDocuments().catch((error) => {
    documents = null;
    throw error;
  });
  return documents;
}

/** The words of a search. "links" must also find "link". */
const wordsOf = (text) => (text.toLowerCase().match(/[\p{L}\p{N}_]{2,}/gu) ?? [])
  .slice(0, 20).map((word) => (word.length > 3 ? word.replace(/s$/, "") : word));

/** The sections with the words, the best one first. A word in a title counts more. */
function search({ sections }, text) {
  const words = [...new Set(wordsOf(text))];
  const all = sections.map((section) => {
    const [title, body] = [`${section.title} ${section.address}`.toLowerCase(), section.text.toLowerCase()];
    const counts = words.map((word) => (title.includes(word) ? 6 : 0) + Math.min(4, body.split(word).length - 1));
    return { section, body, counts };
  });
  // A word that is in most sections, such as "the", tells nothing.
  const weights = words.map((_, i) => Math.log(all.length / Math.max(1, all.filter(({ counts }) => counts[i]).length)));
  const points = ({ counts }) => counts.reduce((sum, count, i) => sum + weights[i] * Math.sqrt(count), 0);
  return all.map((one) => ({ ...one, points: points(one) })).filter((one) => one.points > 0)
    .sort((a, b) => b.points - a.points).slice(0, MOST_FOUND)
    .map(({ section, body }) => ({ section, text: excerpt(section.text, body, words) }));
}

function excerpt(text, small, words) {
  const at = Math.min(...words.map((word) => small.indexOf(word)).filter((place) => place >= 0), text.length);
  const from = at === text.length ? 0 : text.lastIndexOf("\n", at) + 1;
  const plain = text.slice(from, from + 2 * EXCERPT).replace(/\[([^\]]*)\]\([^)]*\)/g, "$1").replace(/^```.*$|^[ ]*(-|\d+\.) /gm, "")
    .replace(/[`*]/g, "").replace(/-{3,}/g, " ").replace(/^ *\||\| *$/gm, "").replace(/\s+/g, " ").trim();
  return plain.length > EXCERPT ? `${plain.slice(0, EXCERPT)}…` : plain;
}

export class Help {
  #isStopped = false;
  #docs = null;
  #page = null;

  /** `go.query(text)` runs a query. `address` is a section, or empty for the first page. */
  constructor(schema, go, address) {
    this.schema = schema;
    this.go = go;
    this.address = address || FIRST;
    this.input = make("input", { type: "search", id: "help-search", autocomplete: "off", spellcheck: false, maxLength: LONGEST_SEARCH, placeholder: "Search, or paste an address" });
    this.input.setAttribute("aria-label", "Search the help");
    this.input.addEventListener("input", () => this.#search());
    this.list = make("nav", { className: "help-pages" });
    this.list.setAttribute("aria-label", "Pages of the help");
    this.status = make("p", { className: "note" });
    this.status.setAttribute("role", "status");
    this.article = make("article", { className: "help-text", tabIndex: -1 });
    this.problem = make("p", { className: "problem", hidden: true });
    this.problem.setAttribute("role", "alert");
    this.element = make("section", { className: "help" },
      make("div", { className: "help-side" }, this.input, this.status, this.list),
      make("div", { className: "help-main" }, this.problem, this.article));
    // The browser says nothing about a click on the section that is open already.
    this.element.addEventListener("click", ({ target }) => {
      const link = target.closest("a");
      if (link?.getAttribute("href") === location.hash) this.open(wantedHelp());
    });
  }

  get place() {
    return { screen: "help", address: this.address };
  }

  async load() {
    try {
      this.#docs = await getDocuments();
    } catch (error) {
      if (!this.#isStopped) showError(this.problem, error);
      return;
    }
    if (!this.#isStopped) this.open(this.address);
  }

  /** Shows the page of a section, and goes to the section. */
  open(address) {
    if (!this.#docs) {
      this.address = address;
      return;
    }
    const { byAddress, moved, pages } = this.#docs;
    const section = byAddress.get(address) ?? byAddress.get(moved.get(address));
    // The address can come from a stranger, so the message does not repeat it.
    showError(this.problem, section ? null
      : new Error(`This link names no section of the documents of version ${this.#docs.version}. Search for its words.`));
    this.input.value = "";
    this.status.textContent = "";
    const known = section ?? byAddress.get(this.#page ?? FIRST);
    this.address = known.address;
    const page = pages.find(({ page }) => page === known.page);
    this.#drawList(page);
    if (this.#page !== page.page || !this.article.querySelector("h2")) this.#drawPage(page);
    this.#page = page.page;
    // The address in the browser names the section, so that a person can keep it or send it.
    history.replaceState(null, "", MARK + known.address);
    this.#show(known.address);
  }

  #show(address) {
    const heading = this.article.querySelector(`[data-address="${CSS.escape(address)}"]`);
    this.article.querySelector(".here")?.classList.remove("here");
    heading?.classList.add("here");
    heading?.scrollIntoView({ block: "start" });
    (heading ?? this.article).focus({ preventScroll: true });
  }

  #drawList(current) {
    const parts = new Map();
    for (const page of this.#docs.pages) parts.set(page.part, [...(parts.get(page.part) ?? []), page]);
    const entry = (page) => {
      const link = make("a", { href: MARK + page.page, textContent: page.title });
      if (page !== current) return make("li", {}, link);
      link.setAttribute("aria-current", "page");
      const inner = this.#headings(page).filter(({ level }) => level > 1).map(({ address, name, level }) => (
        make("li", { className: level > 2 ? "deep" : "" },
          address ? make("a", { href: MARK + address, textContent: name }) : make("span", { textContent: name }))));
      return make("li", {}, link, make("ul", {}, ...inner));
    };
    this.list.replaceChildren(...[...parts].flatMap(([part, pages]) => (
      [make("h2", { textContent: part }), make("ul", {}, ...pages.map(entry))])));
  }

  /** The headings of a page. One that has only other headings below it is not a section, and has no address. */
  #headings(page) {
    let above = [page.title];
    return page.sections.flatMap((address) => {
      const names = this.#docs.byAddress.get(address).title.split(" > ");
      const missing = names.slice(0, -1).flatMap((name, i) => (name === above[i] ? [] : [{ name, level: i + 1 }]));
      above = names;
      return [...missing, { address, name: names.at(-1), level: names.length }];
    });
  }

  #drawPage(page) {
    this.article.replaceChildren(...this.#headings(page).flatMap(({ address, name, level }) => {
      const heading = make(`h${Math.min(4, level + 1)}`, { tabIndex: -1 }, name);
      if (!address) return [heading];
      const { title, text } = this.#docs.byAddress.get(address);
      heading.append(this.#citeButton(address, title));
      heading.dataset.address = address;
      return [heading, ...markdown(text, (code, language) => this.#block(code, language))];
    }));
    this.article.parentElement.scrollTop = 0;
  }

  /** Copies the same citation that an agent gives. */
  #citeButton(address, title) {
    const cite = button({ name: "hash", title: `Copy the citation of ${address}` }, async () => {
      const text = `[${title}](${address}), LobsterDB ${this.#docs.version}`;
      const isCopied = await navigator.clipboard.writeText(text).then(() => true, () => false);
      if (!this.#isStopped) this.status.textContent = isCopied ? `Copied: ${text}` : `Select and copy this text: ${text}`;
    });
    cite.className = "cite";
    return cite;
  }

  /** A line that is a query of a collection here gets a button that runs it. A query never changes data. */
  #block(code, language) {
    const block = make("div", { className: "code-block" });
    if (language === "wrong") block.classList.add("wrong");
    for (const line of code.split("\n")) {
      const row = make("div", {}, make("code", { textContent: line || " " }));
      const name = line.match(/^([\p{L}\p{N}_]+)\s+(\||as of )/u)?.[1];
      if (name && !["bash", "text"].includes(language) && this.schema.has(name)) {
        row.append(button({ name: "play", title: "Run this query on your data", look: "try" }, () => this.go.query(line)));
      }
      block.append(row);
    }
    return block;
  }

  /** The section that a pasted citation or address names. */
  #cited(text) {
    const { byAddress, moved } = this.#docs;
    const find = (word) => byAddress.get(word) ?? byAddress.get(moved.get(word));
    const isNamed = (word) => word.includes("#") || word === text || text.includes(`(${word})`);
    // A link has the address after the mark, as the address of this page does.
    const words = text.split(/[\s()[\],]+/).filter(isNamed).map((word) => (word.includes(MARK) ? decoded(word.split(MARK).at(-1)) : word));
    return words.map(find).find(Boolean);
  }

  #search() {
    if (!this.#docs) return;
    const text = this.input.value.slice(0, LONGEST_SEARCH).trim();
    const record = citationIn(text);
    if (record) {
      this.status.textContent = "This is a citation of a record.";
      this.list.replaceChildren(button({ name: "table", text: "Open the record of this citation", look: "quiet", id: "open-cited" },
        () => this.go.cited(record)));
      return;
    }
    // A citation has the address of a section in it.
    const cited = this.#cited(text);
    const page = this.#docs.pages.find(({ page }) => page === this.#page);
    if (!text) {
      this.status.textContent = "";
      this.#drawList(page);
      return;
    }
    const found = search(this.#docs, text);
    if (cited) found.unshift({ section: cited, text: "The section of this address" });
    this.status.textContent = found.length ? plural(found.length, "section") : `Nothing has these words: ${shortened(text)}`;
    this.list.replaceChildren(make("ul", { className: "help-found" }, ...found.map(({ section, text: part }) => (
      make("li", {}, make("a", { href: MARK + section.address },
        make("strong", { textContent: section.title }), make("span", { textContent: part })))))));
  }

  stop() {
    this.#isStopped = true;
    // Only the address of a section, never the one of a password.
    if (location.hash.startsWith(MARK)) history.replaceState(null, "", location.pathname);
    this.input.value = "";
  }
}

