"""The documents as pages of the website. `scripts/site.py` uses this file.

It reads the pages with scripts/docs.py, so a page, the help of the apps and an agent all have the same text and
addresses. The website also has the pages of the SDKs, the HTTP API and the list of changes, which the programs do not
have, and a page with the downloads, whose numbers come from a file about the release. The pages work without JavaScript, and docs.js adds the search. The renderer knows only the forms of Markdown that
docs/ uses, and never reads HTML.
"""

import html
import html.parser
import itertools
import json
import posixpath
import re
from pathlib import Path

import docs
import site_release

ROOT = Path(__file__).resolve().parent.parent
DOCUMENTS = ROOT / "docs" / "agent" / "docs.json"
FRAGMENTS = ROOT / "site" / "pages"
# Pages of the repository that only the website has: the file, its name here, its title and what it is about.
EXTRA = [
    ("docs/api/README.md", "api", "HTTP API", "the contract between the server and its clients: requests, values, errors and limits."),
    ("docs/sdk/python.md", "sdk/python", "Python", "what the client does, its Python versions, and how to keep the token safe."),
    ("docs/sdk/javascript.md", "sdk/javascript", "JavaScript and TypeScript", "what the client for Node.js does, its versions, and how to keep the token safe."),
    ("docs/sdk/go.md", "sdk/go", "Go", "what the client does, its Go versions, and how to keep the token safe."),
    ("docs/sdk/java.md", "sdk/java", "Java", "what the client does, its Java versions, and how to keep the token safe."),
    ("docs/sdk/rust.md", "sdk/rust", "Rust", "what the client does, its Rust versions, and how to keep the token safe."),
    ("CHANGELOG.md", "changes", "Changes", "what is new in each version."),
]  # fmt: skip
EXTRA_PART = "SDKs, API and versions"
# Pages with a text of their own in site/pages/: the file, its title and what it is about.
FIXED = [
    ("download.html", "Download", "HonkDB for a Mac and for Linux, with the checksum of each file, and how to build it yourself."),
    ("sdk.html", "SDKs", "The clients of HonkDB for Python, JavaScript and TypeScript, Go, Java and Rust, and the HTTP API."),
    ("tools.html", "Agents and tools", "The MCP server, the documents for agents, the apps, the command and the cloud guides of HonkDB."),
    ("404.html", "Not found", "This page does not exist."),
]  # fmt: skip
# What these pages load or link to, and what another script makes.
OTHER_FILES = {"index.html", "style.css", "docs.css", "docs.js", "img/icon.svg", "img/icon-180.png"}

PARTS = re.compile(
    r"(?P<ticks>`+)(?P<code>.+?)(?P=ticks)(?!`)"
    r"|\[(?P<label>(?:[^\[\]]|\[[^\]]*\])*)\]\((?P<target>[^()\s]+)\)"
    r"|\*\*(?P<bold>.+?)\*\*"
    r"|\*(?P<slanted>[^*\s](?:[^*]*[^*\s])?)\*"
)
ITEM = re.compile(r"(-|\d+\.) +")
FENCE = re.compile(r"(`{3,})(\S*)$")
LANGUAGES = {"bash", "html", "http", "js", "json", "honkquery", "sh", "text", "toml", "wrong", "yaml"}
# The elements of a page, and the attributes that each of them may have.
ELEMENTS = {
    "aside": {"class"}, "a": {"aria-current", "class", "href", "rel"}, "div": {"class", "tabindex", "role", "aria-label"},
    "h1": {"id"}, "h2": {"id"}, "h3": {"id"}, "h4": {"id"}, "html": {"lang"}, "img": {"alt", "height", "src", "width"},
    "link": {"href", "rel", "type"}, "main": {"id"}, "meta": {"charset", "content", "http-equiv", "name"},
    "nav": {"aria-label", "class"}, "p": {"class"}, "script": {"src", "type"}, "ul": {"class"}, "pre": {"class", "tabindex"}, "header": {"class"},
    **dict.fromkeys(
        "article body code details em footer head li ol section span strong summary table tbody td th thead title tr".split(), set()
    ),
}  # fmt: skip


def split(address):
    """The page and the heading of an address."""
    page, _, heading = address.partition("#")
    return page, heading


def file_of(page):
    """The clients have the short addresses `sdk/NAME`, and the other pages are in `docs/`."""
    return f"{page}.html" if page.startswith("sdk/") else f"docs/{page.replace('/', '-')}.html"


def way(file, folder="docs"):
    """The address of a file of the website for a page in a folder."""
    return posixpath.relpath(file, folder)


