"""Gives each file that a page loads a name with a part of its SHA-256, so a browser can keep it for a year without a
question to the host. `scripts/site.py` uses this file for the public website, and only there.

A name stands for one content: when the content changes, the name changes, and the pages have the new name. So an old
copy is never wrong, only unused. This needs two things, and `rename` checks both.

- A file is named after the names inside it are new. The files with their references are a graph without a circle, so
  the depth first walk ends and visits each file one time: the cost is linear in the files and their references.
- Two different files of one website never get the same name. 16 hexadecimal digits are 64 bits, so for n files the
  chance is at most n(n - 1) / 2^65. For 10,000 files, that is less than 3 in 10^12, and then the build stops.
"""

import hashlib
import posixpath
import re

FOLDER = "a"
DIGITS = 16
ENDINGS = {".bin", ".css", ".js", ".json", ".png", ".svg", ".webp", ".woff2"}
# Other programs know these addresses, so they stay.
STAY = {"docs/docs.json"}
NAMED = re.compile(rf"{FOLDER}/[a-z0-9-]+\.[0-9a-f]{{{DIGITS}}}\.[a-z0-9]+")
HTML = re.compile(r'\b((?:src|href|srcset)=")([^"]*)(")')
CSS = re.compile(r"(\burl\()([^)]*)(\))")
# A name between quotes in a script, such as "./copy.js" or "goose.bin".
JS = re.compile(r'(")((?:\./)?[a-z0-9/-]+\.[a-z0-9]+)(")')
SEARCH_HOME = 'new URL(".", import.meta.url)'


def is_loaded(name):
    return posixpath.splitext(name)[1] in ENDINGS and name not in STAY


def rename(files):
    """The same website with the new names. Only what the pages, styles and scripts name changes."""
    new, open_, found = {}, [], {}

    def name_of(name):
        """The new name of a loaded file."""
        if name not in new:
            assert name not in open_, f"these files name each other in a circle: {[*open_, name]}"
            open_.append(name)
            data = with_names(name)
            open_.pop()
            stem, ending = posixpath.splitext(posixpath.basename(name))
            new[name] = f"{FOLDER}/{stem}.{hashlib.sha256(data).hexdigest()[:DIGITS]}{ending}"
            assert NAMED.fullmatch(new[name]), f"{name} needs a simple name"
            assert found.get(new[name], data) == data, f"two files have the name {new[name]}"
            found[new[name]] = data
        return new[name]

    def with_names(name):
        ending = posixpath.splitext(name)[1]
        if ending not in {".html", ".css", ".js"}:
            return files[name]
        folder = posixpath.dirname(name)

        def address(text):
            """The address for the reader of this file, and the text as it is when it names no loaded file."""
            if ":" in text or not text:
                return text
            if text.startswith("/"):
                target, before = text[1:], "/"
            else:
                # The scripts name a file from the first page, or from their own folder with a dot before it.
                target, before = posixpath.normpath(posixpath.join(folder, text)), None
            if target not in files or not is_loaded(target):
                return text
            if before:
                return before + name_of(target)
            if ending == ".js" and not text.startswith("./"):
                return name_of(target)
            if ending == ".html":
                return posixpath.relpath(name_of(target), folder or ".")
            # Styles and scripts are in the same folder as what they load.
            way = posixpath.basename(name_of(target))
            return f"./{way}" if ending == ".js" else way

        def attribute(match):
            if not match[1].startswith("srcset"):
                return match[1] + address(match[2]) + match[3]
            parts = [part.split() for part in match[2].split(",")]
            return match[1] + ", ".join(" ".join([address(part[0]), *part[1:]]) for part in parts) + match[3]

        text = files[name].decode()
        if ending == ".html":
            return HTML.sub(attribute, text).encode()
        text = (CSS if ending == ".css" else JS).sub(lambda m: m[1] + address(m[2]) + m[3], text)
        if name == "docs.js":
            # This script finds the first page from its own address, and it is now one folder deeper.
            assert text.count(SEARCH_HOME) == 1, "docs.js finds the first page in another way"
            text = text.replace(SEARCH_HOME, 'new URL("..", import.meta.url)')
        return text.encode()

    for name in sorted(files):
        if name.endswith(".html"):
            found[name] = with_names(name)
    kept = {name: files[name] for name in files if name not in new and not name.endswith(".html")}
    unused = sorted(name for name in kept if is_loaded(name))
    assert not unused, f"no page loads {unused}"
    return found | kept, new


def loaded(files):
    """The files that the pages of a built website load, also through styles and scripts."""
    names = {name for name in files if is_loaded(name)}
    short = {}
    for name in names:
        short.setdefault(posixpath.basename(name), set()).add(name)
    word = re.compile(rb"[A-Za-z0-9.-]+")
    found, todo = set(), [name for name in files if name.endswith(".html")]
    while todo:
        name = todo.pop()
        if posixpath.splitext(name)[1] not in {".html", ".css", ".js"}:
            continue
        for part in word.findall(files[name]):
            for other in short.get(part.decode(), set()) - found:
                found.add(other)
                todo.append(other)
    return found


def with_previous(files, previous):
    """Adds what the pages of the website before this one load, and nothing older. A visitor who has an old page open,
    or gets one during the upload, can still load the rest of it. Pages load only files with a hash in the name, so a file
    with a plain name never stays because a comment has its name."""
    return {name: previous[name] for name in loaded(previous) - files.keys() if name.startswith("a/")} | files
