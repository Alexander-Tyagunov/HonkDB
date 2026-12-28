"""What the website says about the files to download and the packages of the clients. `scripts/site_docs.py` uses this
file.

The numbers come from a JSON file that the release makes, and never from a person: `site.py build FOLDER ORIGIN
release.json`. Without the file, the pages say how to build HonkDB. This is the form of the file:

    {"version": "0.3.0", "date": "2026-12-28",
     "files": [{"system": "mac", "chip": "arm64", "kind": "app", "name": "...", "url": "https://...", "bytes": 1,
                "sha256": "...", "signed": false}],
     "sums": "https://...", "notes": "https://...",
     "packages": [{"language": "python", "version": "0.1.0", "install": "pip install honkdb", "url": "https://..."}]}
"""

import datetime
import html
import json
import re

CODE = "https://github.com/Alexander-Tyagunov"
FILES_AT = f"{CODE}/HonkDB/releases/"
SYSTEMS = {"mac": "Mac", "linux": "Linux", "windows": "Windows"}
CHIPS = {
    "mac": {"arm64": "Apple processor, M1 or later", "x86_64": "Intel processor", "universal": "all processors"},
    "linux": {"arm64": "ARM processor, arm64", "x86_64": "Intel or AMD processor, x86_64"},
    "windows": {"arm64": "ARM processor", "x86_64": "Intel or AMD processor"},
}
KINDS = {
    "app": "The app and the command", "command": "The command", "deb": "Package for Debian and Ubuntu",
    "rpm": "Package for Fedora and Red Hat",
}  # fmt: skip
# The clients: the name of the language, its repository, and the hosts that may have the package.
CLIENTS = {
    "python": ("Python", "honkdb-python", "https://pypi.org/project/"),
    "javascript": ("JavaScript and TypeScript", "honkdb-js", "https://www.npmjs.com/package/"),
    "go": ("Go", "honkdb-go", "https://pkg.go.dev/"),
    "java": ("Java", "honkdb-java", "https://central.sonatype.com/artifact/"),
    "rust": ("Rust", "honkdb-rust", "https://crates.io/crates/"),
}
VERSION = re.compile(r"\d+\.\d+\.\d+(-[a-z0-9.]+)?")


def read(path):
    """The release, after a check of each value. A wrong address or checksum on this page would be a danger to visitors."""
    with open(path, encoding="utf-8") as file:
        release = json.load(file)
    assert VERSION.fullmatch(release["version"]), "the version must look like 0.3.0"
    datetime.date.fromisoformat(release["date"])
    names = set()
    for file in release["files"]:
        name = file["name"]
        assert re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._+-]*", name) and name not in names, f"a wrong name of a file: {name!r}"
        names.add(name)
        assert file["url"] == f"{FILES_AT}download/v{release['version']}/{name}", f"{name} has the address {file['url']}"
        assert re.fullmatch(r"[0-9a-f]{64}", file["sha256"]), f"{name} has no SHA-256"
        assert type(file["bytes"]) is int and file["bytes"] > 0, f"{name} has no size"
        assert type(file["signed"]) is bool, f"{name} does not say if it is signed"
        assert file["chip"] in CHIPS[file["system"]] and file["kind"] in KINDS, f"{name} has an unknown system, chip or kind"
    sums = [file["sha256"] for file in release["files"]]
    assert sums and len(sums) == len(set(sums)), "there is no file, or two files have the same checksum"
    for key in ("sums", "notes"):
        assert release[key].startswith(FILES_AT) and re.fullmatch(r"[\w:/.+-]+", release[key]), f"{key} has a wrong address"
    known = [package["language"] for package in release["packages"]]
    assert len(known) == len(set(known)), "a language has two packages"
    for package in release["packages"]:
        language, address = package["language"], package["url"]
        _, repository, host = CLIENTS[language]
        assert VERSION.fullmatch(package["version"]), f"the package for {language} has no version"
        assert address.startswith((host, f"{CODE}/{repository}")), f"the package for {language} has the address {address}"
        assert re.fullmatch(r"[\w:/.@+-]+", address), f"the package for {language} has the address {address}"
        assert re.fullmatch(r"[ -~]{3,200}", package["install"]) and not re.search(r"[|;&$`<>]", package["install"]), language
    return release


