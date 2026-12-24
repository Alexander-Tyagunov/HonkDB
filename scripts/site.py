#!/usr/bin/env python3
"""Makes and checks the data of the website in site/. It needs only Python and the `lobster` command.

    scripts/site.py make LOBSTER     write site/orders.bin from the demo shop
    scripts/site.py check LOBSTER    compare the page with the demo shop, and site/ with the lists in this script
    scripts/site.py serve [PORT]     show the page on this computer, with the headers of site/_headers
"""

import functools
import gzip
import html.parser
import http.server
import json
import pathlib
import re
import subprocess
import sys
import tempfile
import urllib.parse

SITE = pathlib.Path(__file__).resolve().parent.parent / "site"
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
HEADERS = {
    "Content-Security-Policy": f"{POLICY}; frame-ancestors 'none'",
    "X-Content-Type-Options": "nosniff",
    "Referrer-Policy": "no-referrer",
    "Permissions-Policy": "camera=(), microphone=(), geolocation=()",
    "Cross-Origin-Opener-Policy": "same-origin",
}
# A visitor can load these files and no others.
SERVED = {
    "index.html", "style.css", "boot.js", "main.js", "scene.js", "lobster.js", "orders.bin",
    "fonts/LICENSE-Inter.txt", "fonts/LICENSE-JetBrainsMono.txt", "fonts/inter.woff2", "fonts/jetbrains-mono.woff2",
    "img/app-blocks.webp", "img/app-history.webp", "img/app-import.webp", "img/icon.svg", "img/lobster.svg",
    *(f"img/step-{step}-{scheme}.webp" for step in range(5) for scheme in ("dark", "light")),
}  # fmt: skip
FILES = SERVED | {"README.md", "_headers"}
LINKS = {"https://rustup.rs"}
# Tokens, keys, home folders, and code that can run text or keep data about a visitor.
FORBIDDEN = [
    "lob_", "PRIVATE KEY", "/Users/", "/home/", "document.cookie", "document.write", "innerHTML", "outerHTML",
    "insertAdjacentHTML", "eval(", "new Function", "sendBeacon", "localStorage", "sessionStorage", "@import",
]  # fmt: skip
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
        data += round(total * 10).to_bytes(2, "little")
        data.append(STATUS.index(status) << 4 | COUNTRIES.index(country))
    return bytes(data)


class Page(html.parser.HTMLParser):
    """Collects the text, and each address that the browser would load."""

    def __init__(self):
        super().__init__()
        self.text, self.loads, self.ids, self.anchors = [], [], set(), []
        self.tags, self.metas, self.links = set(), [], set()

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        self.tags.add(tag)
        self.ids.add(attrs.get("id"))
        if tag == "meta" and ("http-equiv" in attrs or attrs.get("name") == "referrer"):
            assert not self.loads, "the policy must come before the first file that the page loads"
            self.metas.append((attrs.get("http-equiv") or attrs["name"], attrs["content"]))
        assert tag != "script" or attrs.get("src"), "the policy refuses a script inside the page"
        assert "referrerpolicy" not in attrs, f"<{tag}> changes the referrer policy"
        inline = [name for name in attrs if name == "style" or name.startswith("on")]
        assert not inline, f"the policy refuses {inline[0]} in <{tag}>"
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


def check_files():
    found = {str(path.relative_to(SITE)) for path in SITE.rglob("*") if path.is_symlink() or not path.is_dir()}
    assert found == FILES, f"site/ and the list of files differ: {sorted(found ^ FILES)}"
    for name in sorted(FILES):
        file = SITE / name
        assert not file.is_symlink(), f"{name} is a link"
        data = file.read_bytes()
        for call in STORED:
            data = data.replace(call, b"")
        for word in FORBIDDEN:
            assert word.encode() not in data, f"{name} has {word}"
        if file.suffix in {".css", ".js", ".svg"}:
            code = data.decode().replace("http://www.w3.org/2000/svg", "")
            code = re.sub(r"^\s*//.*|\s//\s.*", "", code, flags=re.M)
            assert "//" not in code, f"{name} has an address of another host"
    lines = "".join(f"  {name}: {value}\n" for name, value in HEADERS.items())
    assert (SITE / "_headers").read_text() == f"/*\n{lines}", "_headers does not have exactly the headers of this script"


def check(query):
    check_files()
    page = Page()
    page.feed((SITE / "index.html").read_text())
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
        assert f"{number:,}" in text, f"the page does not have {name}: {number:,}"
    assert answer["stats"]["plan"] == "index orders.status"
    for country, revenue in answer["rows"]:
        assert f"{country} {revenue:,.2f}" in text, f"the table does not have {country} {revenue:,.2f}"

    for address in page.loads:
        assert "//" not in address, f"the page loads {address} from outside"
        assert (SITE / address).is_file(), f"{address} is missing"
    for anchor in page.anchors:
        assert anchor in page.ids, f"nothing has the id {anchor}"

    metas = [("Content-Security-Policy", POLICY), ("referrer", "no-referrer")]
    assert page.metas == metas, f"the page does not have exactly the policy of this script: {page.metas}"
    assert page.links == LINKS, f"the links to other sites differ from the list: {page.links ^ LINKS}"
    refused = page.tags & {"form", "iframe", "object", "embed", "base", "style"}
    assert not refused, f"the page must not have {refused}"

    first = ["index.html", "style.css", "boot.js", "main.js", "scene.js", "lobster.js", "orders.bin"]
    size = sum(len(gzip.compress((SITE / name).read_bytes())) for name in first)
    size += sum(font.stat().st_size for font in SITE.glob("fonts/*.woff2"))
    assert size < BUDGET, f"the first view needs {size:,} bytes"
    print(f"site: the numbers agree with the demo shop, and the first view needs {size:,} bytes")


class Handler(http.server.SimpleHTTPRequestHandler):
    """Serves the listed files. A folder, a hidden file and a link get the answer 404."""

    def send_head(self):
        name = urllib.parse.unquote(self.path.split("?")[0])[1:] or "index.html"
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
        case ["serve", *port]:
            address = ("127.0.0.1", int(port[0]) if port else 7611)
            print(f"http://{address[0]}:{address[1]}")
            handler = functools.partial(Handler, directory=SITE)
            http.server.ThreadingHTTPServer(address, handler).serve_forever()
        case _:
            sys.exit(__doc__)


if __name__ == "__main__":
    main()
