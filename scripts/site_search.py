"""What a search engine shows for each page of the website: the title, and one sentence. `scripts/site_docs.py` uses this file.

A title is the words that a person looks for, so it is longer than the name of the page in the menu. The sentence says what
the page answers. Each page needs its own of both, and the tests compare the lengths.
"""

import json
import re

FOUND = {
    "start": ("Get started with HonkDB: your first query", "Install HonkDB, import two tables, ask your first questions, take a mistake back, and connect an AI agent to your data."),
    "install": ("Install HonkDB on Mac, Linux and Windows", "Install the HonkDB app and command on a Mac, the server as a service on Ubuntu and Debian, and the command on Windows."),
    "docker": ("Run HonkDB in Docker for development", "Start a HonkDB server on your own computer with one Docker command or with Docker Compose, and give your program a token."),
    "web-start": ("First steps in the HonkDB web app", "Look at records in your browser, add and change them, import your own file, ask a question and see the numbers as charts."),
    "tasks": ("How to do everyday tasks in HonkDB", "Make a report, change many records in a spreadsheet, see who changed a record, undo it, and move to another computer."),
    "query-guide": ("Learn HonkQuery step by step with examples | HonkDB", "Learn the query language of HonkDB from the first query to sums over linked records, with the result of each query."),
    "query-mistakes": ("Common mistakes in HonkQuery queries | HonkDB", "Read the errors of HonkQuery with their corrections, and find the queries that give a wrong answer without an error."),
    "honkquery": ("HonkQuery: the query language of HonkDB", "The rules and the grammar of HonkQuery, the query language that you read from left to right, with triggers and scheduled actions."),
    "query-reference": ("HonkQuery reference: stages and functions | HonkDB", "Look up each stage, operator, function, type, error and limit of HonkQuery, the query language of the HonkDB database."),
    "fields": ("Fields, types and rules of a collection | HonkDB", "Give the fields of a HonkDB collection required, unique and default values, choices, automatic numbers, checks and computed fields."),
    "memory": ("Memory for AI agents in your database | HonkDB", "Keep notes that people and AI agents can find again: who can write and read them, and how a recall chooses the best ones."),
    "memory-search": ("The mathematics of a memory recall | HonkDB", "How HonkDB finds the best notes for a question, from the evidence of words to the walk along links: what is proven or measured."),
    "memory-guide": ("Give your app and its agents a memory | HonkDB", "The steps from an empty memory to an app that remembers what each user wants, with an agent that can read and write notes."),
    "website": ("Keep the content of a website in HonkDB", "Store the pages, blocks, pictures and versions of a website in HonkDB, publish a draft, and write the site to a folder."),
    "commands": ("All commands of honk, with their options | HonkDB", "Each command of honk, the command line of HonkDB, with its options, examples and exit codes for your own scripts."),
    "import": ("Import Excel, CSV and JSON into a database | HonkDB", "Import Excel, CSV and JSON files into HonkDB, clean them with a recipe, and export your records again for other programs."),
    "configuration": ("Configure HonkDB: settings and options", "The settings in a HonkDB database, the options of the server and the web app, and the files that lie beside the database."),
    "parallel-use": ("Parallel use, crashes and safe writes | HonkDB", "What readers and writers of a HonkDB database see at the same time, when a write is safe, and what a crash can do."),
    "limits": ("Limits of HonkDB: file, records and queries", "The largest file, record, query and import of HonkDB, each with the test that shows it, so you know if your data fits."),
    "server": ("Run the HonkDB server with honk serve", "Start honk serve and use its HTTP API: tokens and roles, queries and writes, files, history, undo and the limits."),
    "users": ("Users, passwords and rights in HonkDB", "Make the first admin, add people and apps, give rights for all or some collections, and remove a person safely again."),
    "web": ("The HonkDB web app in your browser", "Start honk web, add people, and look at and change records in a browser on the same computer, with one or more databases."),
    "live-views": ("Share charts that update themselves | HonkDB", "Publish a chart from HonkDB that updates itself, and show it to other people at a port that has no way to your data."),
    "frames": ("Put a live plot into a local website | HonkDB", "Show a HonkDB plot with its newest numbers in a website on the same computer, and learn what the website must do for it."),
    "mcp": ("MCP server: connect AI agents to HonkDB", "Connect Claude or another AI agent to your HonkDB database over MCP: the setup, the tools, the rights and the limits."),
    "deploy": ("Deploy HonkDB on a cloud server", "Install the HonkDB server on a Linux machine in AWS, Google Cloud or Azure, with hourly backups, a restore and upgrades."),
    "deploy-aws": ("Deploy HonkDB on AWS EC2, step by step", "Set up the machine, the data disk, the firewall and the S3 bucket for backups of a HonkDB server on Amazon Web Services."),
    "deploy-gcp": ("Deploy HonkDB on Google Cloud, step by step", "Set up the machine, the data disk, the firewall and the bucket for backups of a HonkDB server on Google Cloud."),
    "deploy-azure": ("Deploy HonkDB on Microsoft Azure", "Set up the machine, the data disk, the firewall and the storage for backups of a HonkDB server on Microsoft Azure."),
    "backup": ("Back up and restore a HonkDB database", "Make a copy of a HonkDB database, check it, decide how often you need one, and restore it when a file is damaged."),
    "after-purge": ("Delete data for good after a purge | HonkDB", "After a purge in HonkDB, write the file again, make and check a new backup, and delete the older copies that have the data."),
    "erase": ("Erase a record from a damaged database | HonkDB", "Save the newer data of a damaged HonkDB file, purge the record in a new database, and delete the old files at the end."),
    "problems": ("Solve problems and error messages in HonkDB", "The messages of HonkDB with their reasons and what to do: a file that does not open, a server that does not start, and more."),
    "encryption": ("Encrypt a HonkDB database file", "How to encrypt a HonkDB file with a password or with a key file, what the encryption protects, and what it costs."),
    "security": ("Security of HonkDB: what it protects", "What HonkDB protects and against what, what stays your task, how we test it, and how to report a security problem."),
    "releases": ("Check the checksum of a HonkDB release", "The files of a HonkDB release, how to compare a download with its SHA-256 checksum, and how to make a release yourself."),
    "api": ("HTTP API reference of the HonkDB server", "The contract between the HonkDB server and its clients: tokens, requests, values, errors, files, writes and limits."),
    "sdk/python": ("Python client for the HonkDB database", "Use HonkDB from Python: install the client, connect with a token, run queries and writes, and read or load many rows."),
    "sdk/javascript": ("JavaScript and TypeScript client for HonkDB", "Use HonkDB from Node.js: install the client, connect with a token, run queries and writes, and read or load many rows."),
    "sdk/go": ("Go client for the HonkDB database", "Use HonkDB from Go: install the client, connect with a token, run queries and writes, and read or load many rows."),
    "sdk/java": ("Java client for the HonkDB database", "Use HonkDB from Java: install the client, connect with a token, run queries and writes, and read or load many rows."),
    "sdk/rust": ("Rust client for the HonkDB database", "Use HonkDB from Rust: install the client, connect with a token, run queries and writes, and read or load many rows."),
    "changes": ("Changes in each version of HonkDB", "What is new in each version of HonkDB, what was corrected, and what you must do before you use a newer version."),
    "404.html": ("Not found | HonkDB", "This page does not exist."),
    "docs.html": ("HonkDB documentation: guides and reference", "All documents of HonkDB: first steps, the query language HonkQuery, the server, cloud guides, the SDKs and the HTTP API."),
    "download.html": ("Download HonkDB for Mac, Linux and Windows", "Download HonkDB, with the size and the checksum of each file, or build it yourself from the source code."),
    "sdk.html": ("SDKs for Python, JavaScript, Go, Java, Rust | HonkDB", "The HonkDB clients for Python, JavaScript and TypeScript, Go, Java and Rust, and the HTTP API for every other language."),
    "status.html": ("Status and newest versions of HonkDB", "The newest public version of HonkDB, its Docker image and its five SDKs, and the result of the automatic tests on GitHub."),
    "tools.html": ("HonkDB for AI agents: MCP server and tools", "The MCP server of HonkDB, its documents for AI agents, the apps, the command line and the guides for the cloud."),
}  # fmt: skip


