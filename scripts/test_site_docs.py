#!/usr/bin/env python3
"""Tests of scripts/site_docs.py: python3 scripts/test_site_docs.py"""

import json
import re
import shutil
import subprocess
import sys
import unittest

sys.dont_write_bytecode = True
import site_docs  # noqa: E402

START = '<!DOCTYPE html>\n<html lang="en">\n<head>\n<meta charset="utf-8">\n'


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
        pages = {name for name in files if name.startswith("docs/") and name.endswith(".html")} - {"docs/index.html"}
        for name in pages:
            text = files[name.replace(".html", ".md")].decode()
            self.assertTrue(text.startswith("# "), name)
            for link in re.findall(r"\]\(([a-z-]+\.md)", text):
                self.assertIn(f"docs/{link}", files, name)
        self.assertIn(b"](https://example.com/docs/query-guide.md)", files["llms.txt"])
        whole = files["llms-full.txt"].decode()
        self.assertEqual(len(re.findall("^# ", re.sub("(?ms)^( *`{3,}).*?^\\1$", "", whole), re.M)), len(pages) + 1)

    def test_no_page_leads_to_a_private_repository(self):
        for name, data in site_docs.pages(START).items():
            if name.endswith((".html", ".md")):
                self.assertNotRegex(data.decode(), f'(href="|\\]\\(){site_docs.PRIVATE}', name)

    def test_the_search_has_each_section_and_plain_words(self):
        files = site_docs.pages(START)
        rows = json.loads(files["docs/search.json"])
        for address, _, _ in rows:
            page, _, heading = address.partition("#")
            self.assertIn(f"docs/{page}", files)
            if heading:
                self.assertIn(f'id="{heading}"'.encode(), files[f"docs/{page}"])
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
        self.assertEqual(found.stdout.decode(), "true query-guide.html#follow-a-link\n", found.stderr.decode()[-600:])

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
