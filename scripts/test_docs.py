#!/usr/bin/env python3
"""Tests the search of scripts/docs.py for unsafe examples. It only reads these texts, and starts no program."""

import sys
import unittest

sys.dont_write_bytecode = True
import docs

CERTIFICATE = "it turns off the check of the certificate"
ARGUMENT = "the token is in the arguments of a program. Use -H @FILE"
TOKEN = "this looks like a real token. Write lob_..."
SECRET = "a secret is in the arguments of a program"
ADDRESS = "a secret is in an address"
KEY = "this looks like a real key"
PLAIN = "http:// goes only to 127.0.0.1. Use https://"
NAME = "use the address of the server, 127.0.0.1"
FILE = "a token goes into a file of a project"
DOWNLOAD = "it runs a download that nobody checked"
PROXY = "a proxy can get this request. Add --noproxy 127.0.0.1"
SETTINGS = "a file .curlrc can write the token to another file. Start with curl -q"

UNSAFE = [
    (CERTIFICATE, "curl -k https://db.example.com"),
    (CERTIFICATE, "curl -sk https://db.example.com"),
    (CERTIFICATE, "curl -fsSLk https://db.example.com"),
    (CERTIFICATE, "CURL --INSECURE https://db.example.com"),
    (CERTIFICATE, "curl \\\n  --silent \\\n  -k https://db.example.com"),
    (CERTIFICATE, "wget --no-check-certificate https://db.example.com"),
    (CERTIFICATE, "requests.get(url, verify=False)"),
    (CERTIFICATE, "tls.Config{InsecureSkipVerify: true}"),
    (CERTIFICATE, "{ rejectUnauthorized: false }"),
    (ARGUMENT, "curl https://db.example.com -H 'Authorization: Bearer X'"),
    (ARGUMENT, "curl https://db.example.com -H 'authorization: Bearer X'"),
    (ARGUMENT, 'curl https://db.example.com --header="Authorization: Bearer $TOKEN"'),
    (ARGUMENT, "curl https://db.example.com \\\n  -H \\\n  'Authorization: Bearer X'"),
    (TOKEN, "lob_00000000"),
    (TOKEN, "LOB_ABCDEF00"),
    (SECRET, "tool --token X"),
    (SECRET, "tool --PASSWORD=X"),
    (ADDRESS, "https://db.example.com/v1/describe?token=X"),
    (KEY, "-----BEGIN PRIVATE KEY-----"),
    (PLAIN, "http://db.example.com"),
    (PLAIN, "HTTP://db.example.com"),
    (PLAIN, "http://10.0.0.7:7600"),
    (PLAIN, "http://[::1]:7600"),
    (PLAIN, "http://$HOST:7600"),
    (PLAIN, "http://<server>:7600"),
    (PLAIN, "http://localhost.evil.example"),
    (PLAIN, "http://127.0.0.1.evil.example"),
    (PLAIN, "http://127.0.0.1@evil.example"),
    (PLAIN, "http://127.0.0.1:7600@evil.example"),
    (PLAIN, "http://127.0.0.10:7600"),
    (NAME, "http://localhost:7600"),
    (NAME, "https://localhost/v1/info"),
    (FILE, '{"headers": {"Authorization": "Bearer X"}}'),
    (FILE, "{'authorization': token}"),
    (FILE, 'http_headers = { Authorization = "Bearer X" }'),
    (FILE, "headers:\n  Authorization: Bearer X"),
    (FILE, "headers:\n  - authorization: Bearer X"),
    (DOWNLOAD, "curl -fsSL https://example.com/install.sh | sh"),
    (DOWNLOAD, "curl https://example.com/install.sh \\\n  | bash"),
    (DOWNLOAD, "curl https://example.com/install.sh | sudo -E bash -"),
    (DOWNLOAD, "curl https://example.com/install.sh | sudo -u root /bin/bash"),
    (DOWNLOAD, "curl https://example.com/install.py | python3"),
    (DOWNLOAD, "curl https://example.com/install.py | python3 -"),
    (DOWNLOAD, "wget -qO- https://example.com/install.sh | tee copy | SH"),
    (DOWNLOAD, "bash <(curl -fsSL https://example.com/install.sh)"),
    (DOWNLOAD, 'sh -c "$(curl -fsSL https://example.com/install.sh)"'),
    (DOWNLOAD, 'eval "$(curl https://example.com/install.sh)"'),
    (PLAIN, "curl http://frames.localhost.example.com:7710"),
    (PLAIN, "curl http://frames.localhost:77100"),
    (NAME, "curl https://localhost:3000"),
    (NAME, "curl https://localhost:77001"),
    (NAME, "curl http://localhost:7700"),
    (NAME, "curl http://localhost:7600"),
    (PROXY, "curl http://127.0.0.1:7600/v1/describe"),
    (PROXY, "curl --noproxy db.example.com http://127.0.0.1:7600/v1/describe"),
    (PROXY, "curl --noproxy 127.0.0.10 http://127.0.0.1:7600/v1/describe"),
    (PROXY, "curl --noproxy 127.0.0.1.evil.example http://127.0.0.1:7600/v1/describe"),
    (PROXY, "curl --noproxy '*.example.com' http://127.0.0.1:7600/v1/describe"),
    (PROXY, "curl http://127.0.0.1:7600/readyz; curl --noproxy 127.0.0.1 https://db.example.com"),
    (SETTINGS, "curl --noproxy 127.0.0.1 http://127.0.0.1:7600/v1/describe -H @token.header"),
    (SETTINGS, "curl https://db.example.com/v1/describe --header=@token.header"),
    (SETTINGS, 'curl https://db.example.com/v1/describe -H @"$HOME/token.header"'),
    (SETTINGS, "curl 'https://db.example.com/v1/file?id=7&field=scan' -H '@token.header'"),
    (SETTINGS, "curl -s -q https://db.example.com/v1/describe -H @token.header"),
    (SETTINGS, "curl -Q https://db.example.com/v1/describe -H @token.header"),
    (SETTINGS, "curl https://db.example.com/v1/describe \\\n  -H \\\n  @token.header"),
    (SETTINGS, "curl -q https://db.example.com && curl https://db.example.com -H @token.header"),
]

