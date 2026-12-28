#!/usr/bin/env python3
"""Makes the files of one release for the tests that open them with each later version.

    scripts/old_files.py HONK FOLDER

HONK is the program of the release, from its public files and not from a new build. FOLDER gets these files,
which nobody changes later, see crates/honk-cli/tests/old_releases.rs:

    release-VERSION.honk            a database with each required feature of the format
    release-VERSION-encrypted.honk  the same one with the password in PASSWORD
    release-VERSION.honk.users      two apps of the server
    release-VERSION.token           the token of one of them. It opens only these files, so it is no secret
"""

import base64
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request

PASSWORD = "only for this test"
PICTURE = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg=="
)

SHOP = [
    {"op": "create_collection", "collection": "customers", "fields": [
        {"name": "name", "type": "string", "required": True, "unique": True},
        {"name": "plan", "type": "choice [free, pro]", "default": "free"}]},
    {"op": "create_collection", "collection": "bills", "fields": [
        {"name": "number", "type": "string", "auto": "INV-{0000}"},
        {"name": "customer", "type": "link customers"},
        {"name": "total", "type": "money EUR", "indexed": True},
        {"name": "rate", "type": "float"},
        {"name": "issued", "type": "date"},
        {"name": "due", "type": "date", "default_expression": "issued + 14"},
        {"name": "meeting", "type": "appointment"},
        {"name": "scan", "type": "file"},
        {"name": "month", "type": "int"},
        {"name": "owner", "type": "string"}],
        "checks": [
            {"condition": "total >= 0", "message": "the total is negative"},
            {"condition": "rate > 1.5e-7", "message": "the rate is too small"},
            {"condition": 'owner matches "[a-z]+"', "message": "such as ada"}],
        "computed": [{"name": "with_tax", "expression": "total * 1.19"}],
        "unique_together": [["customer", "month"]]},
    {"op": "create_collection", "collection": "log", "fields": [{"name": "text", "type": "string"}]},
    {"op": "insert", "collection": "customers", "record": {"name": "Chloé Šimić"}},
    {"op": "insert", "collection": "customers", "record": {"name": "Ada", "plan": "pro"}},
]

TYPES = [
    {"op": "set_settings", "name": "space", "settings": [{"name": "gap", "type": "length", "default": "1rem"}]},
    {"op": "set_type", "name": "page", "definition": {
        "document": True,
        "settings": [{"name": "title", "type": "text", "required": True, "max": 70}],
        "slots": [{"name": "main"}],
        "head": {"title": "title", "lang": "en"},
        "template": [{"tag": "main", "children": [{"slot": "main"}]}]}},
    {"op": "set_type", "name": "hero", "definition": {
        "use": ["space"],
        "settings": [
            {"name": "text", "type": "text", "required": True},
            {"name": "body", "type": "rich"},
            {"name": "size", "type": "choice", "choices": ["small", "large"], "default": "large"},
            {"name": "picture", "type": "media"},
            {"name": "next", "type": "document"},
            {"name": "links", "type": "list", "items": [{"name": "url", "type": "url"}]}],
        "template": [{"tag": "section", "style": {"--gap": "gap"}, "children": [
            {"tag": "h1", "children": [{"value": "text"}]},
            {"value": "body"},
            {"tag": "img", "attributes": {"src": {"value": "picture"}}},
            {"each": "links", "children": [
                {"tag": "a", "attributes": {"href": {"value": "item.url"}}, "children": ["More"]}]}]}]}},
    {"op": "insert", "collection": "content_media", "record": {"name": "logo", "alt": "Logo"}},
]


def page(path, title, text):
    hero = {"text": text, "picture": 1, "links": [{"url": "/bread"}],
            "body": [{"type": "p", "text": ["Baked ", {"text": "today", "marks": ["strong"]}]}]}
    return {"op": "add_document", "path": path, "block": {
        "type": "page", "settings": {"title": title}, "slots": {"main": [{"type": "hero", "settings": hero}]}}}


