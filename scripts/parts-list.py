#!/usr/bin/env python3
"""Writes the list of all libraries in the programs, as CycloneDX 1.5 JSON.

    scripts/parts-list.py lobster-cli lobster-app > parts.json
    scripts/parts-list.py --licenses lobster-cli > THIRD-PARTY.txt

It has only what goes in the programs or builds them, and not what only the tests use. With --licenses, it writes the license texts of the libraries.
"""
import json
import pathlib
import re
import subprocess
import sys
import tomllib


def main(programs, wants_licenses):
    command = ["cargo", "metadata", "--format-version", "1", "--locked"]
    data = json.loads(subprocess.run(command, check=True, capture_output=True).stdout)
    packages = {package["id"]: package for package in data["packages"]}
    nodes = {node["id"]: node for node in data["resolve"]["nodes"]}
    with open("Cargo.lock", "rb") as file:
        locked = tomllib.load(file)["package"]
    hashes = {(p["name"], p["version"]): p.get("checksum") for p in locked}

    def used_by(node):
        for dep in nodes[node]["deps"]:
            if any(kind["kind"] != "dev" for kind in dep["dep_kinds"]):
                yield dep["pkg"]

    todo = [id for id, package in packages.items() if package["name"] in programs]
    if len(todo) != len(programs):
        sys.exit("a program is not in this project")
    found = set()
    while todo:
        node = todo.pop()
        if node not in found:
            found.add(node)
            todo.extend(used_by(node))

    def reference(id):
        return f"pkg:cargo/{packages[id]['name']}@{packages[id]['version']}"

    def component(id):
        package = packages[id]
        part = {
            "type": "application" if package["name"] in programs else "library",
            "bom-ref": reference(id),
            "name": package["name"],
            "version": package["version"],
            "purl": reference(id),
        }
        if package["license"]:
            # Old packages write "MIT/Apache-2.0", which is not an SPDX text.
            part["licenses"] = [{"expression": re.sub(r"\s*/\s*", " OR ", package["license"])}]
        if checksum := hashes.get((package["name"], package["version"])):
            part["hashes"] = [{"alg": "SHA-256", "content": checksum}]
        return part

    order = sorted(found, key=reference)
    if wants_licenses:
        write_licenses([packages[id] for id in order])
        return
    parts = {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "components": [component(id) for id in order],
        "dependencies": [
            {"ref": reference(id), "dependsOn": sorted({reference(dep) for dep in used_by(id)})}
            for id in order
        ],
    }
    json.dump(parts, sys.stdout, indent=1)
    print()


def write_licenses(packages):
    """Each text one time, after the names of all libraries that have it."""
    texts = {}
    for package in packages:
        name = f"{package['name']} {package['version']} ({package['license']})"
        folder = pathlib.Path(package["manifest_path"]).parent
        files = [f for f in sorted(folder.rglob("*")) if f.is_file()
                 and re.search(r"licen[cs]e|^(copying|copyright|notice|ofl|ufl|hack-)", f.name, re.I)
                 and f.suffix not in (".rs", ".c", ".h", ".py")]
        for file in files:
            text = file.read_text(errors="replace").strip()
            texts.setdefault(text, set()).add(name)
        # The license of this project is a file of its own in the release.
        if not files and package["source"]:
            authors = ", ".join(package["authors"]) or "the authors of the project"
            text = f"No file with the license. Copyright: {authors}, {package['repository']}"
            texts.setdefault(text, set()).add(name)
    for text, names in sorted(texts.items(), key=lambda item: sorted(item[1])):
        print("=" * 80, *sorted(names), "-" * 80, text, "", sep="\n")


names = [name for name in sys.argv[1:] if name != "--licenses"]
if not names:
    sys.exit(__doc__)
main(names, "--licenses" in sys.argv)