def link_to(target, text):
    """A link to a section stays in the documents. A link to the web tells nothing about this page."""
    if ":" not in target:
        page, heading = split(target)
        file = way(file_of(page)) if page else ""  # Without a page, the heading is on the same one.
        return f'<a href="{html.escape(file + (f"#{heading}" if heading else ""))}">{text}</a>'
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
        # An empty cell is no header: a screen reader has nothing to read.
        names = [name if cell else "td" for cell in cells]
        return "<tr>" + "".join(f"<{name}>{cell}</{name}>" for name, cell in zip(names, cells)) + "</tr>"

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


def footer(root):
    return (FRAGMENTS / "footer.html").read_text("utf-8").strip().replace("@", root)


def frame(start, title, description, body, root="../", markdown=None):
    """A complete page. `start` has the policy of the website, and `root` is the way to the first page."""
    other = f'<link rel="alternate" type="text/markdown" href="{html.escape(markdown)}">\n' if markdown else ""
    return (
        f'{start}<meta name="viewport" content="width=device-width, initial-scale=1">\n'
        f"<title>{html.escape(title)}</title>\n"
        f'<meta name="description" content="{html.escape(description)}">\n'
        '<meta name="color-scheme" content="dark light">\n'
        f'<link rel="icon" href="{root}img/icon.svg" type="image/svg+xml">\n'
        f'<link rel="apple-touch-icon" href="{root}img/icon-180.png">\n{other}'
        f'<link rel="stylesheet" href="{root}style.css">\n<link rel="stylesheet" href="{root}docs.css">\n'
        f'<script src="{root}docs.js" type="module"></script>\n</head>\n<body>\n'
        '<a class="skip" href="#content">Skip to the text</a>\n<header class="bar">'
        f'<a class="name" href="{root}index.html"><img src="{root}img/icon.svg" width="32" height="32" alt="">HonkDB</a>'
        f'<nav aria-label="Main"><a href="{root}download.html">Download</a><a href="{root}docs.html">Docs</a>'
        f'<a href="{root}sdk.html">SDKs</a><a href="{root}tools.html">Agents</a></nav></header>\n'
        f"{body}\n{footer(root)}\n</body>\n</html>\n"
    )


def moved(text, folder):
    """The links of a text for `docs/`, in a page of another folder."""
    return re.sub(r'(?<=href=")(?![a-z]+:|#)[^"#]+', lambda m: way(posixpath.normpath(f"docs/{m[0]}"), folder), text)


def sentence(text):
    """The descriptions in docs/README.md come after a colon."""
    return text[:1].upper() + text[1:]


def side(parts, current):
    """The list of all pages, for a page in `docs/`."""
    found = []
    for part, pages in parts.items():
        items = []
        for page in pages:
            mark = ' aria-current="page"' if page is current else ""
            items.append(f'<li><a href="{way(file_of(page["page"]))}"{mark}>{html.escape(page["title"])}</a></li>')
        found.append(f"<p>{html.escape(part)}</p><ul>{''.join(items)}</ul>")
    return f'<nav class="side" aria-label="All documents">{"".join(found)}</nav>'


def read():
    """The version, the pages and the sections: those of docs.json, and EXTRA. The text is new, because a link to a page
    of EXTRA is a link only here."""
    public = [(part, entries) for part, entries in docs.pages() if part != docs.NOT_FOR_AGENTS]
    names = {ROOT / file: name for file, name, _, _ in EXTRA}
    known = {path for _, entries in public for path, _, _ in entries} | names.keys()
    public.append((EXTRA_PART, [(ROOT / file, title, about) for file, _, title, about in EXTRA]))
    page_id = lambda path: names.get(path) or docs.page_id(path)  # noqa: E731
    found, sections = [], {}
    for part, entries in public:
        for path, title, about in entries:
            own = docs.sections(path, title, known, page_id, limit=path not in names)
            own = {section["address"]: section for section in own}
            sections |= own
            source = path.relative_to(ROOT).as_posix()
            found.append({"page": page_id(path), "title": title, "part": part, "description": about, "source": source,
                          "sections": list(own)})  # fmt: skip
    return docs.version(), found, sections


TO_SECTION = re.compile(r"\]\(([a-z][a-z0-9/-]*)(#[^()\s]+)?\)")


