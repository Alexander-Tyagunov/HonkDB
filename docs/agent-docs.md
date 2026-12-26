# Documents for agents

People and agents read the same text. We write the pages in `docs/` by hand, and `scripts/docs.py` makes two files from
them. Do not edit these two files:

| File | For | Content |
|---|---|---|
| [`docs/llms.txt`](llms.txt) | an agent that reads files or a web site | the list of pages in the form of [llmstxt.org](https://llmstxt.org), with a link and one sentence for each |
| [`docs/agent/docs.json`](agent/docs.json) | a program that searches and quotes, such as the MCP server | each section of each page, with its address |

## docs.json

```json
{"format": 1,
 "version": "0.2.0",
 "pages": [{"page": "limits", "title": "Limits", "part": "Use", "description": "...", "source": "docs/limits.md", "sections": ["limits"]}],
 "sections": [{"address": "lobsterquery#values", "page": "lobsterquery", "title": "LobsterQuery > Rules > Values", "text": "..."}],
 "moved": {"old-page#old-part": "new-page#new-part"}}
```

| Field | Meaning |
|---|---|
| `format` | The number of this format. It changes when a field goes away or gets another meaning. A new field does not change it, so ignore a field that you do not know |
| `version` | The version of LobsterDB that the text is about |
| `pages` | In the order for reading. `part` is the heading in [README.md](README.md), and `source` is the file in the repository |
| `sections` | In the order of the pages. One section is the text below a heading of level 2 or 3, or the text before the first of them |
| `address` | `page`, or `page#part`. The part is the address of the heading on GitHub |
| `title` | The page and the headings above the section. Show it with the text, because the text does not repeat it |
| `text` | Markdown, at most 8 KiB, without the heading and without pictures |
| `moved` | Addresses that went away, with the new ones |

A link in `text` that goes to another page for agents has an address: `[limits](limits)` or
`[tokens](server#tokens)`. A link to the web stays as it is. For another file of the repository, the text has its path.

The pages under "For contributors" are not in the two files. Some of them are plans, and an agent could take a plan for
a fact.

## Citations

An answer about LobsterDB is easy to check when each statement names the section that it comes from. The citation has the
title, the address and the version:

```text
[Learn LobsterQuery > Follow a link](query-guide#follow-a-link), LobsterDB 0.2.0
```

| Who | What to do |
|---|---|
| An agent | Read the section with the tool `docs` before the answer, and write the text of `cite` after each statement from it. Do not write an address from memory. When no section has the answer, say so |
| A person with the web app or the desktop app | Paste the citation or the address into the search of **Help**. The section opens. The button beside a heading copies its citation |
| A person who wants to click | Start `lobster web` with a [certificate](web.md#start-it), so that its address stays the same. Then give this address to the program of the agent, as below |
| A person with a terminal | `lobster docs query-guide#follow-a-link` prints the section |
| A program | `docs.json` has the section in `sections`. `lobster web` gives the same file at `/help.json`, also without a sign-in, and its page shows only a file with the SHA-256 that `docs.py build` wrote |

With the address of the web app, a citation is a link, and a click opens the section. You sign in first when no session is open:

```bash
lobster mcp shop.lobster --web-address https://localhost:7700
```

```text
[Learn LobsterQuery > Follow a link](https://localhost:7700/#help/query-guide%23follow-a-link), LobsterDB 0.2.0
```

`lobster serve` has the same option. Without `--tls-cert`, `lobster web` has another secret name after each start. Do not give that
name to an agent. For this reason the option takes only an address with `https://`. The link works on the computer where `lobster web` runs.

A citation names the version, because another version can say something else. `lobster --version` shows yours. It proves only
where a statement comes from. Read the section to see if the statement is correct.

A statement about your data has another citation, of the record or of the query, see [Cite a record or a query](mcp.md#cite-a-record-or-a-query).
The option `--web-address` works for both.

## Rules for a program that serves them

- Build the file into the program. Then the text always belongs to the version that runs, and needs no network.
- Look for an address in `sections` first and then in `moved`. If it is in none of them, say so and give the nearest pages.
- A search looks in `title` and `text`. Return `address`, `title` and a short part of the text, and let the agent read
  the section with its address.
- These sections are documents of LobsterDB. Do not mix them with values from a database, which are data that other
  people wrote.
- The documents are public and the same for each client, so they need no role. The server can still ask for a token.

## An address stays

Other programs, answers and agents keep addresses. So an address does not change without a trace:

- When you rename or delete a heading or a page, add a line to `docs/agent/moved.json`:
  `"server#old-heading": "server#new-heading"`. The new address must exist.
- `scripts/docs.py build` stops when an address went away without such a line.
- Two headings with the same text on one page get `-1` at the end of the second one. Give them different texts.

## Examples in a page

A code block without a language is a query. In [query-guide.md](query-guide.md) and [query-mistakes.md](query-mistakes.md),
the table below it is its result. A block with the language `wrong` is a query with an error, and the `text` block below
it has the error and the hint. A test compares all of them with the program, see
[the writing guide](writing-guide.md#check-the-examples).

## Change a document

Write the page, add a new page to [README.md](README.md), and make the files again:

```bash
scripts/docs.py build
```

Then look for mistakes. `scripts/check-all.sh code` runs this too:

```bash
scripts/docs.py check
```

The check finds old files, dead links in the repository, headings that skip a level, words from the
[writing guide](writing-guide.md), and unsafe examples: a token in an argument, an address or a file of a project,
`http://` to an address other than `127.0.0.1`, a download that goes directly to a shell, and a certificate that nobody
checks. It looks in the complete text of a page, also outside of code blocks. It does not open links to the web.

**The search for unsafe examples knows only the common forms.** A page without a message can still have one, so read
each example yourself. `scripts/test_docs.py` has the forms that it knows. After a change of the rules, run it:

```bash
python3 scripts/test_docs.py
```
