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

People and agents copy an example as it is, so an unsafe example is a security fault. These rules are only for text. The
rules for code are in the security documents of the repository.

1. **An example has no secret.** Use a file name such as `shop.header`, or the variable `LOBSTER_TOKEN`. Do not show a text
   that looks like a real token, key or password, also not an old one. Write `lob_...` to explain the form.
2. **A secret is never in an address, in the arguments of a program or in a file that goes into Git.** Other users of the
   computer can see arguments, and the shell puts the value of a variable there. So `curl -H "... $LOBSTER_TOKEN"` is
   wrong. Give `curl` a file that only you can read:

   ```bash
   curl http://127.0.0.1:7600/v1/describe -H @shop.header
   ```

3. **TLS for each address that is not loopback.** An example with `http://` uses `127.0.0.1`. An example with
   `--without-tls` says next to it why nobody else can reach the port. Never show an option that turns off the check of a
   certificate, such as `curl --insecure`.
4. **The smallest right that works.** Start with a `read` token, or a role that permits only some collections. Use `write`
   only when the example writes, and `admin` only for what needs it. A token has an end date, unless the text says why not.
5. **Values are data.** Do not join input from a person to the text of a query. When the product has no safe way to pass a
   value, say so.
6. **Say only what the code protects.** Name the limit of a protection next to it. Do not write "secure" or "bulletproof"
   without "against what". The encryption of the file is experimental, and each page that shows it says so.

If the safe way does not exist yet, do not show the unsafe one as normal. Write down the limit, and report it as a
security gap.

## Examples that run

- A test runs each example and compares the answer. When a test cannot run one, the page says why.
- One command for each block, without `$` before it. The answer has its own block.
- Use the demo shop or a small file that the page makes, so the reader gets the same answer.
- Copy an error text from the output of the program. Do not write it from memory.

## Before you commit

1. Read the text aloud. Rewrite a sentence that you would not say to a colleague.
2. Delete the first sentence of each section. If nothing is lost, leave it out.
3. Look for the words in the table above and for the rules in [Safe examples](#safe-examples).
4. Run the tests: `cargo test -p lobster-cli documents` and `cargo test -p lobster-import --test documents`.

The signs do not prove who wrote a text. People use these words too. Judge the sentence and not its author.