def size(count):
    return f"{count / 1_000_000:.1f} MB"


def day(text):
    date = datetime.date.fromisoformat(text)
    return f"{date.day} {date:%B %Y}"


def code(text):
    return f'<pre class="code" tabindex="0"><code>{html.escape(text)}</code></pre>'


def link(address, text, kind=""):
    kind = f' class="{kind}"' if kind else ""
    return f'<a{kind} href="{html.escape(address)}" rel="noopener noreferrer">{html.escape(text)}</a>'


def cards(release, system):
    """One card for each file of a system."""
    found = []
    for file in release["files"]:
        if file["system"] == system:
            found.append(
                f"<li><p><strong>{KINDS[file['kind']]}</strong> {CHIPS[system][file['chip']]}</p>"
                f"<p>{link(file['url'], 'Download', 'press')} <span>{html.escape(file['name'])}, {size(file['bytes'])}</span></p>"
                f"<details><summary>SHA-256</summary><p><code>{file['sha256']}</code></p></details></li>"
            )
    return f'<ul class="files">{"".join(found)}</ul>'


def package(release, language):
    return next((p for p in release["packages"] if p["language"] == language), None) if release else None


def install(release, language):
    """How to install a client, for its page."""
    name, repository, _ = CLIENTS[language]
    source = link(f"{CODE}/{repository}", repository)
    if found := package(release, language):
        about = f"Version {found['version']}. {link(found['url'], 'The package')} and the source code, {source}."
        return f'{code(found["install"])}<p class="as-text">{about}</p>'
    return f"<p>No package manager has the client for {name} yet. Its repository, {source}, shows how to build it.</p>"


def install_text(release, language):
    name, repository, _ = CLIENTS[language]
    source = f"[{repository}]({CODE}/{repository})"
    if found := package(release, language):
        return f"```sh\n{found['install']}\n```\n\nVersion {found['version']}. [The package]({found['url']}) and the source code, {source}."
    return f"No package manager has the client for {name} yet. Its repository, {source}, shows how to build it."


def fill(text, release):
    """Puts the release into a page of site/pages/. A part from `@IF NAME@` to `@END@` stays when the release has it."""
    systems = {file["system"] for file in release["files"]} if release else set()
    signed = {file["system"] for file in release["files"] if file["signed"]} if release else set()
    has = {
        "RELEASE": release, "NO RELEASE": not release, **{name.upper(): name in systems for name in SYSTEMS},
        **{f"UNSIGNED {name.upper()}": name in systems - signed for name in SYSTEMS}, "NO WINDOWS": "windows" not in systems,
    }  # fmt: skip
    text = re.sub(r"@IF ([A-Z ]+)@\n(.*?)@END@\n", lambda m: m[2] if has[m[1]] else "", text, flags=re.S)
    values = {f"@PACKAGE {language.upper()}@": install_cell(release, language) for language in CLIENTS}
    if release:
        deb = next((file for file in release["files"] if file["kind"] == "deb" and file["chip"] == "x86_64"), None)
        values |= {f"@FILES {name.upper()}@": cards(release, name) for name in systems}
        values |= {"@VERSION@": release["version"], "@DATE@": day(release["date"]), "@SUMS@": release["sums"], "@NOTES@": release["notes"]}
        if deb:
            values |= {"@DEB@": deb["name"], "@DEB URL@": deb["url"]}
    for name, value in values.items():
        text = text.replace(name, value)
    left = re.search(r"@[A-Z][A-Z ]*@", text)
    assert not left, f"the release has nothing for {left[0]}"
    return text


def install_cell(release, language):
    found = package(release, language)
    return f"<code>{html.escape(found['install'])}</code>" if found else "from its source code"
