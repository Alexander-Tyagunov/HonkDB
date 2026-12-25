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

## Queries and writes

- Give each value as a [parameter](../lobsterquery.md#parameters), and never put it into the text of the query.
- The type `Decimal` of the client keeps each digit of an amount, but it does not calculate. An `f64` does not keep each
  digit, so do not use it for money.
- By default, the client never sends a write again. After a broken connection, a write can be saved or not, and the
  client has an error of its own for this. Look at the data before you send the write again.
