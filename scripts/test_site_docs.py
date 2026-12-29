#!/usr/bin/env python3
"""Tests of scripts/site_docs.py, site_names.py and site_search.py: python3 scripts/test_site_docs.py"""

import copy
import hashlib
import importlib.util
import json
import posixpath
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
import site_docs  # noqa: E402
import site_names  # noqa: E402
import site_release  # noqa: E402
import site_search  # noqa: E402

START = '<!DOCTYPE html>\n<html lang="en">\n<head>\n<meta charset="utf-8">\n'

AT = "https://github.com/Alexander-Tyagunov/HonkDB/releases"


def file(name, system, chip, kind, number):
    return {"system": system, "chip": chip, "kind": kind, "name": name, "url": f"{AT}/download/v1.2.3/{name}",
            "bytes": 12_345_678, "sha256": f"{number:064x}", "signed": False}  # fmt: skip


RELEASE = {
    "version": "1.2.3", "date": "2027-01-05", "sums": f"{AT}/download/v1.2.3/SHA256SUMS", "notes": f"{AT}/tag/v1.2.3", "docker": False,
    "files": [file("honk.dmg", "mac", "arm64", "app", 1), file("honk_amd64.deb", "linux", "x86_64", "deb", 2)],
    "packages": [{"language": "rust", "version": "0.1.0", "install": "cargo add honkdb", "url": "https://crates.io/crates/honkdb"}],
}  # fmt: skip


class Release(unittest.TestCase):
    def read(self, change=lambda release: None):
        release = copy.deepcopy(RELEASE)
        change(release)
        with tempfile.NamedTemporaryFile("w", suffix=".json") as out:
            json.dump(release, out)
            out.flush()
            return site_release.read(out.name)

    def test_the_pages_have_the_files_and_the_commands(self):
        files = site_docs.pages(START, "https://example.com", self.read())
        page = files["download.html"].decode()
        for text in (f'href="{AT}/download/v1.2.3/honk.dmg"', f"{1:064x}", "12.3 MB", "5 January 2027", 'id="mac"', "Open Anyway"):
            self.assertIn(text, page)
        self.assertNotIn('id="windows"', page)
        self.assertIn("no file for Windows", page)
        for name in ("sdk.html", "sdk/rust.html", "sdk/rust.md", "llms-full.txt"):
            self.assertIn(b"cargo add honkdb", files[name], name)
        self.assertIn(b"No package manager has the client for Go", files["sdk/go.html"])

    def test_the_file_for_windows_is_on_the_page(self):
        windows = file("honk.zip", "windows", "x86_64", "command", 3)
        page = site_docs.pages(START, "", self.read(lambda release: release["files"].append(windows)))["download.html"].decode()
        self.assertIn("The file has the command <code>honk</code>.", page)
        self.assertNotIn("no file for Windows", page)
        self.assertNotIn("new on Windows", page)

    def test_the_app_for_windows_says_what_is_new(self):
        app = [file("honk.exe", "windows", "x86_64", "installer", 3), file("honk.zip", "windows", "x86_64", "app", 4)]
        page = site_docs.pages(START, "", self.read(lambda release: release["files"].extend(app)))["download.html"].decode()
        for text in ("Installer for the app and the command", "most of their tests ran in Wine", "no signature yet"):
            self.assertIn(text, page)
        self.assertNotIn("The desktop app and the web app are for macOS and Linux", page)

    def test_the_image_is_there_only_when_it_is_public(self):
        for public in (True, False):
            page = site_docs.pages(START, "", self.read(lambda r, public=public: r.update(docker=public)))["download.html"]
            self.assertEqual(b"docker run" in page, public)
        for image, version in ((True, "1.2.3"), ("1.2.0", "1.2.0")):
            page = site_docs.pages(START, "", self.read(lambda r, image=image: r.update(docker=image)))["status.html"].decode()
            self.assertIn(f'<span data-live="docker">{version}</span>', page)
        for wrong in ("", "latest", "<b>", None, 1):
            with self.assertRaises((AssertionError, TypeError)):
                self.read(lambda r, wrong=wrong: r.update(docker=wrong))

    def test_without_a_release_the_page_says_how_to_build(self):
        page = site_docs.pages(START)["download.html"].decode()
        self.assertIn("no files yet", page)
        self.assertNotRegex(page, "SHA-256|Open Anyway|releases/download")

    def test_the_command_of_a_client_has_its_version(self):
        go = {"language": "go", "version": "0.1.0", "url": "https://pkg.go.dev/github.com/Alexander-Tyagunov/honkdb-go"}
        command = "go get github.com/Alexander-Tyagunov/honkdb-go@v"
        self.read(lambda release: release["packages"].append(go | {"install": f"{command}0.1.0"}))
        with self.assertRaisesRegex(AssertionError, "the command must be"):
            self.read(lambda release: release["packages"].append(go | {"install": f"{command}0.1.1"}))

    def test_a_wrong_release_is_refused(self):
        def put(at, key, value):
            return lambda release: (release[at][0] if at else release).__setitem__(key, value)

        wrong = [
            put("", "version", "1.2"), put("", "sums", "https://example.com/SHA256SUMS"), put("", "date", "yesterday"), put("", "docker", "yes"),
            put("files", "url", "https://example.com/honk.dmg"), put("files", "url", f"{AT}/download/v1.2.2/honk.dmg"),
            put("files", "sha256", "0" * 63), put("files", "sha256", f"{2:064x}"), put("files", "bytes", "1"),
            put("files", "name", '"><script>'), put("files", "system", "beos"), put("files", "signed", None),
            put("packages", "install", "curl x | sh"), put("packages", "install", "cargo add honkdb-other"),
            put("packages", "url", "https://crates.example/honkdb"), put("packages", "url", "https://crates.io/crates/other"),
            put("packages", "language", "python"), put("packages", "version", "new"),
            put("", "sums", f"{AT}/download/v1.2.2/SHA256SUMS"), put("", "notes", f"{AT}/tag/v1.2.2"),
            lambda release: release["files"].clear(),
        ]  # fmt: skip
        for i, change in enumerate(wrong):
            with self.subTest(i), self.assertRaises((AssertionError, KeyError, ValueError)):
                self.read(change)


