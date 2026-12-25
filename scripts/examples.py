"""Runs the examples of the documents that a person marked, and no others.

    python3 scripts/examples.py list    reads the marks and shows them. It starts no program
    python3 scripts/examples.py run     runs the marked examples with target/debug/lobster

scripts/examples.json has one mark for each example: the page and the exact command. A changed example loses its mark.
docs/writing-guide.md has the rules, BLD-09 to BLD-14.

It runs only on macOS, because it needs the sandbox of the system to block the network. It uses only the standard
library of Python 3.9 or later. It builds nothing, and scripts/check-all.sh does not call it.
"""

import contextlib
import json
import os
import re
import resource
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
import docs

ROOT = docs.ROOT
MARKS = ROOT / "scripts" / "examples.json"
BUILT = ROOT / "target" / "debug" / "lobster"
SANDBOX = "/usr/bin/sandbox-exec"

# The only program. An example cannot name another one.
PROGRAM = "lobster"
# The only commands: what stands after the name, and the options with their values. A command that is not here is
# refused, such as serve, mcp, token, purge, restore, upgrade, key and file.
COMMANDS = {
    "demo": (("file",), {}),
    "query": (("file", "text"), {}),
    "export": (("file", "text"), {"--output": "file"}),
    "import": (("file", "file"), {"--into": "name", "--update-by": "name"}),
    "backup": (("file", "file"), {}),
    "history": (("file", "name?", "number?"), {"--limit": "number"}),
    "check": (("file",), {}),
}
VALUES = {
    # A name in the folder of the run: no path, no ~ and nothing that looks like an option.
    "file": re.compile(r"[A-Za-z0-9][A-Za-z0-9_-]*(\.[A-Za-z0-9_-]+)+"),
    "name": re.compile(r"[A-Za-z][A-Za-z0-9_]*"),
    "number": re.compile(r"[0-9]{1,9}"),
    "text": re.compile(r"[^-\x00-\x1f\x7f][^\x00-\x1f\x7f]*"),
}
# A word without quotes, or a text in single quotes, in which a shell changes nothing.
WORD = re.compile(r"([A-Za-z0-9_.-]+)|'([^'\x00-\x1f\x7f]*)'")

SECONDS = 60
MAX_FILE = 1 << 30
MAX_SHOWN = 2000

# The last rule that fits decides. The program gets no network at all, not even loopback. It cannot start another
# program or make a child, so no process can leave the group that the time limit stops.
PROFILE = """
(version 1)
(allow default)
(deny network*)
(deny mach-lookup)
(deny appleevent-send)
(deny process-fork)
(deny process-exec*)
(allow process-exec* (literal (string-append (param "ROOT") "/bin/lobster")))
(deny process-info*)
(allow process-info* (target self))
(deny signal)
(allow signal (target self))
(deny file-write*)
(allow file-write*
  (literal "/dev/null")
  (subpath (string-append (param "ROOT") "/home"))
  (subpath (string-append (param "ROOT") "/tmp"))
  (subpath (string-append (param "ROOT") "/work")))
(deny file-read-data
  (subpath "/Users")
  (subpath "/Volumes")
  (subpath "/private/tmp")
  (subpath "/private/var/folders"))
(allow file-read-data (subpath (param "ROOT")))
"""


class Refused(Exception):
    """A mark or an example that must not run."""


def words(command):
    """The arguments of a command. It refuses each character that means something to a shell."""
    found, at = [], 0
    while at < len(command):
        match = WORD.match(command, at)
        if not match or (match.end() < len(command) and command[match.end()] != " "):
            raise Refused(f"only plain words and texts in single quotes are permitted: {command!r}")
        found.append(match[1] if match[2] is None else match[2])
        at = match.end() + 1
    if command.endswith(" "):
        raise Refused(f"a space at the end: {command!r}")
    return found


def fits(kind, value):
    return VALUES[kind].fullmatch(value) is not None


def arguments(command):
    """The arguments for the program, when the command is permitted."""
    name, *rest = words(command) or [""]
    if name != PROGRAM:
        raise Refused(f"{name!r} is not a permitted program")
    if not rest or rest[0] not in COMMANDS:
        raise Refused(f"this command of {PROGRAM} is not permitted: {command!r}")
    places, options = COMMANDS[rest[0]]
    values, used, given = [], set(), iter(rest[1:])
    for word in given:
        if not word.startswith("-"):
            values.append(word)
            continue
        value = next(given, None)
        if word not in options or word in used or value is None or not fits(options[word], value):
            raise Refused(f"the option {word!r} or its value is not permitted: {command!r}")
        used.add(word)
    needed = [place for place in places if not place.endswith("?")]
    if not len(needed) <= len(values) <= len(places):
        raise Refused(f"the number of values is wrong: {command!r}")
    for place, value in zip(places, values):
        if not fits(place.rstrip("?"), value):
            raise Refused(f"{value!r} is not permitted here: {command!r}")
    return rest


def examples(text):
    """The code blocks of a page for a shell that have one line, in order."""
    block = None
    for _, line, code in docs.lines(text):
        if code == "fence":
            if block is not None and len(block) == 1:
                yield block[0]
            block = None
        elif code == "bash":
            block = (block or []) + [line.strip()]


