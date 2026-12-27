"""The documents as pages of the website. `scripts/site.py` uses this file.

It reads docs/agent/docs.json, so a page, the help of the apps and an agent all have the same text and addresses.
The pages have no JavaScript. The renderer knows only the forms of Markdown that docs/ uses, and never reads HTML.
"""

import html
import html.parser
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOCUMENTS = ROOT / "docs" / "agent" / "docs.json"
LLMS = ROOT / "docs" / "llms.txt"

PARTS = re.compile(
    r"(?P<ticks>`+)(?P<code>.+?)(?P=ticks)(?!`)"
    r"|\[(?P<label>(?:[^\[\]]|\[[^\]]*\])*)\]\((?P<target>[^()\s]+)\)"
    r"|\*\*(?P<bold>.+?)\*\*"
    r"|\*(?P<slanted>[^*\s](?:[^*]*[^*\s])?)\*"
)
ITEM = re.compile(r"(-|\d+\.) +")
FENCE = re.compile(r"(`{3,})(\S*)$")
LANGUAGES = {"bash", "html", "js", "json", "lobsterquery", "sh", "text", "wrong"}
# The elements of a page, and the attributes that each of them may have.
ELEMENTS = {
    "aside": {"class"}, "a": {"aria-current", "class", "href", "rel"}, "div": {"class", "tabindex", "role", "aria-label"},
    "h1": {"id"}, "h2": {"id"}, "h3": {"id"}, "h4": {"id"}, "html": {"lang"}, "img": {"alt", "height", "src", "width"},
    "link": {"href", "rel", "type"}, "main": {"id"}, "meta": {"charset", "content", "http-equiv", "name"},
    "nav": {"aria-label", "class"}, "pre": {"class", "tabindex"}, "header": {"class"},
    **dict.fromkeys(
        "article body code details em footer head li ol p strong summary table tbody td th thead title tr ul".split(), set()
    ),
}  # fmt: skip


def split(address):
    """The page and the heading of an address."""
    page, _, heading = address.partition("#")
    return page, heading


def file_of(page):
    return f"{page.replace('/', '-')}.html"


def link_to(target, text):
    """A link to a section stays in the documents. A link to the web tells nothing about this page."""
    if ":" not in target:
        page, heading = split(target)
        return f'<a href="{html.escape(file_of(page) + (f"#{heading}" if heading else ""))}">{text}</a>'
    if not target.startswith("https://"):
        return text
    return f'<a href="{html.escape(target)}" rel="noopener noreferrer">{text}</a>'


def inline(text):
    found, end = [], 0
    for match in PARTS.finditer(text):
        found.append(html.escape(text[end : match.start()]))
        end = match.end()
        if match["code"] is not None:
            code = re.sub(r"^ (.*) $", r"\1", match["code"])
            found.append(f"<code>{html.escape(code)}</code>")
        elif match["target"] is not None:
            found.append(link_to(match["target"], inline(match["label"])))
        elif match["bold"] is not None:
            found.append(f"<strong>{inline(match['bold'])}</strong>")
        else:
            found.append(f"<em>{inline(match['slanted'])}</em>")
    return "".join(found) + html.escape(text[end:])


def table(rows):
    def row(name, line):
        # A sign `|` in a cell has a backslash before it, also in code.
        cells = re.split(r"(?<!\\)\|", re.sub(r"^\||(?<!\\)\|$", "", line.strip()))
        cells = [inline(cell.strip().replace("\\|", "|")) for cell in cells]
        return "<tr>" + "".join(f"<{name}>{cell}</{name}>" for cell in cells) + "</tr>"

    body = "".join(row("td", line) for line in rows[2:])
    # The keyboard must reach a table that is wider than the window.
    return (
        '<div class="wide-table" tabindex="0" role="region" aria-label="Table"><table>'
        f"<thead>{row('th', rows[0])}</thead><tbody>{body}</tbody></table></div>"
    )


