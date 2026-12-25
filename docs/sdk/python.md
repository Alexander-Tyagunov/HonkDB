# Python

The Python client lets a Python program use a database through `lobster serve`. It sends queries and writes, saves and
reads files, and shows the history. It has a normal and an async interface, and uses only the standard library of
Python.

**There is no release yet**, and nothing is on PyPI, so this page has no command to install it. The names in the client
can change until then.

The client has its own repository, [lobsterdb-python](https://github.com/Alexander-Tyagunov/lobsterdb-python). Its
[guide](https://github.com/Alexander-Tyagunov/lobsterdb-python/blob/main/docs/guide.md) has the detailed documents, with
examples. The repository is private until the release, so you need access to open these links.

The client needs a server that has version 1 of the [API](../api/README.md) and sends the header
`Lobster-Request-Check` back. LobsterDB 0.2.0 does this. Only some builds with the number 0.1.0 do it, and the client
refuses the answers of the others. The tests of the client ran with a build of 0.2.0.

## Python version

The client needs Python 3.11 or later. Its tests ran on macOS with a version of each line from 3.11 to 3.15, and not yet
on Linux or Windows. The client uses the TLS of your Python, so the security fixes of Python and OpenSSL protect it too.
Use the newest patch of your line. The client does not check this, so look at the version yourself:

```bash
python3 --version
```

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
- Many threads can share one normal client. Use an async client in one event loop. Close each client at the end of the
  program.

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
  anything else outside of the database. The client refuses an async function, also in the async client.
- Name each field that the function uses. `edit` does not notice a change of another field.
- After the 5th run without success, you get an error, and nothing is saved.
- All runs together have the time limit of one call. This is 45 s, unless you set another one.
- When no answer to the write arrives, `edit` stops and does not run the function again. The change can be saved or not,
  so look at the data first.

The [guide](https://github.com/Alexander-Tyagunov/lobsterdb-python/blob/main/docs/guide.md#change-a-record) has an
example and all rules. `edit` uses `expected`, which is still a
[draft in the API](../parallel-use.md#two-people-change-the-same-record).

## Queries and writes

- Give each value as a [parameter](../lobsterquery.md#parameters), and never put it into the text of the query.
- `Decimal` keeps each digit of an amount. A `float` does not, so do not use it for money.
- By default, the client never sends a write again. After a broken connection, a write can be saved or not, and the
  client has an error of its own for this. Look at the data before you send the write again.