def plan():
    """The marked examples of each page: {page: [(command, arguments)]}. It checks all of them before one can run."""
    marks = json.loads(MARKS.read_text("utf-8"))
    if not isinstance(marks, list):
        raise Refused(f"{MARKS.name} must be a list")
    known = {path.relative_to(ROOT).as_posix(): path for path in docs.documents()}
    pages, left = {}, {}
    for mark in marks:
        if not isinstance(mark, dict) or set(mark) != {"page", "command"} \
                or not all(isinstance(value, str) for value in mark.values()):
            raise Refused(f"a mark has a page and a command, and nothing else: {mark!r}")
        page, command = mark["page"], mark["command"]
        if page not in known:
            raise Refused(f"{page!r} is not a document")
        if page not in left:
            left[page] = examples(known[page].read_text("utf-8"))
        # The iterator goes on after the last mark, so the marks have the order of the page.
        if command not in left[page]:
            raise Refused(f"{page} does not have this example after the mark before it: {command!r}")
        pages.setdefault(page, []).append((command, arguments(command)))
    return pages


def program():
    """The built program: a file of this user, and not a link or a script."""
    try:
        found = BUILT.lstat()
    except FileNotFoundError:
        raise Refused(f"{BUILT.relative_to(ROOT)} does not exist. Build it first") from None
    if not stat.S_ISREG(found.st_mode) or found.st_uid != os.getuid():
        raise Refused(f"{BUILT.relative_to(ROOT)} must be a file of your own")
    with BUILT.open("rb") as file:
        if file.read(4) != b"\xcf\xfa\xed\xfe":
            raise Refused(f"{BUILT.relative_to(ROOT)} is not a program for this Mac")
    return BUILT


def can_block():
    """Stops when this computer cannot block the network. There is no way to run without it."""
    if sys.platform != "darwin" or not os.access(SANDBOX, os.X_OK):
        raise Refused("this computer has no sandbox-exec, so nothing can block the network. No example ran")
    if os.getuid() == 0:
        raise Refused("do not run examples as root")


@contextlib.contextmanager
def folder(built):
    """A new private folder with the program, an empty home and an empty place to work. It goes away at the end."""
    with tempfile.TemporaryDirectory(prefix="lobster-examples-") as name:
        # The sandbox compares the real path, and /var is a link on macOS.
        root = Path(name).resolve()
        for part in ("bin", "home", "tmp", "work", "out"):
            (root / part).mkdir(mode=0o700)
        shutil.copyfile(built, root / "bin" / PROGRAM)
        (root / "bin" / PROGRAM).chmod(0o500)
        yield root


def limits():
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    resource.setrlimit(resource.RLIMIT_FSIZE, (MAX_FILE, MAX_FILE))


def start(root, given, seconds=SECONDS, more_rules=""):
    """Runs the program one time: (exit code, or None after the time limit, and its output).

    Only the tests use `more_rules`, because their stand-in is a script.
    """
    # Nothing comes from the environment of the runner.
    environment = {"PATH": str(root / "bin"), "HOME": str(root / "home"), "TMPDIR": str(root / "tmp")}
    run = [SANDBOX, "-D", f"ROOT={root}", "-p", PROFILE + more_rules, PROGRAM, *given]
    # A file and not a pipe: a process that stays could keep a pipe open.
    with (root / "out" / "output").open("w+b") as output:
        process = subprocess.Popen(
            run, cwd=root / "work", env=environment, stdin=subprocess.DEVNULL, stdout=output,
            stderr=subprocess.STDOUT, start_new_session=True, preexec_fn=limits)
        try:
            code = process.wait(seconds)
        except subprocess.TimeoutExpired:
            code = None
        finally:
            # Also after a good end, for a process that stays after its parent.
            with contextlib.suppress(ProcessLookupError, PermissionError):
                os.killpg(process.pid, signal.SIGKILL)
            process.wait()
        output.seek(0)
        return code, output.read(MAX_SHOWN).decode("utf-8", "replace")


def printable(text):
    """The text without characters that control a terminal."""
    return "".join(c if c.isprintable() or c == "\n" else "?" for c in text)


def run(pages, built):
    """Runs the examples of each page in a folder of its own. It stops at the first one that fails."""
    count = 0
    for page, commands in pages.items():
        with folder(built) as root:
            for command, given in commands:
                code, output = start(root, given)
                if code != 0:
                    why = f"no end after {SECONDS} s" if code is None else f"exit code {code}"
                    raise Refused(f"{page}: {why}: {command}\n{printable(output)}")
                print(f"ok  {page}: {command}")
                count += 1
    return count


def main(command):
    if command not in (["list"], ["run"]):
        sys.exit(__doc__)
    try:
        pages = plan()
        if command == ["list"]:
            for page, commands in pages.items():
                for text, _ in commands:
                    print(f"{page}: {text}")
            return
        can_block()
        print(f"{run(pages, program())} examples ran, without a network")
    except Refused as error:
        sys.exit(f"error: {error}")


if __name__ == "__main__":
    main(sys.argv[1:])
