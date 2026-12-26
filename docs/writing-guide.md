# Writing guide

These rules are for all text that a person or an agent reads: the pages in `docs/`, the README, the web pages, the
app, error messages and the READMEs of the SDKs.

The list of signs comes from Wikipedia,
[Signs of AI writing](https://en.wikipedia.org/wiki/Wikipedia:Signs_of_AI_writing), read in December 2026. That page is
for editors of an encyclopedia. This one is for LobsterDB, in our own words. As in
[CONVENTIONS.md](../CONVENTIONS.md), use ASD-STE100 style where it helps: short sentences, active voice, one word for
one meaning.

## The main rule

**Write a fact that the reader can check or use.** The signs below are symptoms. The problem behind them is a sentence
that says nothing, or says more than we know. If you change the word and keep the empty sentence, nothing is better.

Ask for each sentence:

1. Could it be on the page of any other database? Then delete it, or add the fact that makes it ours.
2. Does the code do this today? Name the command, the limit or the test. If the feature is not done, say so or leave it out.
3. Does the reader need it here? If not, delete it.

| Do not write | Write |
|---|---|
| LobsterDB offers robust, blazing-fast performance. | A read by id takes about 0.3 µs in the process, on an Apple silicon Mac with the demo shop. |
| Seamlessly import your data. | `lobster import shop.lobster orders.csv --into orders` reads a CSV file and finds the type of each column. |
| Security is at the heart of everything we do. | Each request except `/healthz` and `/readyz` needs a token. |

## Content

**No importance without a fact.** Do not say that something is crucial, plays a key role, marks a shift or reflects a
trend. Say what happens without it.

- Not: "Backups play a crucial role in protecting your data."
- But: "A copy on the same disk does not help when the disk is lost."

**No tail that comments on the sentence.** Cut an ending such as ", ensuring reliability" or ", highlighting its
flexibility". If the effect is real, give it its own sentence with the reason.

- Not: "The server checks the backup, ensuring data integrity."
- But: "The server reads the complete backup again before it gives the file its name."

**No unnamed authority.** "Experts recommend", "industry reports" and "widely used" need a name and a link, or they go.
One source is one source, not "several".

**Say how two things are connected.** "Associated with" and "in connection with" hide the verb. A token *belongs to* a
database. A trigger *runs after* a write.

**No advertisement.** Do not use words that only praise: powerful, seamless, effortless, cutting-edge, revolutionary,
stunning, world-class, vibrant. This also applies to the landing page. A number, a command or a picture of the product
does the work there.

**Numbers have conditions.** Give the machine, the data and the test that repeats the number. Do not compare with
another product without a test that others can run.

**Limits are plain.** Write what does not work and what to do then. Do not follow it with comfort: no "Despite these
challenges" and no "Future outlook" section.

**No disclaimer in place of an answer.** Do not write "it is important to note" or "based on the available
information". Find out, or write "Not tested on Windows".

## Words

One of these words can be correct. Many of them together show that nobody thought about the sentence.

| Avoid | Write |
|---|---|
| serves as, stands as, functions as, represents | is |
| boasts, features, offers | has |
| utilize, leverage | use |
| enhance, bolster, foster, streamline | the exact effect: "reads fewer pages" |
| showcase, highlight, underscore, emphasize | show, or delete |
| crucial, pivotal, vital, key (as an adjective) | "necessary", or say what fails without it |
| robust, meticulous, intricate, comprehensive | the property that you tested |
| delve, deep dive | read, look at |
| landscape, tapestry, ecosystem, journey, realm | the thing itself |
| testament, enduring, valuable insights | delete |
| Additionally, Moreover, Furthermore | also, or start a new sentence |

Repeat a word when you mean the same thing. A "record" does not become an "entry" and an "item" in one paragraph. In our
documents, a record is stored in a collection, and a row is a line in the result of a query.

## Sentences

**Say what it is.** Do not first deny something that nobody said.

- Not: "LobsterDB is not just a database, it's a new way to think about data."
- But: "LobsterDB stores a database in one file."

"X and not Y" is good when the reader could really expect Y: "The tokens are in `shop.lobster.tokens` and not in the
database."

**Count what there is.** Do not make groups of three because they sound complete ("fast, simple and secure"). List two
things when there are two, and five when there are five.

**No summary at the end.** A section stops after its last fact. Do not write "In summary", "In conclusion" or "Overall".

**No em dash.** Use a period, a comma, a colon or parentheses.

## Form

- Headings use sentence case: "Back up and restore". They name the task or the thing.
- A page has one heading of level 1. Do not skip a level.
- Bold is for the few words that a person must not miss, such as a warning or the name of a rule.
- Use a list for steps or for things of the same kind. Do not cut a paragraph into a list of labels in bold.
- Use a table to compare values. Use a sentence for one value.
- No emoji. No decoration in headings or lists.
- Straight quotes: `"` and `'`.
- Link text names the page: "see [Limits](limits.md)" and not "click here".

## Nothing from a chat

Text for a reader has no trace of the tool that wrote it. Search for these before you commit:

- answers to a person: "Certainly", "Great question", "I hope this helps", "Let me know";
- open places: `[Your name]`, `INSERT_URL`, `2026-XX-XX`;
- notes to an editor, also in an HTML comment: "verify before publishing";
- tracking in links: `utm_source=`;
- a citation that you did not open. Open each link and look for the claim on the page.

In a commit message, say what changed and why. Do not say that you kept the rest, or that the text is now clearer.

## Safe examples

People and agents copy an example as it is, so an unsafe example is a security fault. The rules are DOC-01 to DOC-10 in
`docs/security/rules.md`, and BLD-01 to BLD-14 for builds, packages and tests of examples. A page follows them like
this:

- The name of a file, such as `shop.header`, stands for a token. To explain the form, write `lob_...`.
- An address on the same computer is the literal one on which the server listens, `127.0.0.1`, and not a name for
  it. The literal address is required (DOC-10).
- An example with `--without-tls`, `--no-end` or `--allow-network-disk` says in the same section why it is safe there.
- An example that uses input from a person or a program sends it as a [parameter](lobsterquery.md#parameters), and never
  joins it to the text of a query.
- Name the limit of a protection next to it. Each page that shows the encryption says that it is experimental.
- When the safe way does not exist, leave the example out. Report the weakness to the owner, and not in a page.

`scripts/docs.py check` finds a part of these mistakes. It cannot see whether a role is too large.

## Check the examples

Seven tests read the documents. They cover only these examples:

| Test | What it checks |
|---|---|
| `the_queries_in_the_documents_work` | runs each query of the demo shop in a code block, and expects rows |
| `the_guides_show_the_real_results` | builds the example shop from the tables in [Learn LobsterQuery](query-guide.md), and compares each result, error and hint there and in [Mistakes in queries](query-mistakes.md) |
| `the_triggers_and_schedules_in_the_documents_work` | saves each rule in a code block in a temporary database |
| `the_steps_and_the_recipe_in_the_guide_work` | reads the steps and the recipe in [Import and export](import.md) |
| `the_requests_in_the_document_work` | sends the JSON requests in [The server](server.md) to a test server |
| `the_requests_for_files_in_the_document_work` | sends the paths of the two file requests there to a test server |
| `the_commands_in_the_documents_exist` | reads the options of each `lobster` command, and does not run it |

They do not read the folders in `docs/`, such as `docs/sdk`. Only `the_guides_show_the_real_results` compares answers with the text of a page.

- **Check all other examples by hand:** shell commands, answers, programs and the steps for a cloud. Use a temporary
  database. When nobody ran an example, the page says so and gives the reason.
- One command for each block, without `$` before it. The answer has its own block.
- Use the demo shop or a small file that the page makes, so the reader gets the same answer.
- Copy an error text from the output of the program. Do not write it from memory.

### Run marked examples

`scripts/examples.py` runs the examples that have a mark, and no others. It runs only on macOS, and
`scripts/check-all.sh` does not call it. To mark an example, read it and add its page and its exact command to
`scripts/examples.json`, in the order of the page. A person must confirm each new or changed mark before the runner
runs it. When the example changes, the mark does not fit any more, and the runner stops.

This shows the marks and starts nothing:

```bash
python3 scripts/examples.py list
```

This runs them with `target/debug/lobster`, which must exist:

```bash
python3 scripts/examples.py run
```

- The only program is `lobster`, with the commands and options in `COMMANDS` of the runner. It refuses everything else,
  also each character that means something to a shell. One bad mark stops all of them before the first one runs.
- The runner starts the program itself, and not through a shell. `PATH` has only this program, `HOME` is a new empty
  folder, and the environment has only `PATH`, `HOME` and `TMPDIR`.
- The sandbox of macOS blocks the network and the start of other programs. The example writes only to the folder of its
  run, and cannot read the content of `/Users`, `/Volumes` and other temporary folders. It can still read files of the
  system. Without the sandbox, nothing runs.
- After 60 s, the runner stops the example and its group of processes.
- When a protection refuses an example, do not try it in another form. Ask the owner.

## Before you commit

1. Read the text aloud. Rewrite a sentence that you would not say to a colleague.
2. Delete the first sentence of each section. If nothing is lost, leave it out.
3. Look for the words in the table above and for the rules in [Safe examples](#safe-examples).
4. Run `scripts/docs.py build` and `scripts/docs.py check`, see [Documents for agents](agent-docs.md).
5. Run the [six tests](#check-the-examples): `cargo test -p lobster-cli --bin lobster documents::` and
   `cargo test -p lobster-import --test documents`.
6. Check by hand what they do not cover.

The signs do not prove who wrote a text. People use these words too. Judge the sentence and not its author.
