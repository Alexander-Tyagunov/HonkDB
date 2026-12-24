#!/usr/bin/env python3
"""Makes and checks the data of the website in site/. It needs only Python and the `lobster` command.

    scripts/site.py make LOBSTER     write site/orders.bin from the demo shop
    scripts/site.py check LOBSTER    the page and the demo shop agree, and the page loads nothing from outside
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

SITE = pathlib.Path(__file__).resolve().parent.parent / "site"
STATUS = ["open", "paid", "shipped", "refunded"]
COUNTRIES = ["BR", "DE", "ES", "FR", "JP", "SE", "UK", "US"]
STORY = 'orders | where status = "paid" | group customer.country | agg revenue = sum(total) | sort -revenue'
# What a visitor loads before the first scroll, compressed.
BUDGET = 400_000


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
        self.tags, self.policy = set(), None

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        self.tags.add(tag)
        self.ids.add(attrs.get("id"))
        if attrs.get("http-equiv") == "Content-Security-Policy":
            self.policy = attrs["content"]
        inline = [name for name in attrs if name == "style" or name.startswith("on")]
        assert not inline, f"the policy refuses {inline[0]} in <{tag}>"
        if tag == "a":
            if attrs["href"].startswith("#"):
                self.anchors.append(attrs["href"][1:])
            return
        for name in ("src", "href"):
            if attrs.get(name):
                self.loads.append(attrs[name])
        for part in attrs.get("srcset", "").split(","):
            if part.strip():
                self.loads.append(part.split()[0])

    def handle_data(self, data):
        self.text.append(data)


def check(query):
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

    header = (SITE / "_headers").read_text()
    assert page.policy and page.policy in header, "the policy of the page and of _headers differ"
    assert "form" not in page.tags, "the page must not have a form"
    allowed = {".html", ".css", ".js", ".bin", ".md", ".txt", ".woff2", ".svg", ".webp", ""}
    for file in SITE.rglob("*"):
        assert file.is_dir() or file.suffix in allowed, f"{file} does not belong to the site"
        if file.suffix in {".html", ".css", ".js", ".svg"}:
            code = file.read_text().replace("http://www.w3.org/2000/svg", "")
            for word in ("lob_", "/Users/", "document.cookie", "innerHTML", "eval(", "sendBeacon", "@import"):
                assert word not in code, f"{file.name} has {word}"
            assert file.suffix == ".html" or "//" not in re.sub(r"^\s*//.*|\s//\s.*", "", code, flags=re.M), (
                f"{file.name} has an address of another host"
            )

    first = ["index.html", "style.css", "boot.js", "main.js", "scene.js", "lobster.js", "orders.bin"]
    size = sum(len(gzip.compress((SITE / name).read_bytes())) for name in first)
    size += sum(font.stat().st_size for font in SITE.glob("fonts/*.woff2"))
    assert size < BUDGET, f"the first view needs {size:,} bytes"
    print(f"site: the numbers agree with the demo shop, and the first view needs {size:,} bytes")


class Handler(http.server.SimpleHTTPRequestHandler):
    def end_headers(self):
        for line in (SITE / "_headers").read_text().splitlines():
            if line.startswith("  "):
                name, value = line.strip().split(": ", 1)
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