def blocks(lines):
    found, at = [], 0
    starts = lambda line: ITEM.match(line) or FENCE.match(line) or line.startswith("|")  # noqa: E731
    while at < len(lines):
        line, start = lines[at], at
        at += 1
        if not line.strip():
            continue
        if fence := FENCE.match(line):
            while at < len(lines) and lines[at] != fence[1]:
                at += 1
            assert at < len(lines), f"a block of code has no end: {line}"
            assert fence[2] in LANGUAGES or not fence[2], f"an unknown language: {fence[2]}"
            kind = "code wrong" if fence[2] == "wrong" else "code"
            code = html.escape("\n".join(lines[start + 1 : at]))
            found.append(f'<pre class="{kind}" tabindex="0"><code>{code}</code></pre>')
            at += 1
        elif line.startswith("|"):
            while at < len(lines) and lines[at].startswith("|"):
                at += 1
            found.append(table(lines[start:at]))
        elif ITEM.match(line):
            at, is_bullet, items = start, line.startswith("-"), []
            while at < len(lines) and (mark := ITEM.match(lines[at])) and lines[at].startswith("-") == is_bullet:
                width = len(mark[0])
                inner = [lines[at][width:]]
                at += 1
                # The lines of an item are further to the right. An empty line belongs to it when such a line follows.
                while at < len(lines) and (
                    lines[at].startswith("  ")
                    or (not lines[at].strip() and at + 1 < len(lines) and lines[at + 1].startswith("  "))
                ):
                    inner.append(re.sub(f"^ {{0,{width}}}", "", lines[at]))
                    at += 1
                items.append(f"<li>{blocks(inner)}</li>")
                if at + 1 < len(lines) and not lines[at].strip() and ITEM.match(lines[at + 1]):
                    at += 1
            name = "ul" if is_bullet else "ol"
            found.append(f"<{name}>{''.join(items)}</{name}>")
        else:
            while at < len(lines) and lines[at].strip() and not starts(lines[at]):
                at += 1
            found.append(f"<p>{inline(' '.join(lines[start:at]))}</p>")
    return "".join(found)


def headings(page, sections):
    """(level, name, address) of each heading. One that has only others below it is no section, and has no address."""
    above = [page["title"]]
    for address in page["sections"]:
        names = sections[address]["title"].split(" > ")
        for i, name in enumerate(names[:-1]):
            if name != (above[i] if i < len(above) else None):
                yield i + 1, name, None
        above = names
        yield len(names), names[-1], address


def frame(start, title, description, body):
    """A complete page. `start` has the policy of the website."""
    return (
        f'{start}<meta name="viewport" content="width=device-width, initial-scale=1">\n'
        f"<title>{html.escape(title)}</title>\n"
        f'<meta name="description" content="{html.escape(description)}">\n'
        '<meta name="color-scheme" content="dark light">\n'
        '<link rel="icon" href="../img/icon.svg" type="image/svg+xml">\n'
        '<link rel="stylesheet" href="../style.css">\n<link rel="stylesheet" href="../docs.css">\n</head>\n<body>\n'
        '<a class="skip" href="#content">Skip to the text</a>\n<header class="bar">'
        '<a class="name" href="../index.html"><img src="../img/icon.svg" width="32" height="32" alt="">LobsterDB</a>'
        '<nav aria-label="Main"><a href="index.html">All documents</a></nav></header>\n'
        f"{body}\n<footer><p>{FOOT}</p></footer>\n</body>\n</html>\n"
    )


FOOT = (
    "Agents can read <a href=\"../llms.txt\">llms.txt</a>, or all sections in <a href=\"docs.json\">docs.json</a>. "
    "This page sets no cookies and has no scripts."
)


def sentence(text):
    """The descriptions in docs/README.md come after a colon."""
    return text[:1].upper() + text[1:]


def side(parts, current):
    """The list of all pages, with the headings of this one."""
    found = []
    for part, pages in parts.items():
        items = []
        for page in pages:
            mark = ' aria-current="page"' if page is current else ""
            items.append(f'<li><a href="{file_of(page["page"])}"{mark}>{html.escape(page["title"])}</a></li>')
        found.append(f"<p>{html.escape(part)}</p><ul>{''.join(items)}</ul>")
    return f'<nav class="side" aria-label="Documents">{"".join(found)}</nav>'


