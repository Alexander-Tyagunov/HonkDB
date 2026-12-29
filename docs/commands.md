# Commands

Each command of `honk`, with its options. `honk help COMMAND` shows the same on your computer, and
`honk --version` shows the version and the commit of the source. In the examples, `shop.honk` is the shop that
`honk demo shop.honk` makes.

Many commands also take the address of a server in the place of `DB`: `ssh://HOST` for [another computer](server.md#use-it-from-your-computer-over-ssh), and `unix:DIR` or `http://127.0.0.1:7600` for [this computer](server.md#use-it-on-the-same-computer).

One program at a time can have a database open. While the app, `honk mcp` or `honk serve` has it, other commands
stop with an error. Only the commands for [tokens and accounts](#serve-it) and `honk web` also work while the server
runs.

## Make a database

| Command | Effect |
| --- | --- |
| `honk new DB` | makes an empty database |
| `honk demo DB` | makes a database with about 100,000 records of a shop |

## Bring data in and out

| Command | Effect |
| --- | --- |
| `honk import DB FILE` | shows a recipe for the file, and changes nothing |
| `honk import DB FILE --yes` | imports with that recipe |
| `honk import DB FILE --recipe RECIPE` | imports with a recipe that you saved |
| `honk import DB FILE --into COLLECTION` | imports one table, and makes the collection when it does not exist |
| `honk export DB QUERY` | writes a collection or the result of a query |

An import is one change: it saves all records or none. These options work with `--into`:

| Option | Effect |
| --- | --- |
| `--tab TAB` | takes this tab of a file with several |
| `--step STEP` | cleans the data first, see [the steps](import.md) |
| `--link COLUMN=COLLECTION` | makes the column a link. With `COLLECTION.FIELD`, it has the values of that field and not ids |
| `--choice COLUMN` | makes the column a choice of the texts in the file |
| `--index COLUMN` | adds an index |
| `--update-by COLUMN` | changes the records with the same value in this column, and adds the others. An empty cell makes the field empty, but [never removes a file](import.md#a-column-with-files) |

When the file has a column that the collection does not have, the command shows it and asks if it can add a field. For a script, `--add-fields` says
yes to each new field, and `--roles-can-use` says yes when a role can use the collection. Both also work with `--yes` and `--recipe`.

A new field or collection can also have the name that a role needs whose rule does not work. The command names this role and what it can read and write
afterwards, and asks first. `--roles-can-use` says yes to this too.

An export goes to the standard output, or to a new file with `--output FILE`. The end of the file name selects the
format, or `--format` with `xlsx`, `csv`, `json` or `jsonl`. `--step` changes the data in the file, and not in the
database.

## Change records

```bash
honk write shop.honk 'update orders where id = 7 set status = "paid"'
```

The line is [an action](honkquery.md#change-records-by-hand): `insert`, `update` or `delete`. The command prints JSON. `ran` has the number
of changed records, and `change` is the number for `honk undo`. In `honk shell`, type the same line. It is saved at once.

| Option of `write` | Effect |
| --- | --- |
| `--dry-run` | shows the records before and after, and saves nothing |
| `--reason TEXT` | tells the others in the history why |
| `--yes` | does not ask before a change of all records, `where true`. A script needs it |

## Use the shell

`honk shell DB` stays open and runs each line that you type. `DB` is a file or the address of a server:

```text
honk> .create tasks title: string, required, state: choice [new, done] = new, due: date
made the collection tasks with 3 fields
honk> insert tasks { title: "Call Ada" }
1 record changed. To take it back, write: .undo 3
honk> tasks | where state = "new"
```

| Line | Effect |
| --- | --- |
| a [query](honkquery.md) | shows at most 100 rows |
| `insert`, `update` or `delete` | [changes records](#change-records) and saves at once |
| `.create NAME FIELD: TYPE, ...` | makes a collection |
| `.add COLLECTION FIELD: TYPE, ...` | adds fields to a collection |
| `.rename COLLECTION TO` | gives a collection [another name](fields.md#rename-a-field-or-a-collection) |
| `.rename COLLECTION.FIELD TO` | gives a field another name |
| `.schema` | shows the collections and their fields |
| `.open DB` | closes this database and opens another file or [server](server.md#use-it-on-the-same-computer) |
| `.new FILE` | makes a new database, closes this one and opens the new one |
| `.undo N` | takes back what the change N did to records. It cannot take back `.create`, `.add` or `.rename` |
| `.help`, `.quit` | shows this list, or leaves |

A field has the form in which `.schema` shows it. After the [type](fields.md) come `= VALUE` for the default of a new record, and
then `indexed`, `unique` or `required`, each after a comma. `.create` and `.add` do not know automatic numbers and calculated fields.

`.add` and `.create` ask when a role gets something new, and `.rename` always asks. No command removes a collection or a field.

`.open` and `.new` take the options of the command after the name, such as `.open ssh://HOST --token-file FILE`. They work only at a
terminal. Each server asks for the password of your [key ring](users.md#your-key-ring) or for its token. When the other database does not open, the shell ends. A server has one database, so `.new` works only
while a file is open.

With a file, you can do everything. With a server, [your role](users.md#rights) decides: `read` only shows data, and `write` can also change
records and collections. The role of a database cannot use the lines that change something. The server checks this, and not the shell.

## Ask

| Command | Effect |
| --- | --- |
| `honk describe DB` | shows the collections, fields, links and indexes |
| `honk query DB QUERY` | runs one [query](honkquery.md) and prints JSON |
| `honk shell DB` | runs [the lines that you type](#use-the-shell) |
| `honk pattern PATTERN [TEXT...]` | explains a [pattern](honkquery.md#patterns) in words, and tries it on the texts. It changes nothing |

| Option of `query` | Effect |
| --- | --- |
| `--max-rows N` | returns at most N rows |
| `--zone ZONE` | uses this time zone, such as `Europe/Berlin`, and not the one of the database |
| `--params JSON` | gives the [values](honkquery.md#parameters) for the names with `$` |
| `--role ROLE` | permits only what this role permits. Use it to try a role |
| `--user NAME` | is the result of `me()` in the role. Without it, the name is `agent` |

```bash
honk query shop.honk 'orders | where status = $status | agg count()' --params '{"status": "paid"}'
```

| Option of `pattern` | Effect |
| --- | --- |
| `--db FILE --field COLLECTION.FIELD` | tries the pattern on all values of this field, and shows the first 20 that do not fit |
| `--role ROLE`, `--user NAME` | tries it only on the records that the role can read, as in `query` |
| `--json` | prints JSON |

```bash
honk pattern '[^@ ]+@[^@ ]+' ada@example.com --db shop.honk --field customers.email
```

Write `--` before a text that starts with `-`. The exit code is 1 when a text or a value does not fit.

## Rules of the database

Without a name, each command shows what exists. With a name and a rule, it sets one. `--remove` removes it.

| Command | Effect |
| --- | --- |
| `honk zone DB ZONE` | sets the time zone |
| `honk trigger DB COLLECTION NAME RULE` | writes something after a write, in the same change |
| `honk schedule DB NAME RULE` | does something at a time. Only `honk serve` runs it. `--run` runs it now |
| `honk role DB NAME RULE` | permits only some collections and records |

[HonkQuery](honkquery.md) describes the rules of triggers and scheduled actions, and
[the server](server.md#tokens) those of roles.

## Website content

[Website content](website.md) describes the types, drafts and versions. `read` and `write` print JSON.

| Command | Effect |
| --- | --- |
| `honk content create DB` | makes the collections |
| `honk content read DB ASK` | reads types, drafts, versions or pages, for example `'{"ask": "documents"}'` |
| `honk content write DB FILE` | saves a JSON list of changes. `-` is the standard input. `--dry-run` saves nothing, and `--reason TEXT` is for the history |
| `honk content publish DB --to FOLDER` | writes the published site to a folder. `--origin ADDRESS`, `--site-version ID` and `--max-size MB` change what it writes |

## Memory

[Memory](memory.md) describes the notes. `recall` and `remember` print JSON.

| Command | Effect |
| --- | --- |
| `honk memory remember DB TOPIC TEXT` | saves a note. The first one of the owner makes the collection `memories` |
| `honk memory recall DB WORDS` | finds notes. Without words, it shows the pinned and then the newest ones |
| `honk memory forget DB ID` | deletes a note. The history keeps it. With `--note-version N`, only when it still has this version |
| `honk memory create DB --name NAME` | makes the memory with another name |

| Option | Effect |
| --- | --- |
| `--about COLLECTION`, `--space SPACE` | the collection or the space of the note. Both `remember` and `recall` have them |
| `--also WORDS`, `--source TEXT`, `--pinned`, `--until TIME` | other parts of a new note |
| `--link ID` | a note that belongs to the new one. Up to 8 times |
| `--replaces VERSION` | replaces the note with this version |
| `--topic TOPIC`, `--from-others`, `--limit N` | for `recall`: one topic, also notes of clients with a role, and at most N notes |

## Add a field

| Command | Effect |
| --- | --- |
| `honk field add DB COLLECTION NAME TYPE` | adds a [field](fields.md#change-a-collection) to a collection that exists |

| Option | Effect |
| --- | --- |
| `--fill VALUE` | gives this value to the records that are there. The command tries it first, and shows their number |
| `--default VALUE` | is the value of a new record without this field |
| `--required`, `--unique`, `--indexed` | set the rules of the field |
| `--roles-can-use` | does not ask when a role can use the collection, or works again with the new field. It is for scripts |

```bash
honk field add shop.honk customers country string --fill DE --default DE --required
```

## Rename a field or a collection

| Command | Effect |
| --- | --- |
| `honk field rename DB COLLECTION FIELD TO` | gives a field [another name](fields.md#rename-a-field-or-a-collection) |
| `honk collection rename DB COLLECTION TO` | gives a collection another name |

The command tries the rename first. It shows the rules that change and what keeps the old name, and then asks. After the first rename in a file, older
versions cannot open it, so make a backup before it.

| Option | Effect |
| --- | --- |
| `--yes` | does not ask. It is for scripts |
| `--reuse-name` | permits a new name that something else had before. A program that still uses this name then gets the wrong data |

```text
honk field rename shop.honk customers email mail
```

## Large changes of the schema

| Command | Effect |
| --- | --- |
| `honk schema apply DB --file FILE` | makes the changes in a JSON file, for example a new index of a very large collection |

The file has the same form as the body of [`/v1/write`](api/README.md#writes):

```json
{"changes": [{"op": "create_index", "collection": "orders", "field": "status"}]}
```

All changes are saved, or none. A new index needs about its size in memory until it is saved. Stop the server and the app
first, because no other program can use the database until the command ends.

## History

| Command | Effect |
| --- | --- |
| `honk history DB` | shows the last 50 changes. `--limit N` shows another number, at most 1000 |
| `honk history DB COLLECTION ID` | shows the changes of one record |
| `honk history DB --change N` | shows the records of one change |
| `honk history DB --keep DAYS` | keeps the history for this number of days, or `forever` |
| `honk undo DB CHANGE` | takes one change back, as a new change. It never removes a field, and says so when the change also changed the schema |
| `honk purge DB COLLECTION ID` | removes a record, and its earlier states from the history. `honk upgrade` must follow |

`honk undo` also takes back a change that is [too large for the server](limits.md#a-large-undo). Stop the server first.

Nobody can undo a purge. `--keep none` stops the history and removes all of it, and nobody can undo that either. After each
of them, parts of removed values can remain in the file until you run `honk upgrade`. Then make a new backup and check it with
`honk check`, and then delete the older copies, including the `.before-upgrade` file and older backups. But keep a
damaged file, also one that is now `.before-restore`, while newer data can be only in it: see [Erase data for ever](after-purge.md).

## Files in records

```bash
honk file put shop.honk bills 7 scan invoice.pdf
```

```bash
honk file get shop.honk bills 7 scan copy.pdf
```

The record must exist and have a field of the type `file`. The demo has none, so these two need a database of your own.
`get` writes only to a new file. `put` takes the name and the media type from the file, or from `--name` and `--type`.

## Keep it safe

| Command | Effect |
| --- | --- |
| `honk check DB` | reads the complete file and reports damage |
| `honk backup DB TO` | copies the database to a new file, and checks the copy |
| `honk restore BACKUP DB` | checks a backup and makes a database from it. `--replace` keeps the old one as `DB.before-restore` |
| `honk upgrade DB` | writes the file again in the newest format, and as small as possible. The old one stays as `DB.before-upgrade`. `honk compact DB` is the same command |
| `honk repair DB` | shows the rules of an earlier version that this one refuses, and changes nothing |
| `honk repair DB --remove` | removes these rules, and changes no record. The old file stays as `DB.before-repair` |
| `honk key new`, `honk key set`, `honk key remove` | see [Encryption](encryption.md), which is experimental |

Use `repair` only when a database does not open because an expression has too many levels. The error then names the
command. `repair` prints the complete text of each rule, so you can write it again in a simpler form.

For an encrypted database, each command takes `--key-file FILE` or `--password-file FILE`. The variable
`HONK_KEY_FILE` can also name the key file. No option takes the password itself, because other programs could read
it.

## Read the documents

| Command | Effect |
| --- | --- |
| `honk docs` | lists the pages of the documents of this version |
| `honk docs ADDRESS` | prints a page, such as `limits`, or one section, such as `query-guide#follow-a-link` |
| `honk docs --search WORDS` | shows the sections with these words, and the address of each |

They need no network and no database. An agent cites these addresses when it answers a question about HonkDB, so
you can read the section and compare. `--json` prints what the agent gets.

## Serve it

| Command | Effect |
| --- | --- |
| `honk mcp DB` | serves the database to one agent on this computer. The agent can only read |
| `honk serve DB` | serves it to many clients, on `127.0.0.1:7600` |
| `honk user setup DB` | makes the first admin, and prints a one-time password for this person. See [People and apps](users.md) |
| `honk user add DB NAME` | adds an app, and prints its token one time. It can only read, and ends after 90 days. `--role` and `--knowledge` give more rights |
| `honk user add DB NAME --person` | adds a person, and prints a one-time password |
| `honk user list DB` | shows the names, rights, last days, computers and last use, and not the tokens |
| `honk user change DB NAME` | changes the role, the right to the notes or the last day |
| `honk user token DB NAME` | prints a new token for an app. The old one stops |
| `honk user invite DB NAME` | prints a one-time password for another computer of a person. `--end-others` stops the computers of now |
| `honk user forget DB NAME COMPUTER` | removes one computer of a person |
| `honk user remove DB NAME` | removes a person or an app. The server refuses it from the next request |
| `honk user publish DB NAME` | permits this user to publish live views. `--off` takes the right away and stops its views |
| `honk login add ADDRESS --server-cert FILE` | joins a database with a one-time password, and saves the keys in [your key ring](users.md#your-key-ring). `unix:DIR` needs no certificate |
| `honk login list` | shows the databases in your key ring |
| `honk login remove ADDRESS` | removes the keys for a database from this computer |
| `honk login certificate ADDRESS --server-cert FILE` | uses the new certificate of a server |
| `honk login renew` | makes new keys at all databases of the key ring. The old ones stop |
| `honk login password` | changes the password of the key ring, and makes new keys |
| `honk connection add NAME` | connects to a server one time and [saves the connection](server.md#save-a-connection), with its token. The desktop app and the web interface show it too |
| `honk connection list` | shows the saved connections, and [where each database is](server.md#where-a-database-is). With `--json`, one JSON object for each |
| `honk connection open NAME` | opens one, as `honk shell saved:NAME` does. `saved:NAME` works in each command that takes `ssh://HOST` |
| `honk connection remove NAME` | removes one from the list, with its token. The database keeps its data |
| `honk web-view` | opens the start page with your [saved connections](web.md#your-saved-connections) in the browser |
| `honk web-view DB` | opens the Web view of a database, in the browser of this computer, without a server and an account. No other program can use the database until you stop it with Ctrl-C |
| `honk web-view DB DB ...` | opens [several databases](web.md#open-several-databases), each in its own page, with one sign-in for all |
| `honk web-view ssh://HOST` | opens the database of a server on [another computer](web.md#open-a-database-on-another-computer) in the browser of this one. After `honk login add`, the browser asks for the password of your key ring and not for a token. `unix:DIR` and `https://127.0.0.1:7600` work then too |
| `honk web DB --socket DIR` | gives people a web page for a database that `honk serve DB --socket DIR` has open. Only for browsers on this computer, on port 7700 |
| `honk web DB --server ADDRESS --server-cert FILE` | the same, for a server that uses TLS and not a socket |
| `honk web-account add DB NAME` | adds a person and asks for the password. The person can only read, and the account ends after 365 days |
| `honk web-account list DB` | shows the names |
| `honk web-account remove DB NAME` | removes the person and the token of this person |
| `honk frames start` | shows the published plots to the pages of a website on this computer |
| `honk frames publish NAME` | checks a prepared plot, shows it, asks, and publishes it. [Live frames](frames.md) has the other commands |
| `honk views serve --from DIR` | sends the finished pages of live views to readers, on `127.0.0.1:7720`. It has no way to the database |
| `honk views list DB` | shows the [live views](live-views.md) of a database |
| `honk views stop DB ID` | stops one. Its page is gone within some seconds, also while a server runs |
| `honk views remove DB ID` | stops one and forgets it |

With `--allow-writes`, the agent of `honk mcp` can also add, change and delete records. `--role` and `--user` work as
in `query`.

`--listen 127.0.0.1:PORT` selects another port, and `--tls-cert` with `--tls-key`
turns TLS on for the browser. Do not use it without `--tls-cert` on a computer that other people use. `web-account add`
takes `--role`, `--days`, and `--from FILE` for a password in a file. [The web app](web.md) describes all of this.

Do not print a token on the screen. [The server](server.md#tokens) shows how to write it to a private file, and
describes `serve`. [Configuration](configuration.md) has its options and all other settings.

## Result

The exit code is 0 when the command did its work, 1 after an error, and 2 when the command itself is wrong.
`honk pattern` also gives 1 when something does not fit. An answer
goes to the standard output, and a message about an error to the standard error. `honk query` is different: its
error is JSON on the standard output, see [Errors](query-reference.md#errors).
