# Security

LobsterDB reads files, queries and imports that can come from an attacker. This document tells what
it protects, how we test that, and what stays your responsibility. No software is impenetrable, and
we do not claim that this one is.

## Report a problem

Open a private report with **Security > Report a vulnerability** on the GitHub page of this
repository. Please do not open a public issue. Add the file or the query that causes the problem.

## What an attacker can control

| Input | Threat | Protection |
| --- | --- | --- |
| A database file | Crash, endless loop, full memory, changed pages | The engine checks each page before it uses it: the kind, all cell bounds, the key order, the lists of ids, the free pages and the large values. It does not depend on the checksum, because an attacker can compute it. The schema follows the same rules as a new one, also the limits for the levels of an expression. |
| An encrypted file | Endless work to make the key, a wrong key, changed pages | At most 256 MiB, 16 passes and 16 lanes for the password. A wrong secret and a changed page in use give an error. The program refuses a secret for a file that is not encrypted, because somebody can have replaced it. |
| A query | Stack overflow, full memory, endless work | Limits for the length (64 KiB), the nesting (64), the levels of an expression (100), the operators (1000), the stages (100), the memory (1 GiB by default) and, when the caller sets it, the time. |
| An import file | Full memory, wrong data | At most 256 MiB, 1000 columns and 50 million cells. Only normal files. An import is one transaction. |
| An Excel file | Full memory from a small file, a fault in the reader | The import unpacks all parts first and throws them away: at most 2 GiB, and 256 MiB for the list of texts. At most 1 GiB of text in the cells. It runs no macro and no formula, and opens no link. A panic of the library at a damaged file becomes an error. |
| Exported data | A text that Excel runs as a formula | In CSV, a text that starts with `=`, `+`, `-` or `@` gets a `'` before it. In Excel, all texts have the type text. The file is only for its owner. The command never replaces a file, and the app only after the question of the system. |
| An agent over MCP | Unwanted changes, too much data | Read-only without `--allow-writes`, or without a token with the role `write`. At most 1000 rows, 40,000 bytes in an answer (a picture can have 4.7 MB), 256 MiB of memory and 30 seconds for each call. One client can make 10 calls a second, with bursts of up to 60, and use only a part of the places for queries. `lobster mcp` opens no network port. [docs/mcp.md](docs/mcp.md) has all limits. |
| An agent that writes | Wrong changes, hidden traces | The history shows each change with the name of the token and the values before it, and the owner can take it back. An agent cannot remove a part of the history without an `admin` token, and `lobster mcp` never lets it. |
| A trigger | Hidden or endless writes, a server that waits | It is LobsterQuery with writes to this database: no files, no network, no loop. It does not start itself. One write starts at most 8 of them, which change at most 10,000 records in 1 second with 64 MiB of memory. All triggers of one request have 5 seconds. Over a limit, nothing is saved. Only the owner or a token with the role `admin` can save one; `describe` shows all of them, and an answer lists those that ran. |
| A scheduled action | Writes that nobody sees, a server that waits | The same language as a trigger, and only the owner or a token with the role `admin` can save one. A run changes at most 100,000 records in 5 seconds with 64 MiB of memory, and saves nothing when it fails. The log, `/metrics` and the history show each run. |
| A client with a role of the database | Records that it must not see or change | See [roles](#roles). |
| A client of `lobster serve` | Use without permission, stolen tokens, a server that stops | See [the server](#the-server). |
| A file in a record | A program or a page that runs, a false name, a full disk | At most 25 MiB. The database never opens or shows the content. The server sends each file as a download of the type `application/octet-stream`, with `nosniff` and a policy that permits nothing. The app only saves a copy. A name cannot have a path, no marks that hide its real ending, and no invisible characters. |
| Text in a record | Prompt injection, control of the terminal | The server tells the agent that values are data and not instructions. Values are only in the results of tools, and a character that nobody sees is written as its code. The shell removes control characters. |

The workspace forbids `unsafe` code. The storage engine uses only the Rust standard library.
Release builds stop on an integer overflow. On Unix, only the owner can read a new database or
export. The app has no web view, does not use the network and never executes the content of a file.

## The server

`lobster serve` is the only part that uses the network. [docs/server.md](docs/server.md) has all limits.

- It listens on `127.0.0.1`, and takes the same port on `[::1]`, or it does not start. It also does not start when another program answers on that port. Another address needs TLS, or a flag that says what is wrong with it.
- A port on this computer does not tell a client who answers: when the server does not run, another user of the computer can take
  the port and get the token of a client. With `--socket DIR`, the server uses a Unix socket in a folder that only its user can open. It closes
  connections of other users, and a client can check the user of the server first.
- The limit of connections does not protect a port from programs on the same computer: they have more than one address, so they can
  take all connections of the port without a token. The port then gives no answer until they end. A socket has 64 connections that no port can take.
  Nobody has tested this with many addresses of other computers yet. Do that before you open a server to a network that you do not trust.
- Each request except `/healthz` and `/readyz` needs a token with a role. A token has 256 random
  bits, an end date, and only its SHA-256 is in a file. The server looks for the hash, so the time of
  an answer tells nothing about a token. A removed token stops at its next request. An address that
  sends many wrong tokens must wait, and the log has one line for many of them.
- TLS 1.2 and 1.3 come from `rustls` with `aws-lc-rs`. A client that supports it gets a key exchange
  that a quantum computer cannot break (X25519MLKEM768).
- HTTP/1.1 only, so attacks on the streams of HTTP/2 cannot occur. Requests from a web page (with an
  `Origin`) get an error, and so do requests for a host that the server does not know. This stops
  attacks through a browser, also when a page makes its own name point to this computer.
- Time, size, connections, queries, memory and the work of one write have limits, so one client cannot stop the others.
- Before a part of the server builds something from JSON, one pass counts its values and levels, and refuses a name
  that is two times in an object. `/v1`, `/mcp` and `lobster mcp` use the same pass. The server reserves memory
  for the number of values and for the bytes.
- A number in a `json` field has at most 1,000 digits and an exponent from -400 to 400. The server sends it back as it was written, and
  some JSON readers fail or need much memory at a larger one.
- Each token has only a share of the connections, the memory and the places for work, also while its
  request arrives slowly. One address can have at most half of the connections. Memory is reserved only for a client with a
  token, so a stranger cannot use it up.
- An error has the values of a request or a record only when the client asks for them with a header.
  It never has file names. The name of an uploaded file is not in an address, where a proxy logs it. The log has no token, query or value.
- A write with an `Idempotency-Key` runs once. The key belongs to one token, and nothing tells another token that it exists. Before the
  server repeats an answer, it checks the token and its right to each collection again, and a client with a role gets no id of a
  record that it cannot read now. The file has only hashes of the token and the key, no value of a record in the answer, and an
  HMAC-SHA256 of the request with the key as its secret. This holds only for a random key: somebody with the file can test guesses of a key such as a number.
- After a failed sync, the server stops, because nobody knows what is on the disk.

### Roles

A role such as `write orders where owner = me()` limits a client to some collections and records. The
engine applies it to each read and write, so no address of the server can forget it. A token with a role
that does not exist can do nothing. Hidden records do not come into a result, a total, a link, `has()`,
a file, a dry run or an error text, and the client cannot read the history, the plan of a query or
the triggers. The answer to its write has no number of the change and does not name a trigger.

A client with a role can still learn this:

- The names of all fields in its collections, and the names of the collections that they link to.
- That a hidden record exists: a value of a `unique` field is taken, a hidden record links to a record
  that the client wants to delete, or a trigger stops a change.
- About how many records a collection has or had, from the `id` of the first record that it makes: a new one gets
  the highest `id` plus one, and hidden records count too. From two of its own, it learns how many others made
  between them. An automatic number shows the same. A dry run shows neither of them for a new record.
- About how much hidden data there is, from the time of a query.
- About how large hidden records are, when a trigger changes them after a write of the client, also in a dry run. The limit for the work of one
  write counts them too, so the client can try how much more work fits.
- What a trigger writes into the records of the client. Triggers and scheduled actions have the rights
  of the database.

The name of a token is the result of `me()`. Only the owner of the file can make a token.

It does not stop an attack that fills your network. Let only the addresses in that you need. With less than
512 MiB of memory, there is one place for queries and one for files, so one client can still delay the
others there. They then get "503" after 10 seconds. A body that arrives slowly has no place for a
query, a write or a file yet, and takes only the memory for the bytes that are here. Two tokens or more that send
large bodies at the same time can still delay the others. An `admin` token has its own places. One token has at most half
of the memory for complete requests, and of the one for answers, that the tokens without the role `admin` share.

Independent readers looked at [the server](docs/reviews/server.md) and at
[the roles, triggers and scheduled actions](docs/reviews/roles.md), and at
[the encryption](docs/reviews/encryption.md). The lists have what they found.

## What LobsterDB does not protect

- **The file is not encrypted unless you choose it.** Without encryption, a person who can read the file
  can read the data. The [encryption](docs/encryption.md) is experimental: no person who knows
  cryptography has reviewed it. It does not find an earlier page or file that somebody put back. Use the
  disk encryption of your system too.
- **An old page at its own place is not found.** If a disk loses the write of one page and says
  nothing, the older page there still has a correct checksum. `lobster check` finds this only when
  the older page does not fit the rest of the data.
- **The file is not signed.** The checksum finds damage and not a careful change. A person who can
  write a file without encryption can change the data.
- **A program that opens the file can do everything.** Only the server has tokens. The roles are
  for its clients, and not for a person who has the file.
- **A file from another person can have triggers and scheduled actions.** They can change or delete
  records of this file when you write to it or serve it. `lobster describe FILE` shows them.
- **Nobody looks for viruses in a file.** The name and the media type are only what the writer said.
  Treat a file from the database as you treat one from an e-mail.
- **Prompt injection has no complete solution.** An agent can still obey text in a record. Let it
  write only when you trust the data. [docs/mcp.md](docs/mcp.md#text-in-a-record-can-lie) tells what to do.
- **A picture can have instructions for an agent.** `read_file` sends a PNG, JPEG, GIF or WebP as an image. The bytes decide
  what is a picture, and one with more than one frame gets an error. The server writes before each picture that it is data,
  but a model can still obey a text in it. The picture goes to the company that runs the model, with the place and other
  data in the file. Give such an agent a role with only the rights that it needs. `lobster serve` reserves the memory
  for a picture until the client has it. Pictures always leave a part of this memory free, over all and for each token, but other
  answers can still wait, see the limit. A token has at most two pictures at a time, also one with the role `admin`. **Limit:** clients that
  read large pictures slowly can still make the pictures of other tokens wait, and these then get an error that says "try again".
  This takes two clients of two tokens with `--memory` from 256 to 465, three of three with 512, eight of four with 1024, and 17
  of nine with 2048. We calculated these numbers from the limits, and measured those for 256, 512 and 1024. A large picture that waits
  also holds back a tiny one of another token, for up to 10 s. With little memory, slow clients
  and a large waiting answer can delay the small answers of other tokens for up to 10 s. A token with the role `admin` did not wait and still gets its pictures, and nobody gets data of another token. Such a client can keep its answer for up to 4 minutes. Then its memory is
  free again, but the client can ask again. The server has no least speed for it yet, see S14 in [docs/release-ready.md](docs/release-ready.md#3-server).
  Large answers to queries use the same memory, and there each token can have a half. A picture that waited goes only to a
  token that is still valid with the same rights, and the wait ends when the client closes its connection. `lobster mcp` keeps at
  most four pictures for a client that does not read them. A fifth one waits for up to 10 s and then gets the same error. Other
  answers have at most 40,000 bytes each, and no such limit.
- **An old `.xls` file can need much memory.** The library that reads it has no limit for the texts. So the import
  takes at most 32 MiB and 10 million cells. Save a file from somebody you do not know as `.xlsx`.
- **A deleted record stays in the history** until its days are over. `lobster purge` removes it with its
  earlier values and files. It cannot change your backups. Only a client that can write reads the history, also
  with `as of` in a query.
- **A deleted or purged record can stay in free pages** until the engine writes them again.
  `lobster upgrade` writes a file without them, but keeps the earlier file until you delete it.
- **A restored backup does not have the later keys of safe writes.** A client that repeats a write after a restore can save it a second time.
- **The server trusts the clock of the computer.** When the clock is set back, a token whose last day is over works again until the clock is right.
  When it jumps forward, scheduled actions run early, so one that deletes old records can delete newer ones, and the history loses its old changes too
  soon. This is an open point for a later version.
- **An export checks its token only at the start.** When you remove the token, an export that runs already goes on to its end. This is an open point too.
- **The history is not a proof.** A person who can write the file can change the history too.
- A program with the rights of your user, and a fault in the operating system or in the graphics
  driver, are out of scope.

## How we test it

- `crates/lobster-store/tests/hostile.rs` changes thousands of files, computes correct checksums and
  uses each operation. It is one of the normal tests.
- `crates/lobster-core/tests/limits.rs` and `crates/lobster-import/tests/limits.rs` test the limits.
- Nine fuzz targets take any file, query, import, Excel file, recipe, list of changes, list of ids,
  picture and change of an encrypted file. They need a nightly compiler and `cargo-fuzz`. The first one starts with real files:

  ```bash
  mkdir -p fuzz/corpus/file && cp crates/lobster-core/tests/files/*.lobster fuzz/corpus/file/
  cargo +nightly fuzz run file
  ```

- `scripts/check-all.sh` runs `cargo deny check`, which stops on known vulnerabilities, unknown sources and licenses
  that are not on the list in [deny.toml](deny.toml). `Cargo.lock` pins all versions.