def pages(start):
    """The files of the documents by their name: bytes for each."""
    data = json.loads(DOCUMENTS.read_text("utf-8"))
    sections = {section["address"]: section for section in data["sections"]}
    parts = {}
    for page in data["pages"]:
        parts.setdefault(page["part"], []).append(page)
    version = html.escape(data["version"])
    files = {}
    for page in data["pages"]:
        contents, article = [], []
        for level, name, address in headings(page, sections):
            heading = split(address)[1] if address else ""
            mark = f' id="{html.escape(heading)}"' if heading else ""
            tag = f"h{min(level, 4)}"
            article.append(f"<{tag}{mark}>{inline(name)}</{tag}>")
            if address:
                article.append(blocks(sections[address]["text"].split("\n")))
            if level == 2 and heading:
                contents.append(f'<li><a href="#{html.escape(heading)}">{inline(name)}</a></li>')
        # The name of the page is first, also when its text starts with a deeper heading.
        if not article[0].startswith("<h1"):
            article.insert(0, f"<h1>{html.escape(page['title'])}</h1>")
        # A wide window shows the headings beside the text, and a small one in a list that opens below the title.
        beside = ""
        if len(contents) > 1:
            on_page = f'<nav aria-label="On this page"><ul>{"".join(contents)}</ul></nav>'
            article.insert(1, f"<details><summary>On this page</summary>{on_page}</details>")
            beside = f'<aside class="on-page"><p>On this page</p>{on_page}</aside>'
        text = f'<main id="content"><article>{"".join(article)}</article></main>'
        body = f'<div class="docs">{side(parts, page)}{text}{beside}</div>'
        files[file_of(page["page"])] = frame(start, f"{page['title']} | LobsterDB", page["description"], body)
    lists = "".join(
        f"<h2>{html.escape(part)}</h2><ul>"
        + "".join(
            f'<li><a href="{file_of(p["page"])}">{html.escape(p["title"])}</a><p>{inline(sentence(p["description"]))}</p></li>'
            for p in entries
        )
        + "</ul>"
        for part, entries in parts.items()
    )
    text = f"These documents are for version {version}, which has no release yet. The apps have them too, under Help."
    body = f'<div class="docs all"><main id="content"><h1>Documents</h1><p>{text}</p>{lists}</main></div>'
    files["index.html"] = frame(start, "Documents | LobsterDB", "How to use LobsterDB and its query language, LobsterQuery.", body)
    check(files)
    found = {f"docs/{name}": text.encode() for name, text in files.items()}
    found["docs/docs.json"] = DOCUMENTS.read_bytes()
    # Its links lead to the files of the repository, and here to the pages.
    names = {Path(page["source"]).name: file_of(page["page"]) for page in data["pages"]}
    to_page = lambda match: f"](docs/{names[Path(match[1]).name]})"  # noqa: E731
    found["llms.txt"] = re.sub(r"\]\(([^():\s]+\.md)\)", to_page, LLMS.read_text("utf-8")).encode()
    return found


class Reader(html.parser.HTMLParser):
    """Collects the addresses and the ids, and refuses what no page of the documents has."""

    def __init__(self):
        super().__init__()
        self.ids, self.links, self.open = set(), [], []

    def handle_starttag(self, tag, attrs):
        names = {name for name, _ in attrs}
        assert tag in ELEMENTS and names <= ELEMENTS[tag], f"<{tag}> has {sorted(names)}"
        attrs = dict(attrs)
        if tag not in {"img", "link", "meta"}:
            self.open.append(tag)
        if "id" in attrs:
            assert attrs["id"] not in self.ids, f"two elements have the id {attrs['id']}"
            self.ids.add(attrs["id"])
        self.links += [attrs[name] for name in ("href", "src") if name in attrs]

    def handle_endtag(self, tag):
        assert self.open and self.open.pop() == tag, f"</{tag}> has no start"


def check(files):
    """Each link of a page must lead to a page and a heading that exist, or to another site with https."""
    found = {}
    for name, text in files.items():
        reader = found[name] = Reader()
        reader.feed(text)
        reader.close()
        assert not reader.open, f"{name} does not close {reader.open}"
    for name, reader in found.items():
        for link in reader.links:
            page, _, heading = link.partition("#")
            if link.startswith("https://") or link.startswith("../") or link == "docs.json":
                continue
            assert (page or name) in found, f"{name}: nothing has the address {link}"
            assert not heading or heading in found[page or name].ids, f"{name}: no heading for {link}"