def markdown(page, sections, address):
    """A page as Markdown, for an agent. `address` makes the address of another page."""
    text = []
    for level, name, at in headings(page, sections):
        text.append(f"{'#' * level} {name}")
        if at:
            body = sections[at]["text"].split("\n")
            fence = None
            for i, line in enumerate(body):
                mark = FENCE.match(line.strip())
                if mark and fence in (None, mark[1]):
                    fence = None if fence else mark[1]
                elif not fence:
                    body[i] = TO_SECTION.sub(lambda m: f"]({address(m[1])}{m[2] or ''})", line)
            text.append("\n".join(body))
    # The name of the page is first here too.
    if not text[0].startswith("# "):
        text.insert(0, f"# {page['title']}")
    return "\n\n".join(text) + "\n"


def plain(text):
    """The words of a section, for the search."""
    text = re.sub(r"`{3,}\w*|(?<=\|) *-{3,} *(?=\|)", " ", text)
    text = PARTS.sub(lambda m: m["code"] or m["label"] or m["bold"] or m["slanted"] or "", text)
    return re.sub(r"[\s|]+", " ", text).strip()


def pages(start, origin="", release=None):
    """The files of the documents by their name: bytes for each. `origin` is the address of the website, if it has one,
    and `release` is what site_release.py read about the files to download."""
    version, data, sections = read()
    parts = {}
    for page in data:
        parts.setdefault(page["part"], []).append(page)
    files, texts, search = {}, {}, []
    for number, page in enumerate(data):
        name = file_of(page["page"])
        contents, article = [], []
        for level, title, address in headings(page, sections):
            heading = split(address)[1] if address else ""
            mark = f' id="{html.escape(heading)}"' if heading else ""
            tag = f"h{min(level, 4)}"
            article.append(f"<{tag}{mark}>{inline(title)}</{tag}>")
            if address:
                article.append(blocks(sections[address]["text"].split("\n")))
                link = f"{name}#{heading}" if heading else name
                search.append([link, sections[address]["title"].replace("`", ""), plain(sections[address]["text"])])
            if level == 2 and heading:
                contents.append(f'<li><a href="#{html.escape(heading)}">{inline(title)}</a></li>')
        # The name of the page is first, also when its text starts with a deeper heading.
        if not article[0].startswith("<h1"):
            article.insert(0, f"<h1>{html.escape(page['title'])}</h1>")
        language = page["page"].removeprefix("sdk/")
        client = language != page["page"]
        if client:
            article.insert(1, site_release.install(release, language))
        # A wide window shows the headings beside the text, and a small one in a list that opens below the title.
        beside = ""
        if len(contents) > 1:
            on_page = f'<nav aria-label="On this page"><ul>{"".join(contents)}</ul></nav>'
            article.insert(1, f"<details><summary>On this page</summary>{on_page}</details>")
            beside = f'<aside class="on-page"><p>On this page</p>{on_page}</aside>'
        turn = "".join(
            f'<a class="{kind}" href="{way(file_of(other["page"]))}"><span>{word}</span>{html.escape(other["title"])}</a>'
            for kind, word, other in [
                ("back", "Before", data[number - 1] if number else None),
                ("next", "Next", data[number + 1] if number + 1 < len(data) else None),
            ]
            if other
        )
        # A screen reader lists the tables of a page by their names.
        numbers = itertools.count(1)
        article = re.sub('aria-label="Table"', lambda _: f'aria-label="Table {next(numbers)}"', "".join(article))
        folder = posixpath.dirname(name)
        as_text = posixpath.basename(name).replace(".html", ".md")
        text = (
            f'<nav class="turn" aria-label="Pages before and after">{turn}</nav>'
            f'<p class="as-text">For agents: <a href="{way(name).replace(".html", ".md")}">this page as Markdown</a></p></main>'
        )
        text = f'<main id="content"><article>{article}</article>{text}'
        body = f'<div class="docs">{moved(side(parts, page) + text, folder)}{beside}</div>'
        title = f"{page['title']} | HonkDB"
        files[name] = frame(start, title, sentence(page["description"]), body, markdown=as_text)
        as_markdown = markdown(page, sections, lambda other: way(file_of(other), folder).replace(".html", ".md"))
        texts[page["page"]] = with_install(as_markdown, release, language) if client else as_markdown
    lists = "".join(
        f"<section><h2>{html.escape(part)}</h2><ul>"
        + "".join(
            f'<li><a href="{file_of(p["page"])}">{html.escape(p["title"])}</a><p>{inline(sentence(p["description"]))}</p></li>'
            for p in entries
        )
        + "</ul></section>"
        for part, entries in parts.items()
    )
    text = (
        f'New here? <a href="docs/start.html">Start</a> takes about ten minutes. These documents are for version {html.escape(version)}, '
        "and the apps have most of them too, under Help."
    )
    body = f'<div class="docs all"><main id="content"><h1>Documents</h1><p>{text}</p>{lists}</main></div>'
    about = "How to use HonkDB and its query language, HonkQuery."
    files["docs.html"] = frame(start, "Documents | HonkDB", about, body, root="")

    found = {name: text.encode() for name, text in files.items()}
    found |= {file_of(page).replace(".html", ".md"): text.encode() for page, text in texts.items()}
    found["docs/docs.json"] = DOCUMENTS.read_bytes()
    found["docs/openapi.yaml"] = (ROOT / "docs/api/openapi.yaml").read_bytes()
    found["docs/search.json"] = json.dumps(search, ensure_ascii=False, separators=(",", ":")).encode()
    # An agent can keep these two files without their address, so their links are complete when the address is known.
    base = f"{origin}/" if origin else ""
    head = docs.LLMS.read_text("utf-8").split("\n## ")[0].strip()
    lines = [head]
    for part, entries in parts.items():
        rows = [f"- [{p['title']}]({base}{file_of(p['page']).replace('.html', '.md')}): {p['description']}" for p in entries]
        lines.append(f"## {part}\n\n" + "\n".join(rows))
    full = f"All pages in one file: [llms-full.txt]({base}llms-full.txt). For a program: [docs.json]({base}docs/docs.json), [openapi.yaml]({base}docs/openapi.yaml)."
    found["llms.txt"] = ("\n\n".join([head, full, *lines[1:]]) + "\n").encode()
    whole = []
    for page in data:
        text = markdown(page, sections, lambda other: f"{base}{file_of(other).replace('.html', '.md')}")
        language = page["page"].removeprefix("sdk/")
        whole.append(with_install(text, release, language) if language != page["page"] else text)
    found["llms-full.txt"] = "\n---\n\n".join([head + "\n", *whole]).encode()

    size = f"{len(found['llms-full.txt']) / 1000:.0f} kB"
    for name, title, about in FIXED:
        text = (FRAGMENTS / name).read_text("utf-8").replace("@FULL@", size)
        text = site_release.fill(text, release)
        body = f'<div class="docs one"><main id="content"><article>{text}</article></main></div>'
        # The host shows 404.html for each wrong address, so its own addresses start at the root.
        found[name] = frame(start, f"{title} | HonkDB", about, body, root="/" if name == "404.html" else "").encode()
    check({name: data.decode() for name, data in found.items() if name.endswith(".html")}, found.keys() | OTHER_FILES)
    return found


