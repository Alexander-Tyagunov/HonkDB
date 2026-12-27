#!/usr/bin/env python3
"""Makes and checks the data of the website in site/. It needs only Python and the `lobster` command.

    scripts/site.py make LOBSTER     write site/orders.bin from the demo shop
    scripts/site.py check LOBSTER    compare the page with the demo shop, and site/ with the lists in this script
    scripts/site.py links            open each address of another site, and list the ones that do not answer
    scripts/site.py serve [PORT]     show the website on this computer, with the headers of site/_headers
    scripts/site.py build FOLDER [ORIGIN]
                                     write the complete website, with the documents, to a new folder. With its address,
                                     such as https://example.com, it also has what search engines and previews need
"""

import concurrent.futures
import functools
import gzip
import hashlib
import html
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
import urllib.request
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
    "Strict-Transport-Security": "max-age=31536000",
}
# A visitor can load these files and no others.
SERVED = {
    "index.html", "style.css", "docs.css", "boot.js", "main.js", "scene.js", "lobster.js", "copy.js", "docs.js", "find.js",
    "orders.bin",
    "fonts/LICENSE-Inter.txt", "fonts/LICENSE-JetBrainsMono.txt", "fonts/inter.woff2", "fonts/jetbrains-mono.woff2",
    "img/app-charts-dark.webp", "img/app-charts-light.webp", "img/app-import.webp", "img/icon.svg", "img/icon-180.png",
    "img/lobster.svg", "img/social.jpg",
    *(f"img/step-{step}-{scheme}.webp" for step in range(5) for scheme in ("dark", "light")),
}  # fmt: skip
# Parts of the pages that site_docs.py makes.
FRAGMENTS = {"pages/404.html", "pages/footer.html", "pages/tools.html"}
FILES = SERVED | FRAGMENTS | {"README.md", "_headers"}
# A host can read these in the root of the repository, and then change the headers or run code.
HOST_FILES = {
    "_headers", "_redirects", "_routes.json", "_worker.js", "functions", "netlify", "netlify.toml", "vercel.json",
    "wrangler.json", "wrangler.jsonc", "wrangler.toml",
}  # fmt: skip
LINKS = {"https://rustup.rs"}
# Every file that a visitor loads needs a new SHA-256 here after a review of its change. The other checks read the page
# with Python, and a browser can read the same page in another way. `check` compares orders.bin with the demo shop.
HASHES = {
    "boot.js": "63c44fe38b1d45c09f5682e0f3c5f55479790da04378de54851457bd70d6ce02",
    "copy.js": "dcc875bb4d27c52758d3ccb4b9d95810b57cff12d3f42389ebd96f160fa9d8b9",
    "docs.css": "13f1ee6ae993993a502add189ce8b883f4308edebbec98d915eb8d63331c94cb",
    "docs.js": "ef8055e2971abd4e877099504d13c987034b059bd138280ae7912d4ac861b584",
    "find.js": "5d5b42a160ebe89c169fe6d4e9a135d7aa44a00e98cb1f25c23aca1caef8ab33",
    "fonts/LICENSE-Inter.txt": "40dfe0003dcd0bbde5a51ef5df205076e0e2921bd3ba190dae4ef783d74f919b",
    "fonts/LICENSE-JetBrainsMono.txt": "30f0c136e3c88e422d0791acd97238870f9054a9729bc34cf2ff0d4ed8cac4ad",
    "fonts/inter.woff2": "d3b6f532913682f824f05db7eea6be0124d2d192ccb04c12174a8ded4e2255a8",
    "fonts/jetbrains-mono.woff2": "8d2c67e2dfa949b65f72f18959834057fb74c6db58e08c5147fad0429270ac31",
    "img/app-charts-dark.webp": "01bb8610ecc05fda33aa72699f870c66b66c0c74fed8ec08552d9c86f50482f9",
    "img/app-charts-light.webp": "8e86b2397d879b65db3bcd5c3afcbf590e8e4cb43a33a7ea02ac87e09a94fd74",
    "img/app-import.webp": "0f3ab701e30b1475117101a1498def949316a42a6a0730c205dd5f6c1767dfaa",
    "img/icon-180.png": "8d4ecff5e1a7e3c56fd7ae3a26f0020a9e6dda306adb726d4e1eff5a606d6c53",
    "img/icon.svg": "ca01981038ff533141d0b683d757590b0663142f874da9a3f137edfaf1061195",
    "img/lobster.svg": "38f3d4a327245c25e6a90fe491b5e1d655ecd306a52f06fd7ab43c29b80a8e35",
    "img/social.jpg": "7e698f02923c9f708558e88ef8e32ff7a802ac65cbc6be973e889f3f9f0c2ad7",
    "img/step-0-dark.webp": "050e515de712f7bbe609f2ef68067f3b22a798af7f227553597e0310b8d78ff3",
    "img/step-0-light.webp": "547efd949d840d857a2daa6dda2e3ee464649886f18001c3b9d48fc7a299f47b",
    "img/step-1-dark.webp": "abec10ba1c696794f53a46260edccaf96ada8b16e8fb7674891eb2a2a5537bc5",
    "img/step-1-light.webp": "3bc8850400151a13acf96c0d41f593c7d87ed21ae0385e8fdf3aaba47744a99b",
    "img/step-2-dark.webp": "99516184711a66e0414db6d446a5dcfea6129d0e0435289f02eb043434c7f45c",
    "img/step-2-light.webp": "aa985d0016199f1f2e2f048793cc7768574948e059aad31cdd1174eaa5f8c266",
    "img/step-3-dark.webp": "629cbffe6330ab3e6c45eea0a26cb665716b3d57f6b319422d857346973bcaa1",
    "img/step-3-light.webp": "04ebbd885a5bd08f0f457c5ae7782eaa1d870ba3220f5266b0992a3fad7b294a",
    "img/step-4-dark.webp": "42d2cf6de6c20e2e51ae854155f957e7fb5a5eac4479c5427b59f0a3640915dc",
    "img/step-4-light.webp": "a55f44af6a76bd54faf3e222422d0ab4dc6a0201e0f28b96d6f0dba3b35be25a",
    "index.html": "e793b7b27d8f60b6399bc998371b8d29f74c6b578cdfdf56680e098c5066d1fd",
    "lobster.js": "0d46e93cdc7813e657022fbfac445867f9deadef474a29292072fe7e67e0d39e",
    "main.js": "177118beea8a2307db3862ad0733568051a34dc6047baad6d23d2427f66b8ac8",
    "pages/404.html": "f94918606ff0433892c72c5aa61044ed2865b68a92b67630782b921f79f6cf1c",
    "pages/footer.html": "0ecf431babd13e245ae6b5d7762a4be6a59f138a4cafde28e82b921808786c96",
    "pages/tools.html": "69e4a0eae308dc457f0fd402f2822aafda5281b0515515a6d75719ea63270a26",
    "scene.js": "096375ceb8f39c572115c83fc163dfe24a2b6a2d891109ae6922763738e87ae0",
    "style.css": "c3fdce34a2e5d467ed4d9ccf9e40cd9e9ec14beab7db4f3a229516bbde906799",
}
# The elements of the page after START, and the attributes that each of them may have.
ELEMENTS = {
    "a": "class href", "button": "class type", "code": "tabindex", "details": "name open",
    "div": "aria-hidden class id", "dl": "class", "header": "class",
    "img": "alt height loading src width", "li": "class", "link": "as crossorigin href rel type",
    "main": "id", "meta": "content media name", "nav": "aria-label", "ol": "class", "p": "class",
    "picture": "class", "pre": "class", "script": "src type", "section": "class id", "source": "media srcset",
    "span": "", "table": "class", "th": "scope",
    **dict.fromkeys(
        "body canvas caption dd dt footer h1 h2 h3 mark strong summary tbody td thead title tr ul".split(), ""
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
        assert tag != "link" or attrs["rel"] in {"apple-touch-icon", "icon", "preload", "stylesheet"}, f"a link is a {attrs['rel']}"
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
    assert HASHES.keys() == (SERVED | FRAGMENTS) - {"orders.bin"}, "each served file needs a SHA-256"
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

    outside = {link for link in page.links if ":" in link or link.startswith("/")}
    assert outside == LINKS, f"the links to other sites differ from the list: {outside ^ LINKS}"
    files = website()
    for link in page.links - outside:
        name, _, heading = link.partition("#")
        assert name in files, f"the page has a link to {link}, which does not exist"
        assert not heading or f'id="{heading}"'.encode() in files[name], f"no heading for {link}"
    foot = re.compile(r'<div class="foot">.*?</div>', re.S)
    own, others = (foot.search(text)[0] for text in ((SITE / "index.html").read_text("utf-8"), site_docs.footer("")))
    assert own == others, "the links at the end of index.html differ from pages/footer.html"

    first = ["index.html", "style.css", "boot.js", "main.js", "copy.js", "scene.js", "lobster.js", "orders.bin"]
    size = sum(len(gzip.compress((SITE / name).read_bytes())) for name in first)
    size += sum(font.stat().st_size for font in SITE.glob("fonts/*.woff2"))
    assert size < BUDGET, f"the first view needs {size:,} bytes"
    print(f"site: the numbers agree with the demo shop, and the first view needs {size:,} bytes")


def website(origin=""):
    """Each file that a visitor can load: the ones of site/, and the documents."""
    documents = site_docs.pages(START, origin)
    assert not documents.keys() & SERVED, "a document has the name of another file"
    files = {name: (SITE / name).read_bytes() for name in sorted(SERVED)} | documents
    return with_address(files, origin) if origin else files


def without_ending(text):
    """Hosts such as Cloudflare send a visitor from start.html to start, so a link goes there at once."""
    text = re.sub(r'(href="(?:/|\.\./)?)index\.html(?=["#])', lambda m: m[1] if m[1][-1] == "/" else f"{m[1]}./", text)
    text = re.sub(r'(href="[^":]*/)index\.html(?=["#])', r"\1", text)
    return re.sub(r'(href="[^":#]+)\.html(?=["#])', r"\1", text)


def with_address(files, origin):
    """Adds what needs the complete address of a page: the preview in a chat, and the list for search engines."""
    assert re.fullmatch(r"https://[a-z0-9-]+(\.[a-z0-9-]+)+", origin), "the address must look like https://example.com"
    addresses = []
    for name in sorted(files):
        if not name.endswith(".html") or name == "404.html":
            continue
        text = without_ending(files[name].decode())
        address = f"{origin}/{re.sub(r'(^|/)index$', r'\1', name.removesuffix('.html'))}"
        addresses.append(address)
        title = re.search("<title>(.*?)</title>", text)[1]
        about = re.search('<meta name="description" content="(.*?)">', text)[1]
        properties = {"type": "website", "site_name": "LobsterDB", "title": title, "description": about, "url": address,
                      "image": f"{origin}/img/social.jpg", "image:width": 1200, "image:height": 630}  # fmt: skip
        lines = [f'<link rel="canonical" href="{address}">', '<meta name="twitter:card" content="summary_large_image">']
        lines += [f'<meta property="og:{key}" content="{value}">' for key, value in properties.items()]
        files[name] = text.replace("</head>", "\n".join(lines) + "\n</head>", 1).encode()
    files["404.html"] = without_ending(files["404.html"].decode()).encode()
    rows = json.loads(files["docs/search.json"])
    rows = [[address.replace(".html", "", 1), *rest] for address, *rest in rows]
    files["docs/search.json"] = json.dumps(rows, ensure_ascii=False, separators=(",", ":")).encode()
    urls = "".join(f"<url><loc>{html.escape(address)}</loc></url>\n" for address in addresses)
    schema = "http://www.sitemaps.org/schemas/sitemap/0.9"
    files["sitemap.xml"] = f'<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="{schema}">\n{urls}</urlset>\n'.encode()
    files["robots.txt"] = f"User-agent: *\nAllow: /\nSitemap: {origin}/sitemap.xml\n".encode()
    return files


def build(folder, origin=""):
    folder = pathlib.Path(folder)
    check_files()
    files = website(origin) | {"_headers": (SITE / "_headers").read_bytes()}
    # An old file in the folder would become public too.
    folder.mkdir(parents=True)
    for name, data in files.items():
        (folder / name).parent.mkdir(parents=True, exist_ok=True)
        (folder / name).write_bytes(data)
    print(f"site: wrote {len(files)} files to {folder}")


def links():
    """A link that works today can die, so run this before each release. It needs the internet."""
    pages = [text.decode() for name, text in website().items() if name.endswith(".html")]
    found = sorted({html.unescape(link) for text in pages for link in re.findall(r'href="(https://[^"#]+)', text)})

    def answer(link):
        ask = urllib.request.Request(link, headers={"User-Agent": "Mozilla/5.0 (link check)"})
        try:
            with urllib.request.urlopen(ask, timeout=30) as page:
                return page.status
        except OSError as error:
            return error

    with concurrent.futures.ThreadPoolExecutor(8) as workers:
        answers = dict(zip(found, workers.map(answer, found)))
    wrong = [f"{link}: {said}" for link, said in answers.items() if said != 200]
    print("\n".join([*wrong, f"site: {len(found) - len(wrong)} of {len(found)} links answer"]))
    return 1 if wrong else 0


class Handler(http.server.SimpleHTTPRequestHandler):
    """Serves the listed files. For everything else it sends the page 404.html."""

    documents = {}
    extensions_map = http.server.SimpleHTTPRequestHandler.extensions_map | {
        ".md": "text/markdown; charset=utf-8", ".txt": "text/plain; charset=utf-8", ".woff2": "font/woff2",
        ".yaml": "text/yaml; charset=utf-8",
    }  # fmt: skip

    def send_head(self):
        name = urllib.parse.unquote(self.path.split("?")[0])[1:] or "index.html"
        if name in SERVED and (SITE / name).resolve() == SITE / name:
            self.path = f"/{name}"
            return super().send_head()
        found = name in self.documents
        data = self.documents[name if found else "404.html"]
        self.send_response(200 if found else 404)
        self.send_header("Content-Type", self.guess_type(name if found else "404.html"))
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        return io.BytesIO(data)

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
        case ["build", folder, *origin] if len(origin) < 2:
            build(folder, *origin)
        case ["links"]:
            sys.exit(links())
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
