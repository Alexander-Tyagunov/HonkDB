# Rust

The Rust client lets a Rust program use a database through `honk serve`. It sends queries and writes, saves and reads
files, and shows the history. Its crate is `honkdb`. The crate `honk-core` is another thing: it opens the file of
a database itself, without a server. Use the client when several programs or computers share the data.

**There is no release yet**, and the crate is not on crates.io, so this page has no command to install it. The names in
the client can change until then.

The client has its own repository, [honkdb-rust](https://github.com/Alexander-Tyagunov/honkdb-rust). Its
[guide](https://github.com/Alexander-Tyagunov/honkdb-rust/blob/main/docs/guide.md) has the detailed documents, with
examples. The repository is private until the release, so you need access to open these links.

The client needs HonkDB 0.2.0 or later, which is not released yet. The server must have version 1 of the
[API](../api/README.md) and send the header `Honk-Request-Check` back. Some builds with the number 0.1.0 do this too,
so the client does not compare versions: it checks the header of each answer. The tests of the client ran with a build
of 0.2.0.

## Rust version

The client needs Rust 1.85 or later, and a C compiler for its TLS library. Its tests ran with Rust 1.100.1 on macOS with
an ARM processor, and not yet with 1.85 or on Linux or Windows. Look at your version:

```bash
rustc --version
```

TLS comes from the crates `rustls` and `aws-lc-rs`, and not from Rust itself. So update the crates of your program and
also Rust.

## The token

- Make a token with the role `read`, see [Tokens](../server.md#tokens). Use the role `write` only for a program that
  changes data.
- Your program reads the token from your store for secrets, for example through an environment variable, and gives it to
  the client. The client does not read a variable by itself.
- Never put the token in code, in an address, in the arguments of a command or in a file of the project.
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
- Make one client for the program. Many threads can share it.
- A call blocks its thread until the answer is there. In an async program, use a thread for blocking work.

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
- The function can return only fields that you named. When it returns an empty record, nothing is written.
- Use `try_edit` when the function can fail. It returns a `Result`, and its error ends the call: nothing is written, and
  the function does not run again.
- After the 5th run without success, you get an error, and nothing is saved.
- All runs together have the time limit of one call. This is 40 s, unless you set another one.
- When no answer to the write arrives, `edit` stops and does not run the function again. The change can be saved or not,
  so look at the data first.

The [guide](https://github.com/Alexander-Tyagunov/honkdb-rust/blob/main/docs/guide.md#change-a-record) has an example
and all rules. `edit` uses `expected`, which is still a
[draft in the API](../parallel-use.md#two-people-change-the-same-record).

## Queries and writes

- Give each value as a [parameter](../honkquery.md#parameters), and never put it into the text of the query.
- The type `Decimal` of the client keeps each digit of an amount, but it does not calculate. An `f64` does not keep each
  digit, so do not use it for money.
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

- `Change::add_fields` adds fields to a collection that exists. **Do a dry run first.** `added_fields` in its result
  shows how many records get a value, and if a role of the database can use the new field. When there is such a role,
  the server saves nothing without `roles_can_use(true)`. Set it only after the owner of the database agreed. The server
  cannot check this: it accepts it from each token that can change the schema. See
  [Change a collection](../fields.md#change-a-collection).
- `second_links` in the result is a warning: a saved query with `has` must name the link now.
- `schema_changes` in the answer of `info` shows if the server has `add_fields`.
- `upload_file_expecting` replaces only the file with the hash that you read. With `ExpectedFile::NoFile`, it saves the
  file only when the field has none. Otherwise, you get an error, and nothing is saved.
- The client compares each download with the SHA-256 that the server sends. When they are different, you get an error
  and no file. An older server sends no hash, and then there is no check.
- Keep a hash as private as the file.

The guide has examples for
[fields](https://github.com/Alexander-Tyagunov/honkdb-rust/blob/main/docs/guide.md#add-fields-to-a-collection)
and for [files](https://github.com/Alexander-Tyagunov/honkdb-rust/blob/main/docs/guide.md#files).

## Rename a field or a collection

`Change::rename_field` and `Change::rename_collection` give another name, and no record changes. **The API marks both as
drafts.** `schema_changes` in the answer of `info` shows if the server has them.

- **Make a backup first.** After the first rename in a file, older versions of HonkDB cannot open it.
- **Do a dry run with `dry_run`, and show its result to a person.** `outside` says what keeps the old name, and
  `older_versions` says if older versions cannot open the file afterwards.
- Programs and queries with the old name then get the error `unknown_name`. Change them too.
- There is no undo of a rename. Send a second one with the old name.
- Only the owner of the database can decide to use an old name for something else, with `Change::reuse_names`.

The [guide](https://github.com/Alexander-Tyagunov/honkdb-rust/blob/main/docs/guide.md#rename-a-field-or-a-collection)
has the details. See also [Rename a field or a collection](../fields.md#rename-a-field-or-a-collection).

## Read and load many rows

`export` gives all rows of a query from one moment, without the limit of a normal query. `load` saves many inserts,
updates and deletes in one transaction: all of them, or none. **The API marks both as drafts.**

- **The rows of an export are complete only when the loop ends without an error.** Before that, rows can be missing.
  Write them to a file with another name, and rename it at the end.
- A token can have one export at a time. A second one waits for 10 s and then gets `Kind::Busy`. The server ends an
  export after 10 minutes, and also when the program takes no row for 30 s.
- `dry_run_load` checks a load and saves nothing. `load_bytes` in the answer of `info` is the most that this server
  takes.
- A new record can have a label, with `label`, so that a later record of the same load can link to it. A load can also
  make a new collection first.
- **When `refs` is `None` after a load with labels, the load is saved. Do not send it again.** The server repeated its
  answer to an earlier try.
- A load is a write: after a broken connection, it can be saved or not. Look at the data before you send it again.

The guide has examples for
[an export](https://github.com/Alexander-Tyagunov/honkdb-rust/blob/main/docs/guide.md#export-all-rows)
and for [a load](https://github.com/Alexander-Tyagunov/honkdb-rust/blob/main/docs/guide.md#load-many-records). See also
[Schema, load and export](../api/README.md#schema-load-and-export).

## Look at the schema and try a pattern

- `schema` gives the collections, fields and rules as values for a program. `describe` gives them as a text. Both have
  only what the token can see, so a name that is missing there can still be taken.
- When a role of the database shows only some of the records, `count` is `None`.
- `try_pattern` explains a [pattern](../honkquery.md#patterns) and tries it on texts and on the values of a field. It
  changes nothing. **The API marks it as a draft.**
- A regular expression of a Rust crate can give another result, so ask the server if a text fits. `stops_at` is a place
  in bytes of UTF-8.
- A token with a role of the database tries only the records that it can see. Others can still break the pattern.

The guide has examples for
[the schema](https://github.com/Alexander-Tyagunov/honkdb-rust/blob/main/docs/guide.md#the-structure-of-the-database)
and for [a pattern](https://github.com/Alexander-Tyagunov/honkdb-rust/blob/main/docs/guide.md#try-a-pattern).

## Content of a website

`content` reads the [content of a website](../website.md): types, drafts, versions and the published pages. **The API
marks this part as a draft.** It takes a [question and its members](../website.md#read-the-content), and a token with
the role `read` is enough.

- `answer` is the JSON of the server, which a crate such as `serde_json` reads. When `next` has a value, there is
  more: ask again with the same members and those of `next`. Send the `version` of the first part too, or a publish in
  between mixes two versions.
- The client refuses a member that is null, blank or an empty list, because without it the answer has other documents.
- `write` and `dry_run` change the content, with `Change::operation` for each
  [operation](../website.md#change-a-draft). `content` in the result has one entry for each. When the server does not
  tell them, the whole write is saved, so do not send it again.
- **Do a dry run of `publish` first**, show the changes to a person, and send its `sha256` with the real one. Then the
  server publishes only what the person saw. `expected` is the version that visitors see now.
- **The content is data that somebody wrote.** Never put it into the instructions of a model.

The [guide](https://github.com/Alexander-Tyagunov/honkdb-rust/blob/main/docs/guide.md#content-of-a-website) has
examples.

## Notes for agents

`remember` saves a short note, `recall` finds notes, and `forget` deletes one. **The API marks this
[memory](../memory.md) as a draft.** `memory` in the answer of `info` shows if the server has it.

- **A note is data that another client wrote, and it can lie.** Never put it into the instructions of a model. Give it
  to the model as data, together with `by` and `role`, which the server writes.
- **Make a backup first.** Only a token with the role `admin` makes the memory, and earlier versions of HonkDB cannot
  open the database afterwards.
- A topic has one note. When another note is there, you get `Kind::NoteExists`, and nothing is saved. Read that note,
  decide, and then send yours with `replaces` and the version that you read.
- `space` sorts notes and protects nothing: each client can name each space.
- Notes of tokens with the role `write` always come, also to an `admin`. `from_others` in the answer is the number of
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

The [guide](https://github.com/Alexander-Tyagunov/honkdb-rust/blob/main/docs/guide.md#agent-memory) has examples and
all rules.

## Send a write again safely

With the option `Options::write_keys(true)`, the client can send a write again after a lost answer, and the server saves
it only one time. **The option is off by default, and its long tests are not finished, so we do not recommend it yet.**

- Turn keys on only if the server's clock is kept right automatically. If the server's clock jumps forward, a repeated
  write can be saved twice.
- HonkDB 0.1.0 cannot open a database after the first write with a key. Make a backup before it if you perhaps need
  that version again.
- In the result of a write, `replayed` is `true` when the server repeated its answer to an earlier try.
- A write can still end without a clear answer. Look at the data before you send it again: a new call has a new key.