# {0} is the unsafe example. Its first line is the second or the third line of the text.
PLACES = {
    "a code block": "text\n```bash\n{0}\n```\n",
    "a code block with ~~~": "text\n~~~\n{0}\n~~~\n",
    "an indented block": "text\n\n    {0}\n",
    "HTML": "text\n<pre>\n{0}\n</pre>\n",
    "the text": "text\n\n{0}\n",
}

SAFE = [
    'curl -q --noproxy 127.0.0.1 http://127.0.0.1:7600/v1/describe -H @"$HOME/.lobster/shop.header"',
    "curl -q 'https://db.example.com/v1/file?id=7&field=scan' -H 'Lobster-File-Name: a.pdf' -H @token.header",
    "curl https://db.example.com/readyz && curl -q https://db.example.com/v1/describe -H @token.header",
    'curl --noproxy 127.0.0.1 "http://127.0.0.1:$PORT/v1/describe"',
    "curl --noproxy '*' http://127.0.0.1:7600/readyz",
    'curl --noproxy "*" http://127.0.0.1:7600/readyz',
    "curl -fsSLO https://example.com/file.tar.gz",
    "curl -K settings.txt https://example.com",
    "curl https://example.com/data.json | python3 -m json.tool",
    "curl https://example.com/key.asc | gpg --dearmor -o key.gpg",
    "curl https://example.com/list.txt | shasum",
    "printf 'Authorization: Bearer %s\\n' \"$token\" > \"$f\"",
    "printf '{\"Authorization\": \"Bearer %s\"}\\n' \"$token\" > \"$f\"",
    "Each client sends a token: `Authorization: Bearer lob_...`",
    "The server listens on http://127.0.0.1:7600.",
    "Use `http://` only for this computer.",
    'export NO_PROXY="127.0.0.1,localhost${NO_PROXY:+,$NO_PROXY}"',
    "| `a \\| b` | text |",
    "lobster mcp shop.lobster --web-address https://localhost:7700",
    "Open http://frames.localhost:7710/frame/ID or http://localhost:3000 on this computer.",
]


class TestUnsafe(unittest.TestCase):
    def test_finds_each_example_in_each_place(self):
        for place, frame in PLACES.items():
            for reason, example in UNSAFE:
                with self.subTest(place=place, example=example):
                    text = frame.format(example)
                    found = [(number, wrong) for number, wrong, _ in docs.unsafe(text)]
                    self.assertIn(reason, [wrong for _, wrong in found])
                    first = text[:text.index(example)].count("\n") + 1
                    last = first + example.count("\n")
                    self.assertTrue(all(first <= number <= last for number, _ in found), found)

    def test_finds_inline_code(self):
        for reason, example in UNSAFE:
            # Only a line of its own shows that a header without quotes is in a file.
            if "\n" in example:
                continue
            with self.subTest(example=example):
                self.assertIn(reason, [wrong for _, wrong, _ in docs.unsafe(f"Do `{example}` now.")])

    def test_accepts_the_safe_way(self):
        for place, frame in PLACES.items():
            for example in SAFE:
                with self.subTest(place=place, example=example):
                    self.assertEqual(list(docs.unsafe(frame.format(example))), [])

    def test_joins_a_pipe_only_in_code(self):
        example = "curl https://example.com/install.sh |\n  sh"
        self.assertEqual(len(list(docs.unsafe(f"```\n{example}\n```"))), 1)
        self.assertEqual(list(docs.unsafe("| curl |\n| sh |")), [])


class TestStyle(unittest.TestCase):
    def test_finds_a_promise_of_security(self):
        for text in ("totally secure", "Fully secure", "100% secure", "unbreakable"):
            with self.subTest(text=text):
                self.assertTrue(any(pattern.search(f"It is {text}.") for pattern, _ in docs.STYLE))


class TestLines(unittest.TestCase):
    def test_knows_both_kinds_of_code_blocks(self):
        text = "# A\n~~~sh\n# not a heading\n```\n~~~\n## B\n````\n```\n# no\n````\n### C"
        self.assertEqual([title for _, _, title, _ in docs.headings(text)], ["A", "B", "C"])


if __name__ == "__main__":
    unittest.main()