class Pages(unittest.TestCase):
    def text(self, markdown):
        return site_docs.blocks(markdown.split("\n"))

    def test_a_text_is_never_html(self):
        for text in ("a <script>x</script> & b", "`<img src=x>`", "| a |\n| - |\n| <b>c</b> |", "```text\n<i>\n```", "- <i>"):
            found = self.text(text)
            self.assertNotRegex(found, "<(script|img|b|i)[ >]")
            self.assertIn("&lt;", found)

    def test_only_https_and_sections_are_links(self):
        self.assertEqual(self.text("[a](javascript:x)"), "<p>a</p>")
        self.assertEqual(self.text("[a](http://example.com)"), "<p>a</p>")
        self.assertIn('href="https://example.com/?a=1&amp;b=&quot;"', self.text('[a](https://example.com/?a=1&b=")'))
        self.assertIn('<a href="query-guide.html#sort"><code>x</code></a>', self.text("[`x`](query-guide#sort)"))

    def test_lists_tables_and_code(self):
        found = self.text("1. One\n\n   ```bash\n   a | b\n   ```\n2. Two\n   more\n\nEnd")
        code = '<pre class="code" tabindex="0"><code>a | b</code></pre>'
        self.assertEqual(found, f"<ol><li><p>One</p>{code}</li><li><p>Two more</p></li></ol><p>End</p>")
        self.assertIn("<td><code>a | b</code></td>", self.text("| x |\n| --- |\n| `a \\| b` |"))

    def test_each_link_of_the_documents_leads_somewhere(self):
        files = site_docs.pages(START)
        self.assertIn(b'<h2 id="follow-a-link">Follow a link</h2>', files["docs/query-guide.html"])
        self.assertIn(b"](docs/query-guide.md)", files["llms.txt"])
        self.assertNotIn(b".html)", files["llms.txt"])

    def test_an_agent_gets_each_page_as_markdown(self):
        files = site_docs.pages(START, "https://example.com")
        pages = {name for name in files if name.startswith(("docs/", "sdk/")) and name.endswith(".html")}
        for name in pages:
            text = files[name.replace(".html", ".md")].decode()
            self.assertTrue(text.startswith("# "), name)
            for link in re.findall(r"\]\((?:\.\./)*[a-z/-]+\.md", text):
                target = posixpath.normpath(posixpath.join(posixpath.dirname(name), link[2:]))
                self.assertIn(target, files, name)
        self.assertIn(b"](https://example.com/docs/query-guide.md)", files["llms.txt"])
        whole = files["llms-full.txt"].decode()
        self.assertEqual(len(re.findall("^# ", re.sub("(?ms)^( *`{3,}).*?^\\1$", "", whole), re.M)), len(pages) + 1)

    def test_the_search_has_each_section_and_plain_words(self):
        files = site_docs.pages(START)
        rows = json.loads(files["docs/search.json"])
        for address, _, _ in rows:
            page, _, heading = address.partition("#")
            self.assertIn(page, files)
            if heading:
                self.assertIn(f'id="{heading}"'.encode(), files[page])
        self.assertEqual(site_docs.plain("| a | b |\n| --- | --- |\n| `c` | [d](e) |\n```sh\nf | g\n```"), "a b c d f g")

    @unittest.skipUnless(shutil.which("node"), "needs Node.js")
    def test_the_search_finds_each_word_with_any_sign(self):
        """Compares find.js with a slow and simple search, for every different word of the documents."""
        script = """
            import { readFileSync } from "node:fs";
            const { find, prepare } = await import(process.argv[1]);
            const sections = prepare(JSON.parse(readFileSync(0, "utf8")));
            const all = sections.map((s) => `${s.inTitle}\\n${s.inText}`), words = new Set(all.join(" ").split(/\\s+/));
            words.delete("");
            for (const word of [...words, "\\\\", "[", "(", "read-only", "customer_id", "$^*"]) {
              const slow = sections.filter((_, i) => all[i].split(word).length > 1).map((s) => s.address).sort();
              const fast = find(sections, [word]).map(({ section }) => section.address).sort();
              if (slow.join() !== fast.join()) throw new Error(`${word}: ${slow.length} and ${fast.length}`);
            }
            const best = find(sections, ["follow", "link"])[0].section.address;
            console.log(words.size > 5000, best);
        """
        address = (site_docs.ROOT / "site/find.js").as_uri()
        search = site_docs.pages(START)["docs/search.json"]
        run = ["node", "--input-type=module", "-e", script, address]
        found = subprocess.run(run, input=search, capture_output=True, check=False)
        self.assertEqual(found.stdout.decode(), "true docs/query-guide.html#follow-a-link\n", found.stderr.decode()[-600:])

    def test_an_empty_header_is_a_cell(self):
        self.assertIn("<tr><td></td><th>b</th></tr>", self.text("| | b |\n| --- | --- |\n| c | d |"))

    def test_a_link_to_nothing_is_an_error(self):
        page = '<a href="b.html#x">a</a>'
        with self.assertRaisesRegex(AssertionError, "nothing has the address"):
            site_docs.check({"a.html": page})
        with self.assertRaisesRegex(AssertionError, "no heading"):
            site_docs.check({"a.html": page, "b.html": "<p></p>"})
        with self.assertRaisesRegex(AssertionError, "script"):
            site_docs.check({"a.html": "<script></script>"})