def with_install(text, release, language):
    """The Markdown page of a client, with the command to install it below its name."""
    name, _, rest = text.partition("\n")
    return f"{name}\n\n{site_release.install_text(release, language)}\n{rest}"


SCRIPTS = [{"src": f"{root}docs.js", "type": "module"} for root in ("", "../", "/")]


class Reader(html.parser.HTMLParser):
    """Collects the addresses and the ids, and refuses what no page of the documents has."""

    def __init__(self):
        super().__init__()
        self.ids, self.links, self.open = set(), [], []

    def handle_starttag(self, tag, attrs):
        names = {name for name, _ in attrs}
        assert tag in ELEMENTS and names <= ELEMENTS[tag], f"<{tag}> has {sorted(names)}"
        attrs = dict(attrs)
        # The text of a script stays forbidden: the only one is a file of the website.
        assert tag != "script" or attrs in SCRIPTS, "a page has another script"
        if tag not in {"img", "link", "meta"}:
            self.open.append(tag)
        if "id" in attrs:
            assert attrs["id"] not in self.ids, f"two elements have the id {attrs['id']}"
            self.ids.add(attrs["id"])
        self.links += [attrs[name] for name in ("href", "src") if name in attrs]

    def handle_endtag(self, tag):
        assert self.open and self.open.pop() == tag, f"</{tag}> has no start"


def check(files, others=frozenset()):
    """Each link of a page must lead to a page and a heading that exist, or to another site with https. `others` are the
    files that are not HTML, or that another script makes."""
    found = {}
    for name, text in files.items():
        reader = found[name] = Reader()
        reader.feed(text)
        reader.close()
        assert not reader.open, f"{name} does not close {reader.open}"
    for name, reader in found.items():
        for link in reader.links:
            if link.startswith("https://"):
                continue
            page, _, heading = link.partition("#")
            # The page for a wrong address has addresses that start at the root.
            page = page[1:] if page.startswith("/") else posixpath.normpath(posixpath.join(posixpath.dirname(name), page)) if page else name
            assert page in found or page in others, f"{name}: nothing has the address {link}"
            assert not heading or page not in found or heading in found[page].ids, f"{name}: no heading for {link}"
