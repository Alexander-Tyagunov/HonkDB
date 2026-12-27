// Makes elements from the Markdown of our documents. It knows only the forms that `docs/` uses, and shows
// each other sign as it is. It never reads HTML.

import { make } from "./ui.js";

const PARTS = new RegExp([
  "(?<ticks>`+)(?<code>.+?)\\k<ticks>(?!`)",
  "\\[(?<label>(?:[^\\[\\]]|\\[[^\\]]*\\])*)\\]\\((?<target>[^()\\s]+)\\)",
  "\\*\\*(?<bold>.+?)\\*\\*",
  "\\*(?<slanted>[^*\\s](?:[^*]*[^*\\s])?)\\*",
].join("|"), "g");

/** A link to another section stays in the app. A link to the web opens in a new tab, and says nothing about this page. */
function linkTo(target, children) {
  if (!target.includes(":")) return make("a", { href: `#help/${target}` }, ...children);
  // The address of another form, such as `javascript:`, is not a link.
  if (!URL.canParse(target) || new URL(target).protocol !== "https:") return make("span", {}, ...children);
  return make("a", { href: target, target: "_blank", rel: "noopener noreferrer" }, ...children);
}

/** The text of a paragraph or a cell. */
function inline(text) {
  const found = [];
  let end = 0;
  for (const match of text.matchAll(PARTS)) {
    const { code, label, target, bold, slanted } = match.groups;
    found.push(text.slice(end, match.index));
    end = match.index + match[0].length;
    if (code !== undefined) found.push(make("code", { textContent: code.replace(/^ (.*) $/, "$1") }));
    else if (target !== undefined) found.push(linkTo(target, inline(label)));
    else if (bold !== undefined) found.push(make("strong", {}, ...inline(bold)));
    else found.push(make("em", {}, ...inline(slanted)));
  }
  return [...found, text.slice(end)];
}

/** The cells of a row. A sign `|` in a cell has a backslash before it, also in code. */
const cells = (line) => line.trim().replace(/^\||(?<!\\)\|$/g, "").split(/(?<!\\)\|/)
  .map((cell) => inline(cell.trim().replaceAll("\\|", "|")));

function table(rows) {
  const row = (name, line) => make("tr", {}, ...cells(line).map((cell) => make(name, {}, ...cell)));
  return make("div", { className: "wide-table" }, make("table", {},
    make("thead", {}, row("th", rows[0])), make("tbody", {}, ...rows.slice(2).map((line) => row("td", line)))));
}

const ITEM = /^(-|\d+\.) +/;
const FENCE = /^(`{3,})(\S*)$/;
const starts = (line) => ITEM.test(line) || FENCE.test(line) || line.startsWith("|");

/** The elements of a text. `block(text, language)` makes the element of a block of code. */
export function markdown(text, block) {
  return blocks(text.split("\n"), block);
}

function blocks(lines, block) {
  const found = [];
  let at = 0;
  while (at < lines.length) {
    const line = lines[at];
    const fence = line.match(FENCE);
    const from = at++;
    if (!line.trim()) continue;
    if (fence) {
      while (at < lines.length && lines[at] !== fence[1]) at++;
      found.push(block(lines.slice(from + 1, at++).join("\n"), fence[2]));
    } else if (line.startsWith("|")) {
      while (lines[at]?.startsWith("|")) at++;
      found.push(table(lines.slice(from, at)));
    } else if (ITEM.test(line)) {
      at = from;
      const list = make(line.startsWith("-") ? "ul" : "ol");
      while (at < lines.length && ITEM.test(lines[at]) && lines[at].startsWith("-") === line.startsWith("-")) {
        const width = lines[at].match(ITEM)[0].length;
        const inner = [lines[at++].slice(width)];
        // The lines of an item are further to the right. An empty line belongs to it when such a line follows.
        while (at < lines.length && (/^ {2}/.test(lines[at]) || (!lines[at].trim() && /^ {2}/.test(lines[at + 1] ?? "")))) {
          inner.push(lines[at++].replace(new RegExp(`^ {0,${width}}`), ""));
        }
        list.append(make("li", {}, ...blocks(inner, block)));
        if (!lines[at]?.trim() && ITEM.test(lines[at + 1] ?? "")) at++;
      }
      found.push(list);
    } else {
      while (lines[at]?.trim() && !starts(lines[at])) at++;
      found.push(make("p", {}, ...inline(lines.slice(from, at).join(" "))));
    }
  }
  return found;
}