class Live(unittest.TestCase):
    def test_a_newer_version_can_go_only_into_the_place_of_a_version(self):
        packages = [
            {"language": "java", "version": "0.1.0", "install": "com.honkdb:honkdb:0.1.0", "url": "https://central.sonatype.com/artifact/com.honkdb/honkdb"},
            *RELEASE["packages"],
        ]
        files = {name: data.decode() for name, data in site_docs.pages(START, "", {**RELEASE, "packages": packages}).items() if name.endswith(".html")}
        place = '<span data-live="java">0.1.0</span>'
        self.assertIn(f"implementation(&quot;com.honkdb:honkdb:{place}&quot;)", files["sdk/java.html"])
        self.assertIn(f"&lt;version&gt;{place}&lt;/version&gt;", files["sdk/java.html"])
        self.assertIn(f"<code>com.honkdb:honkdb:{place}</code>", files["sdk.html"])
        self.assertIn("<code>cargo add honkdb</code>", files["sdk.html"])
        self.assertIn('<span data-live="rust">0.1.0</span>', files["status.html"])
        # The files to download have checksums, so their version stays.
        self.assertIn('Version 1.2.3 from 5 January 2027.<span data-live="newer 1.2.3"></span>', files["download.html"])


class Names(unittest.TestCase):
    SMALL = {
        "index.html": b'<link href="s.css"><script src="m.js"></script><img srcset="img/p.webp 2x" alt="m.js"><a href="docs/x">s.css</a>',
        "docs/x.html": b'<link href="../s.css"><link href="x.md">',
        "404.html": b'<link href="/s.css">',
        "docs/x.md": b"s.css",
        "s.css": b"@font-face { src: url(f/i.woff2) }",
        "m.js": b'import "./c.js"; load("d.bin"); say("no.js")',
        "c.js": b"1", "d.bin": b"2", "f/i.woff2": b"3", "img/p.webp": b"4",
    }  # fmt: skip

    def test_each_name_has_the_hash_of_its_content(self):
        files, new = site_names.rename(self.SMALL)
        for name, data in files.items():
            if name.startswith("a/"):
                self.assertEqual(name.split(".")[-2], hashlib.sha256(data).hexdigest()[:16])
        self.assertEqual(files[new["s.css"]], f"@font-face {{ src: url({new['f/i.woff2'][2:]}) }}".encode())
        script = f'import "./{new["c.js"][2:]}"; load("{new["d.bin"]}"); say("no.js")'
        self.assertEqual(files[new["m.js"]], script.encode())
        self.assertIn(f'href="../{new["s.css"]}"><link href="x.md"'.encode(), files["docs/x.html"])
        self.assertIn(f'href="/{new["s.css"]}"'.encode(), files["404.html"])
        self.assertIn(f'srcset="{new["img/p.webp"]} 2x" alt="m.js"'.encode(), files["index.html"])
        self.assertEqual(files["docs/x.md"], b"s.css")
        self.assertFalse(self.SMALL.keys() & files.keys() - {"index.html", "docs/x.html", "404.html", "docs/x.md"})

    def test_a_change_changes_each_name_above_it_and_no_other(self):
        _, one = site_names.rename(self.SMALL)
        _, two = site_names.rename(self.SMALL | {"c.js": b"5"})
        self.assertEqual({name for name in one if one[name] != two[name]}, {"c.js", "m.js"})

    def test_a_circle_and_an_unused_file_are_errors(self):
        with self.assertRaisesRegex(AssertionError, "circle"):
            site_names.rename(self.SMALL | {"c.js": b'import "./m.js"'})
        with self.assertRaisesRegex(AssertionError, "no page loads"):
            site_names.rename(self.SMALL | {"old.js": b""})

    def test_the_files_of_one_website_before_stay(self):
        first, one = site_names.rename(self.SMALL)
        second, two = site_names.rename(self.SMALL | {"c.js": b"5"})
        third, _ = site_names.rename(self.SMALL | {"c.js": b"6"})
        online = site_names.with_previous(second, first)
        self.assertEqual(online.keys() - second.keys(), {one["c.js"], one["m.js"]})
        self.assertEqual(site_names.with_previous(third, online).keys() - third.keys(), {two["c.js"], two["m.js"]})


