# Go

The Go client lets a Go program use a database through `lobster serve`. It sends queries and writes, saves and reads
files, and shows the history. It uses only the standard library of Go.

**There is no release yet**, so this page has no command to install it. The names in the client can change until then.

The client has its own repository, [lobsterdb-go](https://github.com/Alexander-Tyagunov/lobsterdb-go). Its
[guide](https://github.com/Alexander-Tyagunov/lobsterdb-go/blob/main/docs/guide.md) has the detailed documents, with
examples. The repository is private until the release, so you need access to open these links.

The client needs a server that has version 1 of the [API](../api/README.md) and sends the header
`Lobster-Request-Check` back. Use LobsterDB 0.2.0 or later. The tests of the client ran with a build of 0.2.0.

## Go version

Use Go 1.26.12 or a later 1.26, or Go 1.27.5 or later. The client uses the TLS and HTTP of Go, so the security fixes of
Go protect it too. Earlier versions have known vulnerabilities in packages that the client uses, see the
[list of Go](https://pkg.go.dev/vuln/). Go can build the client with 1.27.0 to 1.27.4 without a warning, so look at the
version yourself:

```bash
go version
```

## The token

- Make a token with the role `read`, see [Tokens](../server.md#tokens). Use the role `write` only for a program that
  changes data.
- Your program reads the token from your store for secrets, for example through an environment variable, and gives it to
  the client. The client does not read a variable by itself.
- Never put the token in code, in an address, in the arguments of a command or in a file of the project.
- The text of an error has no token. An error can also have the text of the server, with names from your data. Do not
  write that text to a log.

## The connection

- For another computer, use `https://`. The client always checks the certificate, and no option turns this off. It can
  trust the certificate of your own authority.
- Use plain `http` only on the same computer, and start the server before the client. On a computer that other people
  use, don't leave a client running while the server is stopped. The usual address is `http://127.0.0.1:7600`.
- The client uses no proxy, also when a variable such as `HTTPS_PROXY` names one. It follows no redirect.

## Change a record without a lost change

Two programs can read the same record, calculate and write. Then the later write can replace the earlier one. **Use
`Edit` when a new value depends on an old one**, for example to add one to a number. It needs a token with the role
`write`.

1. `Edit` reads the fields that you name and gives them to your function.
2. The function returns the new values, and the client sends them together with the old ones.
3. The server saves them only when all fields that you named still have the old values. When another program changed one
   of them, nothing is saved. The client then waits for a short random time, reads the fields again and runs the
   function again.

- **The function can run up to 5 times**, so it must only calculate. It must not send a mail, charge money or do
  anything else outside of the database.
- Name each field that the function uses. `Edit` does not notice a change of another field.
- After the 5th run without success, you get an error, and nothing is saved.
- All runs together have the time limit of one call. This is 40 s, unless you set another one.
- When no answer to the write arrives, `Edit` stops and does not run the function again. The change can be saved or not,
  so look at the data first.

The [guide](https://github.com/Alexander-Tyagunov/lobsterdb-go/blob/main/docs/guide.md#change-a-record) has an example
and all rules. `Edit` uses `expected`, which is still a
[draft in the API](../parallel-use.md#two-people-change-the-same-record).

## Queries and writes

- Give each value as a [parameter](../lobsterquery.md#parameters), and never put it into the text of the query.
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

- `AddFields` adds fields to a collection that exists. **Do a dry run first.** It shows how many records get a
  value, and if a role of the database can use the new field. When there is such a role, the server saves nothing
  without `RolesCanUse(true)`. Set it only after the owner of the database agreed. The server cannot check this: it
  accepts it from each token that can change the schema. See [Change a collection](../fields.md#change-a-collection).
- `SecondLinks` in the result is a warning: a saved query with `has` must name the link now.
- `SchemaChanges` in the answer of `Info` shows if the server has `add_fields`.
- `UploadFileExpecting` with `ExpectFile` replaces only the file with the hash that you read. With `ExpectNoFile`, it
  saves the file only when the field has none. Otherwise, you get an error, and nothing is saved.
- The client compares each download with the SHA-256 that the server sends. When they are different, you get an error
  and no file. An older server sends no hash, and then there is no check.
- Keep a hash as private as the file.

The guide has examples for
[fields](https://github.com/Alexander-Tyagunov/lobsterdb-go/blob/main/docs/guide.md#add-a-field)
and for [files](https://github.com/Alexander-Tyagunov/lobsterdb-go/blob/main/docs/guide.md#files).

## Rename a field or a collection

`RenameField` and `RenameCollection` give another name, and no record changes. **The API marks both as drafts.**
`SchemaChanges` in the answer of `Info` shows if the server has them.

- **Make a backup first.** After the first rename in a file, older versions of LobsterDB cannot open it.
- **Do a dry run with `DryRun`, and show its result to a person.** `Outside` says what keeps the old name, and
  `OlderVersions` says if older versions cannot open the file afterwards.
- Programs and queries with the old name then get the error `unknown_name`. Change them too.
- There is no undo of a rename. Send a second one with the old name.
- Only the owner of the database can decide to use an old name for something else, with `ReuseNames`.

The [guide](https://github.com/Alexander-Tyagunov/lobsterdb-go/blob/main/docs/guide.md#rename-a-field-or-a-collection)
has the details. See also [Rename a field or a collection](../fields.md#rename-a-field-or-a-collection).

## Send a write again safely

With the option `WithWriteKeys(true)`, the client can send a write again after a lost answer, and the server saves it
only one time. **The option is off by default, and its long tests are not finished, so we do not recommend it yet.**

- Turn keys on only if the server's clock is kept right automatically. If the server's clock jumps forward, a repeated
  write can be saved twice.
- LobsterDB 0.1.0 cannot open a database after the first write with a key. Make a backup before it if you perhaps need
  that version again.
- In the result of a write, `Replayed` is `true` when the server repeated its answer to an earlier try.
- A write can still end without a clear answer. Look at the data before you send it again: a new call has a new key.