class Release:
    """Runs the program of the release in a folder of its own."""

    def __init__(self, program, folder):
        self.program = program
        self.folder = folder
        self.db = "a.honk"
        self.writes = 0

    def run(self, *args):
        done = subprocess.run([self.program, *args], cwd=self.folder, env={"HOME": str(self.folder)},
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        if done.returncode != 0:
            sys.exit(f"error: honk {' '.join(args)}: {done.stderr}")
        return done.stdout

    def content(self, *changes):
        (self.folder / "changes.json").write_text(json.dumps(changes))
        return json.loads(self.run("content", "write", self.db, "changes.json"))["content"]

    def publish(self, documents, expected, label):
        change = {"op": "publish", "documents": documents, "expected": expected, "label": label}
        (self.folder / "changes.json").write_text(json.dumps([change]))
        dry = json.loads(self.run("content", "write", self.db, "changes.json", "--dry-run"))
        return self.content({**change, "sha256": dry["content"][0]["sha256"]})[0]["version"]

    def write_through_the_server(self, token, requests):
        server = subprocess.Popen([self.program, "serve", self.db, "--listen", "127.0.0.1:0"], cwd=self.folder,
                                  env={"HOME": str(self.folder)}, stderr=subprocess.PIPE, text=True)
        try:
            start = next((line for line in server.stderr if '"start"' in line), None)
            if not start:
                sys.exit("error: the server does not start")
            address = start.split("http://")[1].split('"')[0]
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            for changes in requests:
                self.writes += 1
                # The key gives the file the feature "saved_answers".
                headers = {"Authorization": f"Bearer {token}", "Content-Type": "application/json",
                           "Idempotency-Key": f"only-for-this-test-{self.writes:08}"}
                body = json.dumps({"changes": changes}).encode()
                try:
                    opener.open(urllib.request.Request(f"http://{address}/v1/write", body, headers)).read()
                except urllib.error.HTTPError as error:
                    sys.exit(f"error: {error.read().decode()}")
        finally:
            server.terminate()
            server.wait()
            server.stderr.close()


def fill(old):
    old.run("new", old.db)
    old.run("zone", old.db, "Europe/Berlin")
    old.run("history", old.db, "--keep", "forever", "--yes")
    token = old.run("user", "add", old.db, "website", "--role", "write", "--knowledge", "add", "--no-end").strip()

    bills = [{"op": "insert", "collection": "bills", "record": {
        "customer": n % 2 + 1, "total": f"{n / 4:.2f}", "rate": 0.5, "issued": "2026-12-01", "month": n,
        "meeting": "2027-03-01T09:30[Europe/Paris]", "owner": "ada",
        "scan": {"name": "a.txt", "text": "long text " * (900 if n == 1 else 1)}}} for n in range(1, 151)]
    old.write_through_the_server(token, [SHOP])
    old.run("trigger", old.db, "bills", "note", "on insert do insert log { text: number }")
    old.run("schedule", old.db, "clean", 'every day at 09:00 do delete log where text = "old"')
    old.run("role", old.db, "sales", "read customers; write bills where owner = me()")
    old.run("user", "add", old.db, "ada", "--role", "sales", "--no-end")
    old.write_through_the_server(token, [bills, [
        {"op": "update", "collection": "bills", "id": 7, "record": {"total": "1000"}},
    ]])
    old.run("field", "rename", old.db, "customers", "name", "full_name", "--yes")

    old.run("memory", "create", old.db)
    old.write_through_the_server(token, [[
        {"op": "remember", "topic": "refund rule", "text": "We refund a bill for 14 days.", "about": "bills",
         "pinned": True},
        {"op": "remember", "topic": "first bill", "text": "The scan is long.", "about": "bills", "record": 1},
    ]])

    old.run("content", "create", old.db)
    old.content(*TYPES)
    (old.folder / "a.png").write_bytes(PICTURE)
    old.run("file", "put", old.db, "content_media", "1", "file", "a.png")
    index, first, gone = (done["document"] for done in old.content(
        page("index", "Bakery", "Fresh bread"), page("blog/first", "First", "We are open"),
        page("gone", "Gone", "Only in the first version")))
    version = old.publish([index, first, gone], None, "opening")
    old.content({"op": "delete_document", "document": gone, "seen": 1})
    draft = json.loads(old.run("content", "read", old.db, json.dumps({"ask": "draft", "document": index})))
    hero = next(block["id"] for block in draft["blocks"] if block["type"] == "hero")
    old.content({"op": "set_block", "block": hero, "seen": 1, "settings": {"text": "Fresh bread every day"}})
    old.publish([index, gone], version, "winter")
    # This draft waits for its publish.
    old.content({"op": "set_block", "block": hero, "seen": 2, "settings": {"text": "Not published yet"}})
    old.run("check", old.db)
    return token


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    program = str(pathlib.Path(sys.argv[1]).resolve())
    to = pathlib.Path(sys.argv[2])
    with tempfile.TemporaryDirectory() as folder:
        old = Release(program, pathlib.Path(folder))
        version = old.run("--version").split()[1]
        names = {"a.honk": f"release-{version}.honk", "a.honk.users": f"release-{version}.honk.users",
                 "token": f"release-{version}.token", "secret.honk": f"release-{version}-encrypted.honk"}
        for name in names.values():
            if (to / name).exists():
                sys.exit(f"error: {to / name} exists. The files of a release never change")
        (old.folder / "token").write_text(fill(old))
        shutil.copy(old.folder / "a.honk", old.folder / "secret.honk")
        (old.folder / "password").write_text(PASSWORD)
        (old.folder / "password").chmod(0o600)
        old.run("key", "set", "secret.honk", "--new-password-file", "password")
        for name, new in names.items():
            shutil.copyfile(old.folder / name, to / new)
            print(to / new)


if __name__ == "__main__":
    main()