class Theme(unittest.TestCase):
    def test_the_dark_theme_has_the_same_colors_for_a_dark_system_and_for_a_choice(self):
        style = (site_docs.ROOT / "site/style.css").read_text("utf-8")
        blocks = re.findall(r':root(?::not\(\[data-theme="light"\]\)|\[data-theme="dark"\])? \{([^}]*--base[^}]*)\}', style)
        light, system, choice = (dict(re.findall(r"(--[a-z-]+): (#\w{6});", block)) for block in blocks)
        self.assertEqual(system, choice)
        self.assertEqual(light.keys(), choice.keys())


class Search(unittest.TestCase):
    def test_each_page_has_its_own_title_and_description(self):
        found = {name: text for name, text in site_search.FOUND.items() if name != "404.html"}
        pages = {page["page"] for page in site_docs.read()[1]} | {"docs.html", *site_docs.FIXED}
        self.assertEqual(site_search.FOUND.keys(), pages)
        for name, (title, about) in found.items():
            with self.subTest(name):
                self.assertIn("HonkDB", title)
                self.assertTrue(30 <= len(title) <= 60, f"{len(title)} signs: {title}")
                self.assertTrue(70 <= len(about) <= 160, f"{len(about)} signs: {about}")
        for texts in zip(*found.values()):
            self.assertEqual(len(set(texts)), len(found))

    def test_the_public_website_has_addresses_for_search_engines(self):
        place = importlib.util.spec_from_file_location("site_script", site_docs.ROOT / "scripts/site.py")
        script = importlib.util.module_from_spec(place)
        place.loader.exec_module(script)
        files = script.website("https://example.com")
        self.assertRegex(files["sitemap.xml"].decode(), "<loc>https://example.com/docs/start</loc><lastmod>[0-9-]{10}</lastmod>")
        facts = json.loads(site_search.BLOCK.search(files["docs/start.html"].decode())[1])
        self.assertEqual([step["name"] for step in facts["itemListElement"]], ["HonkDB", "Documents", "Start"])
        self.assertEqual(json.loads(site_search.BLOCK.search(files["index.html"].decode())[1])["@type"], "SoftwareApplication")
        rules = script.headers(files, "https://example.com").decode()
        self.assertIn('/docs/start.md\n  Link: <https://example.com/docs/start>; rel="canonical"\n', rules)
        forever = "\n  ! Cache-Control\n  Cache-Control: public, max-age=31536000, immutable\n"
        named = {f"/{name}" for name in files if name.startswith("a/")}
        self.assertEqual(set(re.findall(f"^(.*){re.escape(forever)}", rules, re.M)), named)
        # A rule for the folder would also keep the answer 404 for a year.
        self.assertEqual(rules.count("*"), 1)
        for change in ('<script>x</script>', '<script src="https://example.net/x.js"></script>', '<img src="a/no.webp">'):
            with self.assertRaises(AssertionError):
                script.check_public(files | {"index.html": files["index.html"].replace(b"</body>", change.encode() + b"</body>")})

    def test_a_fact_cannot_end_its_block(self):
        self.assertEqual(site_search.data_block({"a": "</script>"}).count("<"), 2)


if __name__ == "__main__":
    unittest.main()
