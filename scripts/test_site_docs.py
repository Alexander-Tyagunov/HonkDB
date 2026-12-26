#!/usr/bin/env python3
"""Tests of scripts/site_docs.py: python3 scripts/test_site_docs.py"""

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
        self.assertIn(b"](docs/query-guide.html)", files["llms.txt"])
        self.assertNotIn(b".md)", files["llms.txt"])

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
