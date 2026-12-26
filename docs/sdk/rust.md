# Rust

The Rust client lets a Rust program use a database through `lobster serve`. It sends queries and writes, saves and reads
files, and shows the history. Its crate is `lobsterdb`. The crate `lobster-core` is another thing: it opens the file of
a database itself, without a server. Use the client when several programs or computers share the data.

**There is no release yet**, and the crate is not on crates.io, so this page has no command to install it. The names in
the client can change until then.

The client has its own repository, [lobsterdb-rust](https://github.com/Alexander-Tyagunov/lobsterdb-rust). Its
[guide](https://github.com/Alexander-Tyagunov/lobsterdb-rust/blob/main/docs/guide.md) has the detailed documents, with
examples. The repository is private until the release, so you need access to open these links.

The client needs LobsterDB 0.2.0 or later, which is not released yet. The server must have version 1 of the
[API](../api/README.md) and send the header `Lobster-Request-Check` back. Some builds with the number 0.1.0 do this too,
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

The [guide](https://github.com/Alexander-Tyagunov/lobsterdb-rust/blob/main/docs/guide.md#change-a-record) has an example
and all rules. `edit` uses `expected`, which is still a
[draft in the API](../parallel-use.md#two-people-change-the-same-record).

## Queries and writes

- Give each value as a [parameter](../lobsterquery.md#parameters), and never put it into the text of the query.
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
[fields](https://github.com/Alexander-Tyagunov/lobsterdb-rust/blob/main/docs/guide.md#add-fields-to-a-collection)
and for [files](https://github.com/Alexander-Tyagunov/lobsterdb-rust/blob/main/docs/guide.md#files).

## Rename a field or a collection

`Change::rename_field` and `Change::rename_collection` give another name, and no record changes. **The API marks both as
drafts.** `schema_changes` in the answer of `info` shows if the server has them.

- **Make a backup first.** After the first rename in a file, older versions of LobsterDB cannot open it.
- **Do a dry run with `dry_run`, and show its result to a person.** `outside` says what keeps the old name, and
  `older_versions` says if older versions cannot open the file afterwards.
- Programs and queries with the old name then get the error `unknown_name`. Change them too.
- There is no undo of a rename. Send a second one with the old name.
- Only the owner of the database can decide to use an old name for something else, with `Change::reuse_names`.

The [guide](https://github.com/Alexander-Tyagunov/lobsterdb-rust/blob/main/docs/guide.md#rename-a-field-or-a-collection)
has the details. See also [Rename a field or a collection](../fields.md#rename-a-field-or-a-collection).

## Send a write again safely

With the option `Options::write_keys(true)`, the client can send a write again after a lost answer, and the server saves
it only one time. **The option is off by default, and its long tests are not finished, so we do not recommend it yet.**

- Turn keys on only if the server's clock is kept right automatically. If the server's clock jumps forward, a repeated
  write can be saved twice.
- LobsterDB 0.1.0 cannot open a database after the first write with a key. Make a backup before it if you perhaps need
  that version again.
- In the result of a write, `replayed` is `true` when the server repeated its answer to an earlier try.
- A write can still end without a clear answer. Look at the data before you send it again: a new call has a new key.
