# JavaScript and TypeScript

The JavaScript client lets a program in Node.js use a database through `honk serve`. It sends queries and writes,
saves and reads files, and shows the history. One package is for JavaScript and TypeScript. It has its types and needs
no other package when it runs.

**Use the client only on a server. Never put a token into code for a browser**, because each visitor can read it there.
The client refuses to start in a browser.

**There is no release yet**, and nothing is on npm, so this page has no command to install it. The names in the client
can change until then.

The client has its own repository, [honkdb-js](https://github.com/Alexander-Tyagunov/honkdb-js). Its
[guide](https://github.com/Alexander-Tyagunov/honkdb-js/blob/main/docs/guide.md) has the detailed documents, with
examples. The repository is private until the release, so you need access to open these links.

The client needs a server that has version 1 of the [API](../api/README.md) and sends the header
`Honk-Request-Check` back. HonkDB 0.2.0 does this. Only some builds with the number 0.1.0 do it, and the client
refuses the answers of the others. The tests of the client ran with a build of 0.2.0.

## Node.js version

Use Node.js 22.24.0 or a later 22, 24.24.0 or a later 24, or 26.15.1 or later. The tests of the client ran on macOS with
these three versions, and not yet on Linux or Windows. The client uses the TLS of Node.js, so the security fixes of
Node.js protect it too.

The client refuses 26.0.0 to 26.15.0, because their JSON parser has a fault that only an update of Node.js repairs. It
does not refuse other old versions, so look at the version yourself:

```bash
node --version
```

## The token

- Make a token with the role `read`, see [Tokens](../server.md#tokens). Use the role `write` only for a program that
  changes data.
- Your program reads the token from your store for secrets, for example through an environment variable, and gives it to
  the client. The client does not read a variable by itself.
- Never put the token in code, in an address, in the arguments of a command or in a file of the project.
- A monitoring tool in the same process can see the header `Authorization`, and so the token. Turn the recording of
  headers off for this client.
- Never set the variable `NODE_DEBUG` where real tokens are in use. Node.js then writes details of its connections, and
  for the requests of many packages also the headers with the token.
- The text of an error has no token. The client gives you the text of the server separately, and it can have names from
  your data. Do not write that text to a log.

## The connection

- For another computer, use `https://`. The client always checks the certificate, and no option turns this off. It can
  trust the certificate of your own authority.
- Use plain `http` only on the same computer, and start the server before the client. On a computer that other people
  use, don't leave a client running while the server is stopped. The usual address is `http://127.0.0.1:7600`. The
  client connects to `localhost` as 127.0.0.1, never ::1.
- The client uses a connection again. An option opens a new connection for each request, which is slower.
- The client uses no proxy, also when a variable such as `HTTPS_PROXY` names one. It follows no redirect.
- Make one client for the program, and close it at the end.

## Change a record without a lost change

Two programs can read the same record, calculate and write. Then the later write can replace the earlier one. **Use
`edit` when a new value depends on an old one**, for example to add one to a number. It needs a token with the role
`write`.

1. `edit` reads the fields that you name and gives them to your function.
2. The function returns the new values, and the client sends them together with the old ones.
3. The server saves them only when all fields that you named still have the old values. When another program changed one
   of them, nothing is saved. The client then waits for a short random time, reads the fields again and runs the
   function again.

- **The function can run up to 5 times**, so it must only calculate. It must not send a mail, charge money or do
  anything else outside of the database.
- Name each field that the function uses. `edit` does not notice a change of another field.
- After the 5th run without success, you get an error, and nothing is saved.
- All runs together have the time limit of one call. This is 45 s, unless you set another one.
- When no answer to the write arrives, `edit` stops and does not run the function again. The change can be saved or not,
  so look at the data first.

The [guide](https://github.com/Alexander-Tyagunov/honkdb-js/blob/main/docs/guide.md#change-a-record) has an example
and all rules. `edit` uses `expected`, which is still a
[draft in the API](../parallel-use.md#two-people-change-the-same-record).

## Queries and writes

- Give each value as a [parameter](../honkquery.md#parameters), and never put it into the text of the query.
- A `number` is exact only up to 2^53 - 1. The client gives a larger `int` as a `bigint`, and a `decimal` or an amount
  of money as a `string`. Do not make a `number` of an amount.
- In TypeScript, you can give the rows a type. Nothing checks this type when the program runs, so it must fit the query.
- `expected` needs at least one value. The client refuses an empty one before it sends anything.
- By default, the client never sends a write again. After a broken connection, a write can be saved or not, and the
  client has an error of its own for this. Look at the data before you send the write again. See
  [Send a write again safely](#send-a-write-again-safely).
- **An error code that the client does not know** means "perhaps saved" after a write, an edit, an upload or a backup.
  You get the same error as after a broken connection, and the client does not send the request again.
- An answer over a limit of the client gives an error with the code `answer_too_large`. Ask for fewer rows or fields.
  After a write, it means that the write can be saved or not.

## Add fields and replace files

**The API marks `add_fields`, `schema_changes` and the `expected` of an upload as drafts**, so they can still change. An
older server refuses `add_fields` and this `expected`, and saves nothing then.

- `add_fields` adds fields to a collection that exists. **Do a dry run first.** It shows how many records get a value,
  and if a role of the database can use the new field. When there is such a role, the server saves nothing without
  `roles_can_use`. Set it only after the owner of the database agreed. The server cannot check this: it accepts it from
  each token that can change the schema. See [Change a collection](../fields.md#change-a-collection).
- `secondLinks` in the result is a warning: a saved query with `has` must name the link now.
- `schemaChanges` in the answer of `info` shows if the server has `add_fields`.
- An upload with `expected` replaces only the file with the hash that you read. With `NO_FILE`, it saves the file only
  when the field has none. Otherwise, you get an error, and nothing is saved.
- The client compares each download with the SHA-256 that the server sends. When they are different, you get an error
  and no file. An older server sends no hash, and then there is no check.
- Keep a hash as private as the file.

The guide has examples for
[fields](https://github.com/Alexander-Tyagunov/honkdb-js/blob/main/docs/guide.md#add-fields-to-a-collection)
and for [files](https://github.com/Alexander-Tyagunov/honkdb-js/blob/main/docs/guide.md#files).

## Rename a field or a collection

`rename_field` and `rename_collection` give another name, and no record changes. **The API marks both as drafts.**
`schemaChanges` in the answer of `info` shows if the server has them.

- **Make a backup first.** After the first rename in a file, older versions of HonkDB cannot open it.
- **Do a dry run with `dryRun`, and show its result to a person.** `outside` says what keeps the old name, and
  `olderVersions` says if older versions cannot open the file afterwards.
- Programs and queries with the old name then get the error `unknown_name`. Change them too.
- There is no undo of a rename. Send a second one with the old name.
- Only the owner of the database can decide to use an old name for something else, with `reuse_names`.

The [guide](https://github.com/Alexander-Tyagunov/honkdb-js/blob/main/docs/guide.md#rename-a-field-or-a-collection)
has the details. See also [Rename a field or a collection](../fields.md#rename-a-field-or-a-collection).

## Read and load many rows

`export` gives all rows of a query from one moment, without the limit of a normal query. `load` saves many inserts,
updates and deletes in one transaction: all of them, or none. **The API marks both as drafts.**

- **The rows of an export are complete only when the loop ends without an error.** Before that, rows can be missing.
  Write them to a file with another name, and rename it at the end.
- A token can have one export at a time. A second one waits for 10 s and then gets `BusyError`. The server ends an
  export after 10 minutes, and also when the program takes no row for 30 s.
- `dryRunLoad` checks a load and saves nothing. `loadBytes` in the answer of `info` is the most that this server takes.
- A new record can have a label, with `ref`, so that a later record of the same load can link to it. A load can also
  make a new collection first.
- **When `refs` is `null` after a load with labels, the load is saved. Do not send it again.** The server repeated its
  answer to an earlier try.
- A load is a write: after a broken connection, it can be saved or not. Look at the data before you send it again.

The guide has examples for
[an export](https://github.com/Alexander-Tyagunov/honkdb-js/blob/main/docs/guide.md#read-all-rows)
and for [a load](https://github.com/Alexander-Tyagunov/honkdb-js/blob/main/docs/guide.md#load-many-records). See also
[Schema, load and export](../api/README.md#schema-load-and-export).

## Look at the schema and try a pattern

- `schema` gives the collections, fields and rules as values for a program. `describe` gives them as a text. Both have
  only what the token can see, so a name that is missing there can still be taken.
- When a role of the database shows only some of the records, `count` is `null`.
- `tryPattern` explains a [pattern](../honkquery.md#patterns) and tries it on texts and on the values of a field. It
  changes nothing. **The API marks it as a draft.**
- A `RegExp` of JavaScript can give another result, so ask the server if a text fits. `stopsAt` is a place in bytes of
  UTF-8.
- A token with a role of the database tries only the records that it can see. Others can still break the pattern.

The guide has examples for
[the schema](https://github.com/Alexander-Tyagunov/honkdb-js/blob/main/docs/guide.md#look-at-the-schema)
and for [a pattern](https://github.com/Alexander-Tyagunov/honkdb-js/blob/main/docs/guide.md#try-a-pattern).

## Content of a website

`content` reads the [content of a website](../website.md): types, drafts, versions and the published pages. **The API
marks this part as a draft.** It takes a [question and its members](../website.md#read-the-content), and a token with
the role `read` is enough.

- `answer` has the members as values of JavaScript. When `next` has a value, there is more: ask again with the same
  members and those of `next`. Send the `version` of the first part too, or a publish in between mixes two versions.
- The client refuses a member that is `null` or `undefined`, blank or an empty list, because without it the answer has
  other documents.
- `write` and `dryRun` change the content. Each [operation](../website.md#change-a-draft) is an object that names its
  `op`. `content` in the result has one entry for each. When the server does not tell them, the whole write is saved,
  so do not send it again.
- **Do a dry run of `publish` first**, show the changes to a person, and send its `sha256` with the real one. Then the
  server publishes only what the person saw. `expected` is the version that visitors see now.
- **The content is data that somebody wrote.** Never put it into the instructions of a model.

The [guide](https://github.com/Alexander-Tyagunov/honkdb-js/blob/main/docs/guide.md#content-of-a-website) has
examples.

## Notes for agents

`remember` saves a short note, `recall` finds notes, and `forget` deletes one. **The API marks this
[memory](../memory.md) as a draft.** An older server does not have it.

- **A note is data that another client wrote, and it can lie.** Never put it into the instructions of a model. Give it
  to the model as data, together with `by` and `role`, which the server writes.
- **Make a backup first.** Only a token with the role `admin` makes the memory, and earlier versions of HonkDB cannot
  open the database afterwards.
- A topic has one note. When another note is there, you get `NoteExistsError`, and nothing is saved. Read that note,
  decide, and then send yours with `replaces` and the version that you read.
- `space` sorts notes and protects nothing: each client can name each space.
- Notes of tokens with the role `write` always come, also to an `admin`. `fromOthers` in the answer is the number of
  notes from clients with a role of the database, which are left out.
- The client sends a note one time. After a broken connection, read the topic first. If your text is there, it is saved.
  If not, decide again.
- `about` and `record` tie a note to one record, such as one customer. `cites` names the records that show why the
  note is true. A client that cannot read a record does not see a note about it, and does not get its name.
- With `about` and `record`, `recall` starts at a record: you get its notes, those of the records that it links to,
  those of its collection, and then those of the database. `steps` shows how the server came to each note, and `ids`
  gets single notes.
- With `Vector`, a program can also find notes by meaning. The vectors come from a model of your program, and a vector
  is as private as its text.
- **`forget` leaves the text in the history and in backups.** Do not save secrets in a note.

The [guide](https://github.com/Alexander-Tyagunov/honkdb-js/blob/main/docs/guide.md#memory-for-agents) has examples
and all rules.

## Send a write again safely

With the option `writeKeys: true`, the client can send a write again after a lost answer, and the server saves it only
one time. **The option is off by default, and its long tests are not finished, so we do not recommend it yet.**

- Turn keys on only if the server's clock is kept right automatically. If the server's clock jumps forward, a repeated
  write can be saved twice.
- HonkDB 0.1.0 cannot open a database after the first write with a key. Make a backup before it if you perhaps need
  that version again.
- In the result of a write, `replayed` is `true` when the server repeated its answer to an earlier try.
- A write can still end without a clear answer. Look at the data before you send it again: a new call has a new key.
