#!/usr/bin/env python3
"""Tests of scripts/site_docs.py: python3 scripts/test_site_docs.py"""

import copy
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
import site_release  # noqa: E402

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

    def test_the_file_for_windows_has_its_warning(self):
        windows = file("honk.zip", "windows", "x86_64", "command", 3)
        page = site_docs.pages(START, "", self.read(lambda release: release["files"].append(windows)))["download.html"].decode()
        self.assertIn("no person has used it on a PC yet", page)
        self.assertNotIn("no file for Windows", page)

    def test_the_image_is_there_only_when_it_is_public(self):
        for public in (True, False):
            page = site_docs.pages(START, "", self.read(lambda r, public=public: r.update(docker=public)))["download.html"]
            self.assertEqual(b"docker run" in page, public)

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


if __name__ == "__main__":
    unittest.main()