def data_block(data):
    """Facts for search engines. A browser never runs a block of this type, so the content policy stays as it is."""
    text = json.dumps({"@context": "https://schema.org", **data}, ensure_ascii=False, separators=(",", ":"))
    return f'<script type="application/ld+json">{text.replace("<", "\\u003c")}</script>'


BLOCK = re.compile(r'<script type="application/ld\+json">([^<]*)</script>')


def product(origin, about, version):
    """The facts about the program for the first page. It has no rating, because nobody gave one."""
    facts = {"@type": "SoftwareApplication", "name": "HonkDB", "url": f"{origin}/", "description": about,
             "applicationCategory": "DeveloperApplication", "operatingSystem": "macOS, Linux, Windows",
             "license": "https://www.apache.org/licenses/LICENSE-2.0", "image": f"{origin}/img/social.jpg",
             "sameAs": "https://github.com/Alexander-Tyagunov/HonkDB",
             "offers": {"@type": "Offer", "price": "0", "priceCurrency": "USD"}}  # fmt: skip
    if version:
        facts |= {"softwareVersion": version, "downloadUrl": f"{origin}/download"}
    return data_block(facts)


def path_to(origin, steps):
    """The way from the first page to this one: the name and the address of each step."""
    items = [
        {"@type": "ListItem", "position": i, "name": name, "item": f"{origin}/{address}"}
        for i, (name, address) in enumerate([("HonkDB", ""), *steps], 1)
    ]
    return data_block({"@type": "BreadcrumbList", "itemListElement": items})
