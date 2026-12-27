#!/usr/bin/env python3
"""Makes and checks the data of the website in site/. It needs only Python and the `lobster` command.

    scripts/site.py make LOBSTER     write site/orders.bin from the demo shop
    scripts/site.py check LOBSTER    compare the page with the demo shop, and site/ with the lists in this script
    scripts/site.py serve [PORT]     show the website on this computer, with the headers of site/_headers
    scripts/site.py build FOLDER     write the complete website, with the documents, to a new folder
"""

import functools
import gzip
import hashlib
import html.parser
import http.server
import io
import json
import pathlib
import re
import subprocess
import sys
import tempfile
import urllib.parse
from decimal import Decimal

# A clean checkout must stay clean, see site/README.md.
sys.dont_write_bytecode = True
import site_docs  # noqa: E402

if not __debug__:
    sys.exit("site.py cannot check anything here: `python3 -O` and PYTHONOPTIMIZE switch off its rules")

ROOT = pathlib.Path(__file__).resolve().parent.parent
SITE = ROOT / "site"
STATUS = ["open", "paid", "shipped", "refunded"]
COUNTRIES = ["BR", "DE", "ES", "FR", "JP", "SE", "UK", "US"]
STORY = 'orders | where status = "paid" | group customer.country | agg revenue = sum(total) | sort -revenue'
# What a visitor loads before the first scroll, compressed.
BUDGET = 400_000
# The page and site/_headers must have exactly these values. Change them only after a security review.
POLICY = (
    "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self'; "
    "connect-src 'self'; base-uri 'none'; form-action 'none'"
)
# The first lines of the page. A browser ignores a policy that comes after the start of the body.
START = f"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="{POLICY}">
<meta name="referrer" content="no-referrer">
"""
HEADERS = {
    "Content-Security-Policy": f"{POLICY}; frame-ancestors 'none'",
    "X-Content-Type-Options": "nosniff",
    "Referrer-Policy": "no-referrer",
    "Permissions-Policy": "camera=(), microphone=(), geolocation=()",
    "Cross-Origin-Opener-Policy": "same-origin",
}
# A visitor can load these files and no others.
SERVED = {
    "index.html", "style.css", "docs.css", "boot.js", "main.js", "scene.js", "lobster.js", "orders.bin",
    "fonts/LICENSE-Inter.txt", "fonts/LICENSE-JetBrainsMono.txt", "fonts/inter.woff2", "fonts/jetbrains-mono.woff2",
    "img/app-blocks.webp", "img/app-history.webp", "img/app-import.webp", "img/icon.svg", "img/lobster.svg",
    *(f"img/step-{step}-{scheme}.webp" for step in range(5) for scheme in ("dark", "light")),
}  # fmt: skip
FILES = SERVED | {"README.md", "_headers"}
# A host can read these in the root of the repository, and then change the headers or run code.
HOST_FILES = {
    "_headers", "_redirects", "_routes.json", "_worker.js", "functions", "netlify", "netlify.toml", "vercel.json",
    "wrangler.json", "wrangler.jsonc", "wrangler.toml",
}  # fmt: skip
LINKS = {"https://rustup.rs", "docs/index.html"}
# Every file that a visitor loads needs a new SHA-256 here after a review of its change. The other checks read the page
# with Python, and a browser can read the same page in another way. `check` compares orders.bin with the demo shop.
HASHES = {
    "boot.js": "63c44fe38b1d45c09f5682e0f3c5f55479790da04378de54851457bd70d6ce02",
    "docs.css": "f4305a6a706a531618e922bb1a1d0fcf6093644a2852790e8f170987e429e4a5",
    "fonts/LICENSE-Inter.txt": "40dfe0003dcd0bbde5a51ef5df205076e0e2921bd3ba190dae4ef783d74f919b",
    "fonts/LICENSE-JetBrainsMono.txt": "30f0c136e3c88e422d0791acd97238870f9054a9729bc34cf2ff0d4ed8cac4ad",
    "fonts/inter.woff2": "d3b6f532913682f824f05db7eea6be0124d2d192ccb04c12174a8ded4e2255a8",
    "fonts/jetbrains-mono.woff2": "8d2c67e2dfa949b65f72f18959834057fb74c6db58e08c5147fad0429270ac31",
    "img/app-blocks.webp": "0b1bc9f563c169bb21978dea9689ea5104cab804cc6adb7a1a8076d98d956eb3",
    "img/app-history.webp": "3848b49e7e8ca21f873bd50087d0d4e948680e068a8f27018ca748dc0a8bf633",
    "img/app-import.webp": "7b8553c3438f88788b13e571209886e4721ca0c23ee237c4e29843242c131563",
    "img/icon.svg": "ca01981038ff533141d0b683d757590b0663142f874da9a3f137edfaf1061195",
    "img/lobster.svg": "38f3d4a327245c25e6a90fe491b5e1d655ecd306a52f06fd7ab43c29b80a8e35",
    "img/step-0-dark.webp": "f766a0ada207588be43eb3d52d4d876f8c388f9b4e39782a4f4fe5052a5a60e8",
    "img/step-0-light.webp": "dffe466677dea038a8fef012c0c3d76c27f301c1f3781800191f987f4a85c522",
    "img/step-1-dark.webp": "3acda492a7100ffe160c6027e119c69cc4ffbea73faddd28d669f215d7387993",
    "img/step-1-light.webp": "e9492ef720de5ba528b5319c87ec7396de5a4141b7ee118639f856f132955676",
    "img/step-2-dark.webp": "6b650f9e66ff51508266e387c6b0cc702582ccc00b46d8129a41e8b057debd5d",
    "img/step-2-light.webp": "16b2b61b45b80d0e7edaac780cafd652003ca42ac5c9fa86381811473f220de2",
    "img/step-3-dark.webp": "03dd425b804c16d4e36c56d1d929bc1cc4728a9d17ab773cc2b6c1fcc7959c51",
    "img/step-3-light.webp": "3c2181097520719dd276987186f1d62cbf35eb3a25bf5e6a906e25c7a6ad4752",
    "img/step-4-dark.webp": "6c28093274ec02e77ac2df77da53dadffba7fc56aa83805b338634a7026b78c0",
    "img/step-4-light.webp": "758e4862ec5ff06900162f203781ec573f37ab741f12fd54926c616ac4642cf0",
    "index.html": "d0da63c46f38b8c3d8950c3353c89da244972c9e64adfef953003170059a53fa",
    "lobster.js": "05a64415fc29d2feb54db7361c9307c28668d05a8ce1898e5c5828d5515935a8",
    "main.js": "92f1e31f8be83e992d99dec46d448e8db415e2b7209dab1a509e50ee07eb2fcd",
    "scene.js": "1399b07f751cff9ffa60934ce18f4cc24fddaa138d777ad951055a265d614e93",
    "style.css": "20a39c8ee0e68108e7253a8557938b437a9251b12fd25285dd5cc0e9992dd218",
}
# The elements of the page after START, and the attributes that each of them may have.
ELEMENTS = {
    "a": "class href", "button": "class type", "div": "aria-hidden class id", "dl": "class", "header": "class",
    "img": "alt height loading src width", "li": "class", "link": "as crossorigin href rel type",
    "main": "id", "meta": "content media name", "nav": "aria-label", "ol": "class", "p": "class",
    "picture": "class", "pre": "class", "script": "src type", "section": "class id", "source": "media srcset",
    "span": "", "table": "class", "th": "scope",
    **dict.fromkeys(
        "body canvas caption code dd dt footer h1 h2 mark strong tbody td thead title tr ul".split(), ""
    ),
}  # fmt: skip
# The names that a meta element may have after START.
METAS = {"color-scheme", "description", "theme-color", "viewport"}
# Tokens, keys, home folders, and code that can run text or keep data about a visitor.
FORBIDDEN = [
    "lob_", "PRIVATE KEY", "/Users/", "/home/", "document.cookie", "document.write", "innerHTML", "outerHTML",
    "insertAdjacentHTML", "eval(", "new Function", "sendBeacon", "localStorage", "sessionStorage",
    "indexedDB", "@import", "window.open", "location.href", "location.assign", "location.replace",
]  # fmt: skip
# A download that goes straight into a shell.
PIPED = re.compile(rb"\b(curl|wget)\b[^\n]*(\||&#124;|&vert;)\s*(sudo\s+)?\w*sh\b|(\$|<|&lt;)\((curl|wget)\b")
# The one thing that the page may store: the choice of a visitor between 3D and still pictures.
STORED = [b'localStorage.getItem("motion")', b'localStorage.setItem("motion"']


def ask(lobster, db, query):
    run = [lobster, "query", db, query, "--max-rows", "100000"]
    return json.loads(subprocess.run(run, check=True, capture_output=True, text=True).stdout)


def with_shop(lobster, use):
    with tempfile.TemporaryDirectory() as folder:
        db = f"{folder}/shop.lobster"
        subprocess.run([lobster, "demo", db], check=True, capture_output=True)
        return use(functools.partial(ask, lobster, db))


def orders(query):
    """Three bytes for each order: the total in tenths, then status and country."""
    rows = query("orders | select id, status, customer.country, total | sort id")["rows"]
    data = bytearray()
    for _, status, country, total in rows:
        data += round(Decimal(total) * 10).to_bytes(2, "little")
        data.append(STATUS.index(status) << 4 | COUNTRIES.index(country))
    return bytes(data)


class Page(html.parser.HTMLParser):
    """Collects the text, and each address that the browser would load."""

    def __init__(self):
        super().__init__()
        self.text, self.loads, self.ids, self.anchors = [], [], set(), []
        self.links = set()

    def handle_starttag(self, tag, attrs):
        names = [name for name, _ in attrs]
        assert tag in ELEMENTS, f"<{tag}> is not on the list of elements"
        extra = set(names) - set(ELEMENTS[tag].split())
        assert not extra, f"<{tag}> must not have {sorted(extra)}"
        # A browser uses the first of two equal attributes, and dict() the last.
        assert len(names) == len(set(names)), f"<{tag}> has an attribute two times"
        attrs = dict(attrs)
        self.ids.add(attrs.get("id"))
        assert tag != "meta" or attrs.get("name") in METAS, f"a meta element is a {attrs.get('name')}"
        assert tag != "script" or attrs.get("src"), "the policy refuses a script inside the page"
        assert tag != "link" or attrs["rel"] in {"icon", "preload", "stylesheet"}, f"a link is a {attrs['rel']}"
        if tag == "a":
            if attrs["href"].startswith("#"):
                self.anchors.append(attrs["href"][1:])
            else:
                self.links.add(attrs["href"])
            return
        for name in ("src", "href"):
            if attrs.get(name):
                self.loads.append(attrs[name])
        for part in attrs.get("srcset", "").split(","):
            if part.strip():
                self.loads.append(part.split()[0])

    def handle_data(self, data):
        self.text.append(data)


def read_page():
    """Parses index.html. It refuses each `<` that does not start a tag, such as a comment, because Python and a
    browser can disagree on where such a part ends."""
    text = (SITE / "index.html").read_text(encoding="utf-8")
    assert text.startswith(START), "the page must start with the lines of START in this script"
    text = text[len(START) :]
    odd = re.search(r"<(?!/?[a-z]).{0,20}", text, flags=re.S)
    assert not odd, f"the page has a `<` that does not start a tag: {odd[0]!r}"
    page = Page()
    page.feed(text)
    page.close()
    return page


def check_files():
    host = sorted(path.name for path in ROOT.iterdir() if path.name.lower() in HOST_FILES)
    assert not host, f"a host can read these files and change the website: {host}"
    found = {str(path.relative_to(SITE)) for path in SITE.rglob("*") if path.is_symlink() or not path.is_dir()}
    assert found == FILES, f"site/ and the list of files differ: {sorted(found ^ FILES)}"
    assert HASHES.keys() == SERVED - {"orders.bin"}, "each served file needs a SHA-256"
    changed = []
    for name in sorted(FILES):
        file = SITE / name
        assert not file.is_symlink(), f"{name} is a link"
        data = file.read_bytes()
        digest = hashlib.sha256(data).hexdigest()
        if HASHES.get(name, digest) != digest:
            changed.append(f"{name}: {digest}")
        assert not PIPED.search(data), f"{name} sends a download into a shell"
        for call in STORED:
            data = data.replace(call, b"")
        for word in FORBIDDEN:
            assert word.encode() not in data, f"{name} has {word}"
        if file.suffix in {".css", ".js", ".svg"}:
            code = data.decode().replace("http://www.w3.org/2000/svg", "")
            code = re.sub(r"^\s*//.*|\s//\s.*", "", code, flags=re.M)
            assert "//" not in code, f"{name} has an address of another host"
    assert not changed, f"changed files, with their SHA-256 for after a review: {', '.join(changed)}"
    lines = "".join(f"  {name}: {value}\n" for name, value in HEADERS.items())
    assert (SITE / "_headers").read_text() == f"/*\n{lines}", "_headers differs from the headers of this script"


def check(query):
    check_files()
    page = read_page()
    text = re.sub(r"\s+", " ", "".join(page.text))

    assert orders(query) == (SITE / "orders.bin").read_bytes(), "orders.bin is old: run `make`"
    answer = query(STORY)
    top_country, top_revenue = answer["rows"][0]
    top_orders = query(f'orders | where status = "paid" and customer.country = "{top_country}" | agg n = count()')
    story = {
        "the orders": query("orders | agg n = count()")["rows"][0][0],
        "the paid orders": answer["stats"]["scanned"],
        "the orders that it skips": 31_500 - answer["stats"]["scanned"],
        "the revenue of the first country": top_revenue,
        "the orders of the first country": top_orders["rows"][0][0],
    }
    for name, number in story.items():
        number = Decimal(number)
        assert f"{number:,}" in text, f"the page does not have {name}: {number:,}"
    assert answer["stats"]["plan"] == "index orders.status"
    for country, revenue in answer["rows"]:
        revenue = Decimal(revenue)
        assert f"{country} {revenue:,.2f}" in text, f"the table does not have {country} {revenue:,.2f}"

    for address in page.loads:
        assert "//" not in address, f"the page loads {address} from outside"
        assert (SITE / address).is_file(), f"{address} is missing"
    for anchor in page.anchors:
        assert anchor in page.ids, f"nothing has the id {anchor}"

    assert page.links == LINKS, f"the links to other sites differ from the list: {page.links ^ LINKS}"

    first = ["index.html", "style.css", "boot.js", "main.js", "scene.js", "lobster.js", "orders.bin"]
    size = sum(len(gzip.compress((SITE / name).read_bytes())) for name in first)
    size += sum(font.stat().st_size for font in SITE.glob("fonts/*.woff2"))
    assert size < BUDGET, f"the first view needs {size:,} bytes"
    site_docs.pages(START)
    print(f"site: the numbers agree with the demo shop, and the first view needs {size:,} bytes")


def website():
    """Each file that a visitor can load: the ones of site/, and the documents."""
    documents = site_docs.pages(START)
    assert not documents.keys() & SERVED, "a document has the name of another file"
    return {name: (SITE / name).read_bytes() for name in sorted(SERVED)} | documents


def build(folder):
    folder = pathlib.Path(folder)
    check_files()
    # An old file in the folder would become public too.
    folder.mkdir(parents=True)
    files = website() | {"_headers": (SITE / "_headers").read_bytes()}
    for name, data in files.items():
        (folder / name).parent.mkdir(parents=True, exist_ok=True)
        (folder / name).write_bytes(data)
    print(f"site: wrote {len(files)} files to {folder}")


class Handler(http.server.SimpleHTTPRequestHandler):
    """Serves the listed files. A folder, a hidden file and a link get the answer 404."""

    documents = {}

    def send_head(self):
        name = urllib.parse.unquote(self.path.split("?")[0])[1:] or "index.html"
        if name in self.documents:
            data = self.documents[name]
            self.send_response(200)
            self.send_header("Content-Type", self.guess_type(name))
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            return io.BytesIO(data)
        if name not in SERVED or (SITE / name).resolve() != SITE / name:
            self.send_error(404)
            return None
        self.path = f"/{name}"
        return super().send_head()

    def end_headers(self):
        for name, value in HEADERS.items():
            self.send_header(name, value)
        super().end_headers()


def main():
    match sys.argv[1:]:
        case ["make", lobster]:
            (SITE / "orders.bin").write_bytes(with_shop(lobster, orders))
        case ["check", lobster]:
            with_shop(lobster, check)
        case ["build", folder]:
            build(folder)
        case ["serve", *port]:
            address = ("127.0.0.1", int(port[0]) if port else 7611)
            print(f"http://{address[0]}:{address[1]}")
            Handler.documents = site_docs.pages(START)
            handler = functools.partial(Handler, directory=SITE)
            http.server.ThreadingHTTPServer(address, handler).serve_forever()
        case _:
            sys.exit(__doc__)


if __name__ == "__main__":
    main()
