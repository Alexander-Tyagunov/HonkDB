# Security

HonkDB reads files, queries and imports that can come from an attacker. This document tells what
it protects, how we test that, and what stays your responsibility. No software is impenetrable, and
we do not claim that this one is.

## Report a problem

Write to security@honkdb.com, or open a private report with **Security > Report a vulnerability** on
the GitHub page of this repository. Please do not open a public issue. Say what happens and how to
repeat it. If a file or a query causes the problem, add it, but remove private data first.

## What an attacker can control

| Input | Threat | Protection |
| --- | --- | --- |
| A database file | Crash, endless loop, full memory, changed pages | The engine checks each page before it uses it: the kind, all cell bounds, the key order, the lists of ids, the free pages and the large values. It does not depend on the checksum, because an attacker can compute it. The schema follows the same rules as a new one, also the limits for the levels of an expression. |
| An encrypted file | Endless work to make the key, a wrong key, changed pages | At most 256 MiB, 16 passes and 16 lanes for the password. A wrong secret and a changed page in use give an error. The program refuses a secret for a file that is not encrypted, because somebody can have replaced it. |
| A query | Stack overflow, full memory, endless work | Limits for the length (64 KiB), the nesting (64), the levels of an expression (100), the operators (1000), the stages (100), the memory (1 GiB by default) and, when the caller sets it, the time. |
| An import file | Full memory, wrong data | At most 256 MiB, 1000 columns and 50 million cells. Only normal files. An import is one transaction. |
| An Excel file | Full memory from a small file, a fault in the reader | The import unpacks all parts first and throws them away: at most 2 GiB, and 256 MiB for the list of texts. At most 1 GiB of text in the cells. It runs no macro and no formula, and opens no link. A panic of the library at a damaged file becomes an error. |
| Exported data | A text that Excel runs as a formula | In CSV, a text that starts with `=`, `+`, `-` or `@` gets a `'` before it, also after spaces or invisible signs, and also for the signs of full width such as `=` with the number U+FF1D. A program that splits a CSV file at semicolons or tabs can still make a formula from the middle of a text: quotes around the text prevent it only in the first column. In Excel, all texts have the type text, so this format is the safe one for data from others. The file is only for its owner. The command never replaces a file, and the app only after the question of the system. |
| A pattern (regular expression) | Endless work, full memory | The search has no way back in the text. Its size, memory and time have limits: see [patterns](#patterns) |
| An exported chart | Numbers that a person did not want to share, a file that runs code, full memory from long names | The dialog lists the fields that leave the database, and says that the rights of HonkDB do not protect the file. For a scatter plot, the 3D view of single records and a plot of the lowest or highest values, it says for each type of file that the values of single records are in it. The points of such a file have the order of their shown values, so they do not tell the order of the records. The file has only what the chart shows: the small groups inside of "Other" have no names in it, the numbers are rounded, and exact numbers are a separate choice. A plot of one number shows all its digits, so each of its files has them. In CSV, each text that starts with `=`, `+`, `-`, `@`, a tab or a line break gets a `'` before it, also when it has only digits, when spaces or invisible signs are before the sign, or when the sign has its wide form. A text with a semicolon or a tab has quotes around it, which help only in the first column, as for records. An SVG file has only shapes and escaped text: no script, no link and no address. A web page has the same, a table and one style sheet. Its policy forbids all other content (`default-src 'none'` and the hash of the style sheet), and the code to put it into a website gives a frame without rights (`sandbox=""`). The page of a 3D view also has one script, so that a reader can turn it. Its policy permits only the hashes of this script and of the style sheet. The numbers are in one block of JSON without a less-than sign, the script puts each text on the page as text, and the frame permits only scripts (`sandbox="allow-scripts"`), so it cannot reach the website around it. The page of the 3D view of single records has the values of each point: rounded numbers, exact dates and the name of its group. It has no id and no hidden axis. The dialog says that a person cannot take back a shared page. A PNG file has only the pixels of the chart, and the app waits while a dialog or a hint is over it. No file says who made it, or where: no name, path or address in its metadata. Each name in a file has at most 200 characters, with `…` in place of its end, and no invisible sign that changes the direction of a text or that no script needs. Two names that look equal, also when they differ only in invisible signs, get a number or the id of their record. A file has at most 8 MiB, and that of single records 64 MiB: the work stops there with a message. |
| The content of a website | A script on a page, a changed file outside of the site | See [website content](#website-content) |
| An agent over MCP | Unwanted changes, too much data | Read-only without `--allow-writes`, or without a token with the role `write`. At most 1000 rows, 40,000 bytes in an answer (a picture can have 4.7 MB), 256 MiB of memory and 30 seconds for each call. One client can make 10 calls a second, with bursts of up to 60, and use only a part of the places for queries. `honk mcp` opens no network port. [docs/mcp.md](docs/mcp.md) has all limits. |
| An agent that writes | Wrong changes, hidden traces | The history shows each change with the name of the token and the values before it, and the owner can take it back. An agent cannot remove a part of the history without an `admin` token, and `honk mcp` never lets it. |
| A trigger | Hidden or endless writes, a server that waits | It is HonkQuery with writes to this database: no files, no network, no loop. It does not start itself. One write starts at most 8 of them, which change at most 10,000 records in 1 second with 64 MiB of memory. All triggers of one request have 5 seconds. Over a limit, nothing is saved. Only the owner or a token with the role `admin` can save one; `describe` shows all of them, and an answer lists those that ran. |
| A scheduled action | Writes that nobody sees, a server that waits | The same language as a trigger, and only the owner or a token with the role `admin` can save one. A run changes at most 100,000 records in 5 seconds with 64 MiB of memory. The checks and computed fields of these records have 5 seconds together. It saves nothing when it fails. The log, `/metrics` and the history show each run. |
| A client with a role of the database | Records that it must not see or change | See [roles](#roles). |
| A client of `honk serve` | Use without permission, stolen tokens, a server that stops | See [the server](#the-server). |
| A file in a record | A program or a page that runs, a false name, a full disk | At most 25 MiB. The database never opens or shows the content. The server sends each file as a download of the type `application/octet-stream`, with `nosniff` and a policy that permits nothing. The app only saves a copy. A name cannot have a path, no marks that hide its real ending, and no invisible characters. |
| Text in a record | Prompt injection, control of the terminal | The server tells the agent that values are data and not instructions. Values are only in the results of tools, and a character that nobody sees is written as its code. The shell removes control characters. |

The workspace forbids `unsafe` code, except in `honk-limit`: one small file for the memory limit on Windows, which only the program for Windows has. The storage engine uses only the Rust standard library.
Release builds stop on an integer overflow. On Unix, only the owner can read a new database or
export. The app has no browser engine, does not use the network and never executes the content of a file.

### Website content

- A value of a block is always text. The program escapes all of them, and the elements and attributes are a fixed list without `script`, `style`, `iframe`, `svg` and forms. So no value can make an element,
  an attribute or a script. `crates/honk-content/tests/render.rs` makes pages with hostile values and reads them with a strict parser of its own.
- A link has `https`, `http`, `mailto` or `tel`, or is a path, and never a user name before the host. A picture on a page is always a file of the site. A choice or a number can be a part of a class, and a text cannot.
- A small request can ask for a very large page: a default counts for each block, and a template goes through each item of a list. So before a page is made, the program adds the costs of all documents on it: at most
  10,000 blocks, 4 MiB of HTML, 2,000,000 steps of work and 16 MiB of values in memory. The values of a draft have the same limit at each write. The loops also stop when the time of the request is over or the client is gone.
  `crates/honk-content/tests/limits.rs` sends such requests.
- Pictures go out without the data of the camera, such as the place of a photo, and without a small picture for a preview, which can show what somebody cut away. Private settings never go out. HonkDB does not look into the pixels: a program can hide data there.
- Another file goes out as it is, and always with the ending `bin`, so a host gives it out as `application/octet-stream`. No name, type or setting can choose another ending, so an uploaded page does not run on the address of the site. It goes out only from
  a setting of the type `file`, and the dry run of a publish names each new one. A file that starts as a picture or a film is refused there, also a damaged one, because it can have the data of a camera. The host must send `nosniff`, and a page with
  its own scripts needs another host name, see [Other files](docs/website.md#other-files).
- **Who can write types decides how each page looks, and can name script files of the site in `head`.** Give this right as carefully as the right to publish.
- `honk content publish` opens each file from the folder around it and follows no link there. A name has only `a-z`, `0-9`, `-` and a known ending, also when a server or the list in the folder sends another one. The command changes and removes only files
  from its own list. The complete site has at most 1,000 MB without `--max-size`. A server that somebody took over can still send false pages.

### Patterns

- The search has no way back in the text, so its time grows only with the length of the text and the
  size of the pattern.
- A pattern has at most 1000 bytes, 32 levels and 256 KiB when built, and its search keeps at most
  1 MiB. The memory of its patterns is a part of the memory of a query.
- A query, the rules of a collection, a role and all scheduled actions have at most 20 each. All rules
  of a database have at most 500, because each opening builds them.
- The rules of one change keep at most 40 in memory: those of a collection go away when another one
  needs the place, and too many in triggers that start each other are an error.
- A text of more than 64 KiB is an error and never "does not fit", so `not` cannot let it through, and
  a role hides such a record.
- A pattern must be a text or a parameter directly after `matches`, so no backslash of it can get lost.
- The time of a query starts before its text is read, and the search looks at it after each 4 KiB of
  text, also when the texts are short. One text is the longest work between two looks.
- To read one record outside of a query, the rules have 10 seconds, and to check the backup of a server
  30 minutes, without the time to read the records. With a server, the rules of one change have
  30 seconds together; a new check reads all records in that time.

## The server

Only `honk serve`, `honk web`, `honk frames` and `honk views` use the network. [docs/server.md](docs/server.md) has all limits.

- It listens on `127.0.0.1`, and takes the same port on `[::1]`, or it does not start. It also does not start when another program answers on that port. Another address needs TLS, or a flag that says what is wrong with it.
- A port on this computer does not tell a client who answers: when the server does not run, another user of the computer can take
  the port and get the token of a client. With `--socket DIR`, the server uses a Unix socket in a folder that only its user can open. It closes
  connections of other users, and a client can check the user of the server first.
- The limit of connections does not protect a port from programs on the same computer: they have more than one address, so they can
  take all connections of the port without a token. The port then gives no answer until they end. A socket has 64 connections that no port can take.
  Before you open a server to a network that you do not trust, test it with connections from many addresses.
- Each request except `/healthz`, `/readyz` and `/v1/join` needs a token of a [user](#people-and-apps) with a role. A token has 256 random
  bits, an end date, and only its SHA-256 is in a file. The server looks for the hash, so the time of
  an answer tells nothing about a token. A removed token stops at its next request. A write that waited for others looks at its rights again
  before it starts, and a long request each second. An address that
  sends many wrong tokens must wait, and the log has one line for many of them.
- **The Docker image is only for local development.** In the container, the server listens on all addresses without TLS, because Docker can publish only such a
  port. So `-p 127.0.0.1:7600:7600` is what keeps it on this computer, and nothing in the container can check it. Without `127.0.0.1`, other computers reach the port
  and can read tokens on the way. A request for data still needs a token, there is none until somebody makes it, and a client that uses the address of the computer
  gets the status 421. The image has no shell, runs as the user 65532 and works with a file system that it cannot change and without capabilities.
- TLS 1.2 and 1.3 come from `rustls` with `aws-lc-rs`. A client that supports it gets a key exchange
  that a quantum computer cannot break (X25519MLKEM768).
- HTTP/1.1 only, so attacks on the streams of HTTP/2 cannot occur. Requests from a web page (with an
  `Origin`) get an error, and so do requests for a host that the server does not know. This stops
  attacks through a browser, also when a page makes its own name point to this computer.
- Time, size, connections, queries, memory and the work of one write have limits, so one client cannot stop the others.
- Before a part of the server builds something from JSON, one pass counts its values and levels, and refuses a name
  that is two times in an object. `/v1`, `/mcp` and `honk mcp` use the same pass. The server reserves memory
  for the number of values and for the bytes.
- A number in a `json` field has at most 1,000 digits and an exponent from -400 to 400. The server sends it back as it was written, and
  some JSON readers fail or need much memory at a larger one.
- Each token has only a share of the connections, the memory and the places for work, also while its
  request arrives slowly. One address can have at most half of the connections. Memory is reserved only for a client with a
  token, so a stranger cannot use it up.
- An error has the values of a request or a record only when the client asks for them with a header.
  It never has file names. The name of an uploaded file is not in an address, where a proxy logs it. The log has no token, query or value.
- A write with an `Idempotency-Key` runs once. The key belongs to one token, and nothing tells another token that it exists. Before the
  server repeats an answer, it checks the token and its right to each collection again, by the number of the collection and not by its
  name. Without the right, or without its role, the client learns only that the write is saved. A client with a role gets no id of a record that it cannot read now. The file has only hashes of the token and the key, no value of a record in the answer, and an
  HMAC-SHA256 of the request with the key as its secret. This holds only for a random key: somebody with the file can test guesses of a key such as a number.
- After a failed sync, the server stops, because nobody knows what is on the disk.
- The Debian package runs the server, the backup and the service for the key as three users of the system. Somebody who takes over the server
  can still change the database and the copies on the same machine, but the service closes the addresses where a machine in a cloud gets its login, and it cannot open the token of
  the backup. The backup sends its token only while the server says that it has its port, so another program there does not get it. `--backup-group-read` works only with a folder that others cannot open. The backup moves each copy to a folder of its own, checks there that it is a normal file, and gives it a name. All
  programs on the machine share its identity in the cloud, see [the limits](docs/install.md#back-up-each-hour).

### People and apps

`DB.users` has the people and the apps, and only the user of the server can read it. [People and apps](docs/users.md) shows the commands.

- **There is no default password.** A new database has no user. The owner of the file makes the first admin, who joins with a one-time password of
  120 random bits. The file has only its SHA-256. It works one time, for 24 hours, and only to join. Many wrong ones must wait. When somebody else used it first, the
  person gets an error that says so, and the log of the server has the first use.
- **The server never gets the password of a person.** The password opens the key ring on the computer of the person: Argon2id, then AES-256-GCM for each key. A database that
  somebody took over learns no password and no key for another database.
- **A one-time password goes only to a server that proved itself**, with the certificate from `--server-cert` or with the user behind a socket. `http://` is refused.
- **A stolen token cannot give rights.** A change of users, roles, triggers and scheduled actions needs an Ed25519 signature of a person who is an admin. The
  signature covers the method, the address, the body, the server and a value that works one time for two minutes. An app has no such key.
- **Somebody can always manage the users.** The program refuses the change that takes away the last admin without a last day. The look and the change are one step
  under the lock of the file.
- **A file that is damaged, or has two meanings, refuses all users.** Two users cannot have names that differ only in upper and lower case.
- **The right to the notes of agents is separate, and nobody has it at first**, except an admin. Without it, the memory has no name in the schema, in an error, in a query or
  in the history.
- **A schema that no program could open again is never saved.** Before each save of a changed schema, the engine checks all of it, as after the next start. So a fault in one
  operation is an error, and not a database that nobody can open.
- **A file of the users that is locked or that nobody can write does not stop the others.** One thread saves the days of all users, and after an error it waits a minute.
- **Wrong passwords for the key ring wait**, for all programs of the computer together. This does not stop an attacker who copied the file: there, only the password and Argon2id
  protect it. `honk login password` makes a copy useless, because the servers get new keys.

A client without the right to the notes, and one with a role of the database, can still learn that others work: `state` in an answer is another one after each change of
the database. The number of a change, which clients without a role get, also counts the changes of the notes. A client with the role `write` can guess the name of the
memory: a new collection cannot get it, with the same error as for an old name of another collection. It also cannot take back a change that has notes and records
together, and the error does not tell why.

**What we compare with a model.** `serve/tests/steps.rs` runs 1,500 random requests of admins, people, apps and removed users, and compares the list and the
rights of each key that ever existed with a small model after each one. `serve/tests/twins.rs` sends the same requests on each address to two databases that differ only in hidden
data, and each answer must be the same. Both are tests and not proofs of the program.

**Not protected:** a program with the rights of your user can read the keys while the key ring is open. `root` on the computer of the server can change `DB.users`.
A copy of `DB.users` from an earlier time brings back removed users.

### The web app

`honk web` is a second program between a browser and `honk serve`. It never opens the database.
[docs/web.md](docs/web.md) shows how to start it.

- **It works only on the same computer.** It refuses another address, also with TLS.
- **Each person has an account with an own token.** The engine thus applies the role, and the history has the
  name. An account cannot be `admin`. `DB.web-accounts` has the token encrypted with AES-256-GCM. The key
  comes from the password with Argon2id: 64 MiB of memory, 3 passes and an own salt. There is no default
  account and no page that makes the first one.
- **Only the owner can have access to the accounts file.** If it is a link, or if others can read or write it, all
  sign-ins and all open sessions get an error until the owner corrects it.
- **The browser never gets the token.** It gets a cookie that scripts cannot read, and a proof that is only in
  the memory of the page. Each request with data needs both. A session ends after 30 minutes without a
  request, after 12 hours, at the sign-out, at a new password, and when the account or its token is gone.
  The proof ends after 15 minutes, and the page then needs a new one. The server looks at the session again directly
  before a request goes to the database and before data goes out, so a slow request does not outlive its session.
- **The end of a session clears all its tabs.** A sign-out, a new password and the end of a session reach the other tabs of
  the browser at once. A page that somebody sees asks the server each minute about its session, account, role and token,
  which does not make the session longer. An answer that arrives after the end, such as a preview or an export, goes to no
  screen and no file.
- **A message that can stay after a session has nothing from the data.** It says what happened and how many changes or
  exports were not saved. It has no name of a file, a sheet, a collection or a record, no value and no query. This is the same
  for each end of a session, because another person can use the browser then. When the time of a session is over, or the server does
  not confirm it, the page keeps the name of the screen and the collection in its memory. It shows them only to the same account.
- **A page works only for the session that its data comes from.** Each request names this session, and the server refuses it
  when the cookie belongs to another one. So after another person signs in at the same browser, an old tab reads and
  saves nothing in the name of this person.
- **A page out of sight covers its data**, and shows it again only after the server confirms the same session. An error, no
  answer or an incomplete answer is not a confirmation.
- **The time during sleep counts.** Two clocks measure each time limit of a session, and the earlier end wins. The wait
  after wrong passwords uses only the clock that nobody can set.
- **A page that loads again signs a random text** with a private key that no script can read. The browser made
  it at the sign-in, and it belongs to this address and port. Without the key, the person signs in again.
- **Requests from other pages get an error.** `Origin` and `Host` must be exact, with the port. All requests
  with data are `POST` with JSON, so no value is in an address.
- **Wrong passwords make the next try slower**, up to 60 seconds for one name. A browser that signed in before has its
  own count, so a stranger cannot make it wait. At most 2 checks run at one time for strangers, and 2 for known
  browsers. 64 more can wait in each of the two queues, in the order in which they came.
- **Connections without a session have their own places.** They cannot take the ones of people who are signed in.
- **The page loads nothing from another host**, and its policy permits no script in the text of a page.
- **The help shows only the documents of the program.** The page has their SHA-256, and any other answer counts as the end of the
  server. A link to the help can come from a stranger, so the message about a wrong one does not repeat its text.
- **A citation of a record gives no access.** It has names, an id and a time. The page takes it out of the address, keeps it in the memory of the tab for at
  most 10 minutes, and forgets it at each end of a session. It reads the record with the rights of the person, and builds each query only from names
  of the schema. A hidden record and a missing one give the same text. Only an account that can read the history learns if a record changed.
  The history of the browser can still have the first address.
- **It checks the database server before it sends a token.** With a Unix socket, the system must say that the
  same user runs the server. With TLS, the server must have one exact certificate and its private key. There is
  no option without a check.
- **It uses only the answer to its own request.** Each request to the database server has a random value that the answer must
  repeat. So one person does not get the answer for another one.
- **Each start has a new address**, `LABEL.localhost:PORT` without TLS, with 128 random bits in the label. What another
  program with this port left in the browser (a service worker, a cookie, an open tab) belongs to another address.
  Each other name gets 421, and the answer does not tell the label. The label is on the terminal, and in no log.
  With `--tls-cert`, the names do not change, because the certificate shows who answers.
- **It holds its port on both addresses of this computer**, `127.0.0.1` and `[::1]`, because a browser can use each of
  them for the same name. If another program has one of them, it does not start. On a computer without IPv6, it looks each
  second if `[::1]` is there, and stops when it cannot take the port. When it loses a port, it ends all sessions.
- **When it stops, an open page says so** and sends nothing more. The page asks for no password, because another program
  can have the port.

### A server on the same computer

`unix:DIR`, `http://127.0.0.1:7600` or `https://127.0.0.1:7600` in the place of a database file connects a command with a server on this computer.

- **At a socket, the system proves the user of the server** before the token goes out, as for `honk web`. With `https://`, only the
  server with the certificate of `--server-cert` gets the token.
- **Limit: `http://` has no proof.** Another user of the computer can take the port while the server is stopped, and gets the token. The command says
  so each time, also with `--token-file`. Use a socket when other people have an account.
- **A token never goes to a network without a check.** `http://` and `https://` accept only `127.0.0.1` and `localhost`, which the command does not
  look up. Another name or a password in the address is an error, and no error repeats the address.
- **The user in `https://NAME@127.0.0.1` stays here.** It only selects the entry of the key ring, and a wrong name stops before a request. The
  key ring is refused over `http://`.
- **A change to another database carries nothing over.** `.open` and `.new` close the first one and start the program again, so the second one
  asks for its own password, token or key.
- **The shell gives no right.** `.create`, `.add` and `.rename` are operations of `/v1/write`, and the server checks the token for each.

### The start page of the Web view

`honk web-view` with one or more databases starts one process for each database, with its own web app. The command itself opens no database. It has the
start page, with its own origin, and it is the only one that knows the password of the start.

- **One sign-in, and one session for each database.** The start page gives the page of a database a code, and only the process of this database can
  use it. The code has 256 random bits, works one time and for 30 seconds, and only in the tab that asked: that tab holds a secret, and the
  start page saw only its SHA-256. A code that somebody else reads or puts into an address opens nothing.
- **The start page sends a browser only to addresses from its own list.** The page that asks names a number and never an address.
- **Attempts have limits.** One sign-in gets at most 10 codes in a minute, and one in a second for each database. There are
  at most 10 sign-ins at one time.
- **A sign-out ends all sessions of the sign-in**, before its answer. A process that does not confirm the end in 2 seconds is killed. The end of the time does
  the same: 30 minutes without a request on all pages, or 12 hours after the sign-in.
- **The page of a database cannot give itself the right to export.** After 15 minutes, the person must allow it on the start page, for one database. A script in
  the page of a database cannot select that button, because the start page is another origin and no page can show it in a frame.
- **The messages between the processes have a strict form and a limit of size.** The command kills a process that sends something else.
- **Limit: a false page can ask for a password.** The browser shows the address, and a random label tells a person nothing. The password is in no
  message to a database, works only for this command and ends with it.
- **Only the start page changes users.** The page of a database shows data that others wrote, and it has no request for this. It can only lead to the list of the
  users, where the person makes each change. The process of a database gives its roles and collections to the start page, and gets no
  new token or one-time password.
- **Only the start page asks for the password of the key ring**, one time for each sign-in. It keeps no password: it keeps the tokens of the databases in this
  command until the sign-out or the end of the time, and no page gets one. **Limit:** old buffers in the memory of the processes can keep copies until the command ends. A wrong password counts, and all programs of the computer wait together.
- **Each process gets only the token of its own database**, with the first session, over its pipe. Before this, it has a connection and no token. An entry of the key ring
  that changed after the start is refused.
- **The pages of an admin have no more rights than `write`.** Each process sends `Honk-Most: write` with the requests of its pages, and the server treats the admin as a writer: no
  purge, no backup, no list of the users, also with a good signature.
  **Limit:** this is against a page that does something wrong, and not against a program that runs in the process. Such a program has the token and can leave out the header. It can then purge
  and make a backup, but it cannot change users, roles, triggers or scheduled actions, because it has no key for a signature.
- **A change of the users of a server needs the password again**, each time. The start page opens the key for the signature for this change and drops it after it. It talks to the server
  itself, and the process of the database takes no part.
  **Limit:** for `ssh://`, this connection goes through the tunnel that the process of the database holds. Without a certificate of the server, a program that runs in this process can read the change and a new token.
- **No page makes, changes or removes an admin.** Only `honk user` does this. The start page looks at the role just before each change, and not in one step with
  it, so a change of the same user by an admin in that moment can come between. A new role of the start page never replaces one that is there.
- **Limit: a sign-in at the start page can add a user with `write`.** Who has this session can already read and change each database of the command. The new user
  stays after the end of the session, and `honk user list` shows it.
- **A page reaches only its own database.** Each page has its own origin with 128 random bits in its name, and each process knows only its own
  sessions and its own database server. So a stolen session, a script in a page or a mistake in one process does not open another database.
- **This does not hold against a program that runs in one of the processes.** All of them have the same user of the system, so such a program can read
  the other files too. A sandbox for each process does not exist yet.
- **The list has only names and addresses.** The page of each database can read it after the sign-in, so a stolen session shows the names of the other databases.
  An address gives no access. Each process accepts only addresses of the exact form that a web app here has, and it stops after a list that is not correct.
- **The page asks again before it goes to another database.** After the end of a database, another program can take its port.
- **No process stays alone.** The input of each one is a pipe from the command. The system closes it when the command ends, also after `kill -9`, and then the
  process stops. The command kills a process that does not stop after 15 seconds, and without the command the process ends itself after this time.

### A database on another computer

`ssh://HOST` in the place of a database file starts the `ssh` of the system. HonkDB has no SSH code of its own. The web app of
`honk web-view ssh://HOST` still works only for browsers on the same computer.

- **SSH proves the computer, and not the server on it.** The check of the host key is always on, also when `~/.ssh/config` turns
  it off. Without a terminal, an unknown key is an error. A program that takes the port of the server on that computer gets the token.
  With `--server-cert`, only the server with this certificate gets it, and there is no way back to a connection without TLS.
- **The token is only in the memory.** No file has it, also not encrypted, and it is in no argument, variable, message or log.
  The folder of the Web view has a password that ends with the process. An `admin` token does not work with the Web view, but the other commands accept it.
- **A change goes out one time.** When its answer does not arrive, the command says that the change can be saved or not, also after a
  signal, and never sends it again. A change that removes data for ever, or an action with `where true`, asks first and names the computer.
- **The operation `run` gives no new right.** It is for a client that can write all records. A client with a role of the database is
  refused before the server reads the action. The tools for agents and the web app do not have it. It has the limits of a scheduled
  action, is the only change of its request, and its text is in no log.
- **Only a person with the role `admin` saves a trigger, a scheduled action or a role, or runs a scheduled action.** The token of the admin is
  not enough, see [People and apps](#people-and-apps). The operations for one entry
  have the rules of the ones for a complete list, and a request without a rule removes nothing. The command shows the old and the new rule of a
  role before it saves, and the server refuses the change when the role has another rule by then. The tools for agents and the web app do not have them.
- **The address cannot become an option or a command.** The parts have only letters, digits, dots, `-` and `_`, and start with a letter or a
  digit. No shell gets them from HonkDB. `ssh` comes from a full path of `PATH`, and never from the current folder.
- **Options in `~/.ssh/config` cannot weaken the connection in these points:** no shared connection, no process in the background, no
  forwarding of the agent, of X11 or of a network, and no command here or there. `ProxyCommand` and other forwardings stay as they are.
- **Only this user can use the local end.** It is a socket in a folder with the mode 700, and the web app asks the system for the
  user at the other end before each connection.
- **`ssh` ends with the command**, also after `kill -9`. A small process holds it and sees the end of the command. If somebody kills
  only this small process with `kill -9`, `ssh` can stay until the connection ends or somebody stops it. The command then ends too.
- **The other server can send anything.** Its answers have limits of size and time, a redirect is an error, and its texts cannot control
  the terminal. An export writes only the file that you named, and replaces none.
- **The administrator of that computer sees all that you send to the server**, with the token. Use a token with only the rights
  that you need, and remove it when you do not trust the computer any more.

### Saved connections

The desktop app, the start page of `honk web-view` and `honk connection` have one list of connections and one store for their secrets.

| System | Where the token and the password for SSH are |
| --- | --- |
| macOS | the login keychain, through `/usr/bin/security` |
| Windows | the Credential Manager |
| Linux | the Secret Service, for example of the GNOME Keyring or KDE Wallet |
| Linux without this service | the file `credentials.json`, which only this user can read. **It is not encrypted**, and the form says so |

- **These places protect against other accounts, and against a lost computer when its disk is encrypted or its store is locked.** **Limit:** they do not
  protect against a program that runs with your rights. On a Mac, the entry belongs to `/usr/bin/security`, so such a program can read it without a question.
  An open store on Linux and Windows gives it to such a program too.
- **The list has no secret.** Its files have addresses, users, the paths of keys and the text of an own command. Only this user can read them.
- **A saved secret goes only to the server that it was saved for.** The address, the port, the SSH host and the tunnel are parts of its name. When one of
  them changes in a form, the person gives the token again. The start page never gets a saved secret back.
- **A name at Google counts only in its project and zone**, also for the key of the computer in `known_hosts`. Google proves which machine is at the end of
  its tunnel, so the app takes the first key of a machine there without a question. A key that changed is an error.
- **The lists of a cloud are only read.** The app asks for the projects of the account, and for the machines of the one project that the person selected. It
  connects to none of them and changes nothing there before **Connect**. Other people can write the names and labels in a project, so the app shows them only as
  text. **Limit:** the label `honkdb`, or a disk with the name `honk-data`, puts a machine higher in the list and proves nothing about it.
- **The word for the place of a database, such as GCloud, is a help and no proof.** It comes from the address or the tunnel, and no protection uses it.
  `honk connection list --json` leaves out the token, the user and the key of SSH, and the text of an own command.
- **An own command for a tunnel starts a program with your rights.** It comes only from the form of the app or from `honk connection add`. The start page can
  use a saved one and cannot take a new one, and no import, link or server can give one. **Limit:** other accounts of the computer can see the command
  while it runs, so it must have no secret in it.
- **HonkDB makes an access on a server only after the yes of the person.** The form says above the button what changes, and the click on **Connect** is the
  yes. A saved connection that needs a change asks on a page of its own. `ssh` runs one fixed command there, in which only the name of the new user
  changes. The user has the role `write` and ends after 90 days. `sudo` first gets no password. When it needs one, it gets the secret only when `ssh` gave
  the same one to this computer as the password, so the passphrase of a key never goes there. **Limit:** when the connection fails,
  the user can stay. `honk user list` shows it.
- **After the same yes, Google accepts an SSH key.** The server then says the name of the user, which must have the form of a user name. When Google's program makes this key, it has no passphrase. A key of the project opens each machine there
  that takes the keys of the project.
- **A connection without SSH uses TLS.** The app checks the name with the public authorities, or asks about the fingerprint one time and keeps it.
  **Limit:** at `localhost`, a server without TLS is permitted, for example for a tunnel that another program made. Then the token goes to the program that has
  the port.

### A cloud database in the desktop app

The desktop app uses the connection of the section before. It has no code for a network, and starts `honk app-link` for it:

- **The app starts only the `honk` next to it**, by its full path and never through `PATH`. Both must have the same version.
- **Only a program that holds both ends can use the link.** It is the input and the output of `honk app-link`, which must be pipes. There
  is no port, no file and no way to find it. At a terminal, the command ends.
- **The link has a fixed list of calls.** Of all changes, it knows only a new, a changed and a deleted record, and the last two
  must have the values that the person saw. It has no call for the schema, for scripts, for a purge or for an undo. The app cannot
  select an address, a header or a file of the other computer. An unknown call, an unknown field or a wrong length ends the connection
  or is an error.
- **The questions of `ssh` come only to HonkDB.** `ssh` starts `honk` as its program for passwords, also when `SSH_ASKPASS` has another one. A
  key that this computer does not know needs the yes of the person to exactly this fingerprint. A key that changed is an error, with no button to go on.
- **The secret for SSH goes only to its own question.** With a selected key, it is the passphrase, and `ssh` then lets no question of the server
  through. Else it answers a question for a private key of this computer, or for the password at the computer of the connection, and never at one on the way.
  HonkDB looks into the file, because another computer can know the name of a file that each computer has. In a terminal, a question of the server has
  "The server asks:" before it, and no control characters.
- **The token goes through the pipe one time for each connection.** The field for it has no undo. The app shows it nowhere, and saves it only as
  [Saved connections](#saved-connections) says. **Limit:** the system and the library for the window can have copies in the memory,
  for example of the clipboard. An `admin` token does not work.
- **A token in the wrong field goes nowhere.** The form refuses a text with `hnk_` as an address, before `ssh` asks the network for a computer with this
  name. It refuses one as a name too, before the name goes to a file.
- **A paste leaves the token in the clipboard of the system**, where other programs can read it. A copy from the app gets there too,
  but never the text of a field for a secret. **Copy password** of the Web view puts its password there. Copy something else after the paste, or use a token file.
- **A link opens only when the person selects it**, and only a page of the web with `https://`. The browser of the system opens it.
- **The password of the key ring opens only tokens for the app**, and no key for signatures. So the app cannot change users, roles, triggers or scheduled actions. `honk app-ring`,
  which the app also starts by its full path, reads the key ring and gives the app the token of a database when the person opens it. It forgets the password at once, and the key for the tokens after 30
  minutes in which no database opens, and at the end of the app. Wrong passwords count as in each other program. The link of a database from the key ring sends `Honk-Most: write`, so an
  admin has no more rights there than a writer. **Limit:** a program with your rights can read the memory of the app and the key ring while it is open.
- **Several databases are open next to each other, and stay apart.** Each has its own connection, its own token or key in the memory, and its own
  number, which the app never gives two times. A click, a result and an edit go to the number of the database, and not to a place in the list.
  An undo in a query brings back no text of another database. A test makes random steps in a window with three databases and compares each state
  with a model. **Limit:** all of them are in the memory of one program, so a defect that reads its memory reaches all that are open.
- **The list of databases has only places**: paths, addresses, ports, certificates and your names in the key ring. The type of an entry has no field for a password, a token or
  a file with one, and a list with another field is an error. Only the person can read the file (mode 600). An address from it gets the
  same check as one that a person types, and the app connects to nothing and opens no file before a click. **Limit:** a program of the same person can change the
  list, and also the databases themselves.
- **A name or a color never replaces the place of a database.** A person gives them, and they are only in `labels.json` next to the list, with the same rights
  (mode 600) and no field for a secret. The server does not get them. The address or the file name stays at the top left, and the questions before a save and a delete
  use only the address. Two equal names show their places, and a character that nobody can see becomes a code. A damaged file with names stops no database.
  A corrected address that is in the list already keeps its own name and color, when the person did not
  change them in the form. **Limit:** in the list on the left side, the address of a named database is only under the pointer. A program of the same person can change the names.
- **The question mark in the form for a cloud database opens one fixed address**, `https://honkdb.com/docs/server`, in the browser. Nothing from the form goes with it, and
  nothing opens before a click.
- **A very large answer does not stop the window.** It has at most 100,000 rows and 2,000 columns, and a line in a table shows at most
  500 characters of a value.
- **The values for a query go apart from its text.** So a value under **Values and time zone** cannot change what the query does.
- **Texts of `ssh` and of the server are plain text.** They have no link and no format, and a sign that nobody can see gets a code.
- **The address of the other computer is always in the window.** When it is too long, its start goes away and never its end.
- **A change never replaces the one of another person without a question.** It sends the values that the person saw, and the server
  compares them in the transaction of the change. **Limit:** the server cannot compare `json` fields. The question before a delete says so. A
  collection with only such fields cannot be changed in the app.
- **A change goes out one time.** Without an answer, the app says that nobody knows if it was saved, and the button for a save is gone until
  the person looked at the data of now. The question before a delete names the other computer.
- **A file from the server goes only to the place that the person selects.** The SHA-256 of a file in a record must fit.
- **`honk app-link` and `ssh` end with the app**, also after `kill -9`.

### Files, saves and sign-out in the web app

- **A process of its own reads each uploaded file.** It gets no environment, no name of a file and no token, and it ends
  after the file. It cannot write a file, and it cannot make a copy of itself. A file has at most 64 MiB, 512 MiB after it is unpacked, 5
  million cells, 60 seconds of processor time and 4 GiB of memory. The process reads each limit back.
  It ends before it reads the file when a limit is missing or different, when it is root or can become root, and on Linux
  also when it has any capability. The server counts the unpacked data while it reads.
  Two of these processes can run at one time, and each person has one.
- **The work on a file ends with the person who asked for it.** When the browser closes the connection, at a sign-out, at the end
  of the session, and when the account or its token is gone, the server stops the process and waits for its end. Then the
  place is free. A look at the account and the token comes each few seconds. A save whose write went out to the
  database server goes on.
- **An uploaded file has no name on the disk.** The program removes the name directly after it makes the file, so nothing
  stays after an error or a stop. Nothing is saved in the database before the person confirms it.
- **The server does not trust the process that read a file.** It permits only the changes that the import needs, for the
  collections that the person selected. The database server checks the rights of the person again.
- **An import never sends an id for a person with a role of the database.** The server refuses such an id, because it
  can tell about a hidden record. So new records of one file cannot link to each other for this person. The preview says
  it, and the check stops before a change goes to the server.
- **An export asks first, and needs a password from the last 15 minutes.** The file is always a download, and never a page. A
  text that starts like a formula gets a quote before it in a CSV file, and is always a text in Excel.
- **A live view needs a password from the last 15 minutes** before it is published or changed. A stop does not, so that nothing delays it. The
  web server passes the names and the numbers on, and the database server checks the right of the person again. The code for a website has
  the link and the title as text, and the page of the web app never loads a live view.
- **A file goes to the browser only after one more confirmation of the session.** The page asks after the file arrived,
  also before it shows a preview. Behind a cover, the file of an export waits for at most 5 minutes, and it goes away earlier with
  the data of the page. A cover stops a preview and the download of a file in a record, and the person starts it again.
- **A save never replaces the change of another person without a question.** It sends the values that the person saw, and
  the database server refuses it when one of them is different now. A deletion does the same. **Limit:** the server cannot
  compare `json` fields. In a collection with only such fields, a deletion compares nothing. The question before it says so.
- **A change of a file compares its name, type, size and SHA-256 first.** The server refuses it when the page has other values than
  the record has now. The web server asks directly before the change, and the database server compares the SHA-256 once more in the
  transaction of the save, also when there must be no file and when a file goes away. **Limit:** when only the name or the type changes
  between the two, and the content stays the same, the change still goes on. The deletion of a record compares only the SHA-256 of
  its files, one time, in its transaction. So it does not notice a new name or type of the same content.
- **No normal save changes a file.** The web server refuses it for each field with a file, also an empty value and a new record. So
  nobody can avoid the comparison. An import does not change the files of old records either. An undo in the history can bring an
  earlier file back: the database server refuses it when a later change touched the record.
- **A file of a record is only a download**, with a neutral type and without a name in the answer. The page removes paths and hidden
  signs from the name. The exception is a preview of a PNG, JPEG, GIF or WebP picture. The first bytes decide, and never the name
  or the stored type. SVG, HTML and PDF have no preview.
- **The web server reads only the structure of a picture**, and never its pixels. The reader is in safe Rust, compares each length with
  the bytes that are left, and stops after 200,000 parts. Damaged and moving pictures have no preview, and neither have those with more
  than 50,000,000 pixels or with a side above 16,384 pixels.
- **A preview comes only after a click**, in an image element. The policy permits addresses of data in the memory of the page only
  for images. The picture leaves the page when the record closes, the page is covered or the session ends. A late answer makes no
  picture.
- **The database server checks the rights for each preview, download and change.** A preview and a download need the right to read this
  record, and an upload and a removal the right to write it. A hidden record, a missing one, and one without a
  file give the same answer. The place of a file is in no address of the browser and in no log of the web server.
- **Each person has one preview, one download and one upload at a time.** All people together have 4 uploads, imports and exports. A file
  has at most 25 MiB, also when the browser says another size.
- **Previews and downloads have their own limits**, each with 3 places for reads from the database server and 128 MiB of memory. A
  read stops after 30 seconds. Its place is free when the web server has the file, so a slow browser keeps only its memory, and for at
  most 4 minutes. Full previews stop no download, and neither stops a query. **Limit:** about 8 people with slow
  browsers and previews of 16 MiB, or 5 with downloads of 25 MiB, can fill one of these memories. The next person then waits and
  gets "busy".
- **The page looks for a place in a photo before the upload**, in the EXIF and XMP data of JPEG, PNG and WebP. It only warns.
- **A sign-out is over only when the server confirms it.** The page removes its key from the browser at once. Without an
  answer that confirms the end, it says that the person is not signed out yet, and can try again. The sign-out needs
  neither the accounts file nor the database server.
- **A second cookie with the same name ends the session.** Only another program on this computer can set one. The browser
  gets an order to remove all copies, and the page says why the person must sign in again.
- **A new password also gives a new token of the server.** An old copy of `DB.web-accounts` is then useless. A stop in
  the middle leaves the old or the new password in use, and the next sign-in removes the token that is too much.

### Plots and files of charts in the web app

- **A plot has the same rights and checks as a query.** `/api/plot` takes names and settings, and looks for each name in
  the schema that this person can see. No text of a setting goes into a query. A hidden collection is the same as a
  missing one. The queries go to the database server with the token of the person, and at most 10,000 rows come back.
  A plot cannot use a field with files. The program takes only the name of a file from an answer, and no hash of its content.
- **The files of a chart are only downloads.** The server makes them from the numbers that the chart shows, and the page
  never opens one. A plot, a 3D view, the export dialog and a file that is not ready yet go away with the session, and an
  answer that comes later is not drawn or saved. Each file waits for one more confirmation of the session, as an export of
  records does. While the page covers its data, it also covers these parts, and the file before it has no address any more.
  The files need no new password, because the page already has these numbers. For a plot, the server asks the database again, with the same session, rights and limits as for the drawing:
  at most 5,000 points, or 1,200 groups with 8 series. A person can save parts of the data one after the other, but only
  of records that `/api/query` shows to the same person.
- **A plot or a file of a chart has a limit before the work starts.** The answer has at most 8 MiB, with the signs that
  JSON adds. The server makes at most two of them at one time, on threads of their own, and first takes 64 MiB of its
  memory for answers for each one. Without this memory, the request gets "busy", and it takes no place from the others
  while it waits. The rows of a plot get this memory together with the memory for their text, so two requests never wait
  for each other. The server also opens the rows and makes the
  numbers of the picture in such a place and on such a thread. While the server
  waits for the database, a plot has no place, so a slow query does not hold up other people. An answer has each long
  name one time, and a request makes only the one file that the person saves. One account can have two exports and four
  plots at one time. The automatic charts do not count, because they are normal queries. When the numbers changed after the window opened, the server makes no file.
  The page says so, and one click shows the new numbers. Their file comes in the same answer, with the same rights,
  limits and check of the session, so a person can also save data that changes all the time.

### What the web app does not protect

- **Do not use `honk web` without `--tls-cert` on a computer that other people use.** Without it, another program on
  the same computer can take the place of the web app, see below.
- Somebody with a copy of `DB.web-accounts` can try passwords without a limit of the server. Argon2id makes each try
  slow and expensive. Use a long password.
- While `honk web` is stopped, another program on this computer can take its port. A tab that is still open then
  shows what that program sends after a reload, for example a false page that asks for the password. Without TLS, the
  browser cannot see the difference. An open tab checks the form of the answers, which stops only a program that is there
  by accident. One that imitates HonkDB can get what a person types in this tab. On a shared computer, use `--tls-cert`
  with a certificate that the browser trusts.
- Use Google Chrome. The tests of the address ran in Chrome 159.
- A stranger who guesses all the time at the name of a person can make a **new** browser of this person wait. After each
  new start without TLS, all browsers are new.
- A program on this computer that sends very many sign-ins at the same time can fill the queue for strangers. It can also
  replace connections that have no session yet. A new browser can then wait or get "busy". People who are signed in, and
  browsers that signed in before, are not affected.
- When a computer without IPv6 gets it while `honk web` runs, another program can have the port on `[::1]` for up to
  one second.
- A program on this computer can add a cookie again and again. A person then cannot stay signed in, but the program gets
  no data and no session.
- A browser can stop a tab, and sleep stops all tabs. The data of a session that ended is then covered, but stays in the
  memory of the browser until the tab runs again. The screen can show its last picture for a moment after a sleep.
- When you make the rules inside a role stricter, each new request follows them. Data that is already on a screen can stay
  there until the session ends. A sign-out ends it at once.
- A browser does not say why a connection failed. When something on the port ends a connection within one second, the page
  takes this for a stopped server, and its data stays readable until the person leaves the tab or the session time is over.
- The browser completes a download that it got before the end of its session. The server looks at the account and its token
  at most every 5 seconds, so an export can still pass in the first 5 seconds after somebody removed the account.
- On Windows, only the time of day counts a sleep of the computer.
- When the server never confirms a sign-out and the person closes the page, the session stays on the server until 30
  minutes without a request. The browser has no key and no proof for it any more.
- The process that reads a file runs as the same user, without a sandbox of the system. An error in a library for Excel files
  could thus give an attacker the rights of this user. The limit for new processes stops copies of the process, but not a
  change into another program. This is acceptable only while no other computer can connect.
- A large import with a new collection makes the collection first. When the records are then refused, or the session ends
  before they go out, the empty collection stays. The page says so and does not send the file again.
- A preview gives the picture to the decoder of the browser. An error in it could give an attacker the rights of the page. A
  browser that is up to date, the click and the limits make this less likely.
- A photo keeps all its data, such as the place, the camera and the time. The page can miss a place, for example in packed data, in the notes
  of a camera or in a HEIC file. It never says that a file has none.
- The database server has no way to read only a part of a file. The web server refuses a preview above 16 MiB from the size in the
  record, and reads a smaller file completely before it knows that it has no preview.
- The upload of a file continues while the page is covered, and its result shows only after the cover, in the same session. The end of the
  session stops it, and the page then lists it as perhaps saved.
- **An upload has two last checks.** The web server looks at the token and its role after it has the complete file, and at the session
  and the account directly before it sends the first byte to the database server. The database server checks the token again before
  it reads the file, and the rule of the role in the transaction that saves it. A sign-out, a new password or a removed account after the
  first byte does not stop the save. A history keeps the earlier file.
- An exported file has no protection. The browser puts it into its folder for downloads.
- Before the password changes, an old copy of `DB.web-accounts` opens with the password of its time.
- The memory of the token is empty after the session, but copies in buffers of the network libraries can stay for a time.
- A program of the same user can read all of this, and the database file too.

[docs/web-design.md](docs/web-design.md) names the published design behind each part, and each difference from it.

### Live frames

`honk frames` shows published charts in the pages of other websites. It is a program of its own and off until the owner
starts it. [docs/frames.md](docs/frames.md) shows how to use it.

- **It works only on the same computer.** It listens on `127.0.0.1` and `[::1]` and has no option for another address. It
  uses the name `frames.localhost`, which no other program of HonkDB uses, because browsers share cookies between the
  ports of one name. `Host` must be exactly this name and the port. Each of its commands
  refuses to run as root before it opens a file or a port.
- **Only a command on this computer publishes, changes or stops a frame.** There is no address for administration. The
  apps only write a file with the settings. The command does not trust this file: it checks each value, refuses a title
  with hidden characters, shows what other people will see, and asks at a real terminal. The file and the command have no
  token and no key, and the name of the file has nothing from the database. In the web app, this file waits for one more
  confirmation of the session, as each other file.
- **It can only read.** A frame has its own token with a role of the database and a last day. The program asks the server
  what the token can do before the first query, again within each minute, and after each change. A right that is unknown, a
  part that is missing, an answer that is cut off and another version of the server count as a right to write, and the
  frame then loses its numbers at once. A role that can save notes in the memory counts in the same way. A role that
  can only read them is accepted, because the server gives no note for a query of a role. The program has only three
  requests to the server: information, structure and query.
- **The definitions are private files**, in a folder that only the owner can open. A link, another owner or other rights
  are an error, and the frame then shows nothing. The program reads the definition again for each request.
- **A key, a pass and a session have 256 random bits each**, and the program keeps only their SHA-256. A new key is in a
  private file and never on the screen.
- **A key works only at a private Unix socket**, and the port has no address for it. Another program can take the port while
  this one does not run, but it cannot get into the folder of the socket. The program checks the folder and asks the system
  which user is at the other end, with the same code as `honk serve`. So the server of the website must run as the same
  user. A key that comes with the headers of a browser is refused.
- **A pass works one time and for 5 minutes**, for one frame and one version of it. It is after the hash sign of the
  address, so the browser does not send it with the address, and the page removes it first. A session has at most one hour
  and cannot get more. It ends earlier when its page asks nothing for 90 seconds, so closed pages do not fill a frame. Passes, sessions and numbers are only in the memory.
- **One website can show a frame.** The program reads its address and writes it again, and puts only this result into
  `frame-ancestors`. It must have `https`, or be `localhost` over HTTP with a port. The page permits only scripts, styles and
  requests of its own address, and has no cookie, no link and no message to other pages. `Origin` must be exact.
- **A refusal tells nothing.** An unknown, a stopped and an ended frame and a wrong pass get the same answer.
- **A stop is valid for the next request**, also when it came while the program was off. An open page clears itself after
  a refusal, or after 60 seconds without an answer. When the program cannot reach the database server for 60 seconds, it
  removes the numbers and refuses them.

### The numbers of a live frame

- **Numbers do not outlive the right to read them.** The program keeps the version of the structure that the role sees with
  each result, and compares it at each check of the token. After a change, it deletes the result, and an open page must
  load new numbers. The version also changes with the condition of a role. As a second limit, the numbers of a role with a
  condition are at most one hour old. The command says this before it publishes.
- **A frame shows only the fields that it had when it was published.** The definition has their names, also the name of the
  field that names a linked record. A field that somebody adds later is thus not in the frame, also when its name is `name`.
  An answer with another, a missing or an additional column is an error, and the frame then shows nothing.
- **A frame cannot use a field with files**, also not as the color of a 3D view. The program takes only the name of a file from an
  answer, so a reader never gets the hash of its content, with which somebody could test a guess about the file.
- **A changed computed field stops the frame.** A token with the role `write` can change the expression of such a field. So
  the definition also has the text of each computed field that the frame uses, and the program compares it with the
  database before the first query, after the last one, and at each check of the token. After a change the program deletes the
  numbers, and an open page is empty within about a minute. Only the owner's terminal tells the name of the field. The version of
  the structure is the old one again when somebody undoes a change, so it cannot tell a short one. So the queries have the
  published text and not the name of the field, and a short change has no effect on the numbers.
- **Groups with fewer than 5 records are not shown**, also not through a total or through an "Other" of one group. The numbers
  that leave the program have only the digits that the chart shows. The largest answer of a frame has the same limit as
  a plot of the web app: 8 MiB, two at one time, and their memory is taken before the program opens the rows. The stored
  results of all frames have at most 512 MiB together, with their names and numbers.
- **A frame that cannot read asks the database less and less.** After a failure that was much work it pauses for 5 seconds,
  and after each further one two times as long, up to 5 minutes. Such a failure is a time limit, a query that needs too
  much time or memory, no memory for an answer that is there, or a result with too much data. After all others, for example
  when the database server is away, a pause is at most 30 seconds. They do not make the long pause short again: only a
  result or a new publishing does. A reader who loads the page again and again, or leaves during a reading, changes nothing.
- **At most two frames read the database at one time.** The others wait in a row, each with one place, also when it has many
  readers. A reader who leaves gives up the place. The short checks of the tokens do not wait. One reading has at most 2
  minutes for all its requests. Then its connection ends, and its place is free, also when the server still sends.

### What live frames do not protect

- Everybody with a pass can see, copy and share the numbers. The website decides who gets one.
- A script on the page of the website can take the pass before the frame uses it.
- Between two checks of a token, its role can get a right to write. The program sends no write in this time, but another
  program with the same token could.
- After a change of the condition of a role, a frame can show the earlier numbers until the next check of its token.
- Who compares two readings of the data can see what a new record added. The steps of a histogram tell something about the
  smallest and the largest value. A plot of points and the 3D view of single records show single records, and a
  lowest or highest value is from one record. The command warns of this before it publishes.
- Readers who fill the memory of the program with their requests can cause the long pause of other frames: an answer that
  finds no memory counts as much work. Then these frames show nothing for up to 5 minutes.
- While the program is stopped, another program on this computer can take its port and show a false chart.
- A token with the role `write` can change the values in the records, and the frame then shows the new values.
- The name `frames.localhost` is tested only in Chrome.
- A program of the same user can read the token of each frame.

### Live views

A live view is one chart that people without an account can read, see [the guide](docs/live-views.md). `honk serve` makes its page with `--views`, and
[another program](#the-port-for-live-views) shows it.

- **Only a permitted token publishes, changes or stops a view:** an `admin` token, or one that the owner permitted with `honk user publish` on the
  computer of the database. A `write` token alone cannot do it, and an agent has no tool for it. A token with a role of the database cannot even see the list.
- **A view ends with the right of its token.** The server looks each 5 seconds. A removed token, an old one and one without the right stop their views, and
  the page is gone. When the server cannot read the list of views or the tokens, it takes all
  pages away, and makes no page until it can read both again.
- **No page has single records**, and groups with fewer than 5 records are not shown, as in a [live frame](#the-numbers-of-a-live-frame).
- **Nothing new goes out by itself.** The definition has the names of the groups and the formulas that the publisher saw. Another name goes into "Other", also
  when its group is large. Another formula, or another field for the name of a linked record, takes the page away. All queries of a page read one state of the database.
- **Two digits of each number** are the default. All digits with less than one hour between two readings need a second yes of the publisher.
- **A view cannot stop the database.** One thread reads one view at a time, for at most 10 seconds and with the memory of one query, and then waits for at
  least 10 times as long as the reading took. There are at most 50 views. A crash of a reading ends only this reading.
- **Pages end by themselves.** Each file has its last moment. After a new start, the server first takes away all pages of the earlier one.

What this does not protect:

- Who compares two pages can see what new records added together. Longer times and two digits make this harder, and do not prevent it.
- Who can write records can change the numbers. Who can change the schema can add a choice to a field, and its name can then be on a page.
- The settings, with the confirmed names, are beside the database in a private file. This file and the pages are not encrypted.

In the desktop app, the owner of a file publishes without a token. The app starts `honk views serve` only after a click, at an address of this computer, and
the program ends with the app. For a server, the app can only list, show, publish, stop and remove views through `honk app-link`, with the right of its token. It
gives a link to the browser only when the address has the form of a website.

### The port for live views

`honk views serve` sends finished pages to readers. It is the only program of HonkDB whose port can be for everybody, and it runs on the
computer of the database. So it has nothing worth taking:

- **It has no way to the data.** It knows no token and no key, opens no connection, and reads only the folder with the pages. `honk serve`
  writes this folder and never reads it. A reader never starts a query.
- **A stranger gets only a page whose name they know.** The name has 128 random bits. All other requests get one equal answer, also those with a
  parameter or with another method. There is no list. The network decides who reaches the port, and the program does not know its readers.
- **A page keeps its rules.** The website that can show it and its last moment are in the file of the page. The header forbids scripts, forms and
  other addresses. A page that is a link, too large or from another user does not go out.
- **It shows nothing without the server.** When the server gives no sign for one hour, or a sign from the future, all pages are gone.
- **One reader cannot take all places.** There are 256 connections, and 64 for one network. After 30 seconds, each one ends. All readers
  together get 1 MiB in a second, because a public port can cost traffic, and one network gets at most a quarter of it after a start of
  512 KiB. Behind a proxy or a load balancer, the port cannot tell its readers apart, so set limits there. Answers without a page get at
  most a quarter too, and never wait. The short answers have no limit of traffic: `busy`, `/healthz` and the refusal of a request that is
  not HTTP. The program writes no request to its log.

With the Debian package, systemd keeps the program apart from the database. **The port is closed until root enables `honkdb-views.socket`**, and then
it is open only on this computer:

- The program has a user of its own, who cannot open the database, its settings and its backups, and cannot change a page.
- systemd opens the port. The program has no network of its own.
- **A connection of a reader still belongs to the network of the machine**, and `connect` can point it at the database server or at the address where a
  cloud gives the login of the machine. So the calls `connect`, `sendto`, `sendmsg`, `sendmmsg` and `socket` are refused, and those of `io_uring`. The
  program sends with `write`.
- **It cannot take the port of the database server** while that one restarts, because `bind` and `listen` are refused too.
- It has 256 MiB of memory and a small part of the processors. When the memory of the machine is full, it ends before the database.

What this does not protect:

- **Without systemd, nothing keeps the program apart**, for example on macOS or when you start it yourself. It then accepts only an address of this computer.
- Who takes over the program can see all published pages and send wrong ones, also with a script, until it ends.
- The processor, the network line and the kernel of the machine are shared. Only a provider can stop a very large flood.

### Windows

From 0.4.1 on, all programs run on Windows too. **Most of their tests ran in Wine with the SSH program of Microsoft, and not on a real Windows computer.** These points
are different there:

- **The private socket is a port of `127.0.0.1`.** Its number and a new secret of 32 random bytes are in a file in `%LOCALAPPDATA%\HonkDB`. Before each
  connection, both programs prove that they know the secret, with HMAC-SHA256 and new random numbers from both sides. The secret never goes over the port.
  A program without it gets only random bytes, and a program in the place of the server gets no request.
- **The bytes after the proof are not encrypted.** A program that may capture the traffic inside the computer can read them, with the tokens. The driver
  Npcap, which comes with Wireshark, can give this right to all users of the computer. On the other systems, only root has it.
- Another user of the computer can keep 64 connections open without a proof, for 5 seconds each and again and again. Then no new connection works. This
  user gets no data.
- **Each connection to a database over SSH is one process `ssh.exe`,** which starts by its full path. It has no port on this computer, and does not follow
  forwardings from the configuration. Without a terminal, `ssh` asks nothing and refuses a new or changed key of the server.
- **The program changes the rights of a private key in one case.** Google's program gives its key file the entry `OWNER RIGHTS`, and `ssh.exe` refuses such a
  key. Before a connection with a selected key, the program gives you the right under your own name, and then removes this entry. Nobody else gets a right.
- When a program of HonkDB ends by force, its `ssh.exe` ends when the server closes the connection. While the server still sends or is silent, the process can
  stay. It is signed in, but it has no port and nobody holds its input.
- **The programs do not check the rights of files,** because Windows has other ones. A file has the rights of its folder. The private files are in the
  profile of the person: `%LOCALAPPDATA%\HonkDB`, `%APPDATA%\HonkDB` and `%USERPROFILE%\.honk`. A database, a certificate for `--server-cert`, a password file
  and the folder for a website need a folder that only trusted people can change. In a shared folder, another person can put a page between the live views,
  or a link into the folder of the website while a command writes it.
- The programs do not refuse to run as administrator, and an administrator can read all files.
- **The process that reads an uploaded file has weaker limits.** Its own allocator refuses more than 4 GiB of memory, and the web server ends the process after 90
  seconds. The system sets no limit for the time of the processor, for new processes and for new files. Memory that the system or a library in C takes is
  not counted. The program has no such library for uploaded files.
- The line editor that reads a password can leave copies of it in the memory of the program.
- The installer has no signature of its author. It is only for one person, uses no network, and stops while a program of HonkDB runs. The removal deletes only its
  own files by their names.

### Roles

A role such as `write orders where owner = me()` limits a client to some collections and records. The
engine applies it to each read and write, so no address of the server can forget it. A token with a role
that does not exist can do nothing. Hidden records do not come into a result, a total, a link, `has()`,
a file, a dry run or an error text, and the client cannot read the history, the plan of a query or
the triggers. The answer to its write has no number of the change and does not name a trigger.

A role whose rule does not work with the schema permits nothing. It never counts as no role, or as a role without a condition. Each request of its
clients gets the same error before the server reads a name or a record. A role that is gone gives this error too. `honk user add` makes no token for a
role that does not work when it can open the file. When it cannot, or when the role is not there, it says so. The other clients work. The owner sees the
role and the reason in the log, in `honk check` and in `honk describe`, and can correct or remove it.

Until then, only the owner can add or rename a collection or a field, or change a type, a list of choices, a computed field or the time zone. Another client gets one error for
all names, so it cannot make the role work again and cannot find out which name the rule needs. When a change by the owner makes the role work
again, the dry run names the role. A new field that does this needs a clear yes of the owner in `/v1/write`, in the commands and in the app. The question names the role
and what it can read and write. **Limit:** only a new field, an import, and the commands that rename a field or a collection ask. Each other change by the owner, such as a new collection, a computed field, or a rename over the API, doesn't ask. Its dry run in `/v1/write` names the role. The desktop app doesn't name it.

The server looks at the role before it reads the body of a request. For a write with an `Idempotency-Key`, it reads the body only for its hash, so
that a client can learn that its write is saved. It does so for a role that is gone and for one that does not work.

Only the owner sees the roles and their rules in `describe` and `/v1/rules`, over HTTP and in the MCP server. A client without a role of the database sees the
triggers and the scheduled actions there. A client with one does not.

Only the owner can change a computed field, a list of choices, a currency or the time zone when a role uses it in a condition, because the role can then show other
records. The dry run of the owner lists these roles. Another client gets an error without the name of the role.

A role permits a collection with all its fields, also the ones that somebody adds later. So a new field needs a clear yes when a
role can use the collection: the server answers `409 roles_can_use` without it, and the commands ask. The yes in a request is
`"roles_can_use": true`. Set it only after the owner of the database agreed. The server cannot check this: it accepts it from each token that
can change the schema. Put values that a role
must not see in their own collection. A client without the role `admin` that adds a field does not learn the names of the roles or of a saved
rule that stops it, only that there is one.

A [rename](docs/fields.md#rename-a-field-or-a-collection) gives no role another right. The server compares what each role means before and after
the change, with collections by their number and fields by their place, and saves nothing when something is different. A new
collection with the old name of another one does not belong to the roles of the old one. Only the owner can do a rename that changes the text of a role, a trigger
or a scheduled action, and only the owner can permit a second use of an old name. The web app never permits one. The name of a computed field that somebody
removed is an old name too. Others learn only that a name was used before, and not when or for what: only the owner sees the renames in the history. A file
keeps 1,000 old names, and 100 for the fields of one collection. The last 100 of the file and the last 10 of a collection are for the owner, so another
client cannot use up all of them. Old names stay in the file and in its history for good, so do not use the name of a person as a name of a field.

A client with a role can still learn this:

- The names of all fields in its collections, and the names of the collections that they link to.
- The `id` of a hidden record that one of its own records links to. All other fields of that record stay hidden.
  With this `id`, it can see which of its records link to the same hidden record, and count them.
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

The name of a user is the result of `me()`. Only the owner of the file and an admin can make a user.

It does not stop an attack that fills your network. Let only the addresses in that you need. With less than
512 MiB of memory, there is one place for queries and one for files, so one client can still delay the
others there. They then get "503" after 10 seconds. A body that arrives slowly has no place for a
query, a write or a file yet, and takes only the memory for the bytes that are here. Two tokens or more that send
large bodies at the same time can still delay the others. An `admin` token has its own places. One token has at most half
of the memory for complete requests, and of the one for answers, that the tokens without the role `admin` share.

These lists have the faults that we found and what we did: [the server](docs/reviews/server.md),
[the roles, triggers and scheduled actions](docs/reviews/roles.md), and
[the encryption](docs/reviews/encryption.md).

## What HonkDB does not protect

- **The file is not encrypted unless you choose it.** Without encryption, a person who can read the file
  can read the data. The [encryption](docs/encryption.md) is experimental. It does not find an earlier page or file that somebody put back. Use the
  disk encryption of your system too.
- **An old page at its own place is not found.** If a disk loses the write of one page and says
  nothing, the older page there still has a correct checksum. `honk check` finds this only when
  the older page does not fit the rest of the data.
- **The file is not signed.** The checksum finds damage and not a careful change. A person who can
  write a file without encryption can change the data.
- **A program that opens the file can do everything.** Only the server has tokens. The roles are
  for its clients, and not for a person who has the file.
- **A file from another person can have triggers and scheduled actions.** They can change or delete
  records of this file when you write to it or serve it. `honk describe FILE` shows them.
- **The hash of a file tells which file it is.** Queries, exports and the history have the SHA-256 of each file that the client can see. It does not
  give the content, but who has a copy of some file can find out that the database has the same one. Keep an export with hashes as private as
  the files.
- **HonkDB does not look for viruses in a file.** The name and the media type are only what the writer said.
  Treat a file from the database as you treat one from an e-mail.
- **Prompt injection has no complete solution.** An agent can still obey text in a record. Let it
  write only when you trust the data. [docs/mcp.md](docs/mcp.md#text-in-a-record-can-lie) tells what to do.
- **A note in the memory can have instructions for a later agent.** Studies put false notes into the memory of an agent in most of their tries, and no rule for a model stopped all
  of them. So the engine, and not the client, writes the name and the role of the writer into each note. A client cannot change a note of one with more rights. A note
  of a client with a role of the database comes to a client with more rights only when it asks for such notes, and only their number is in other answers. A client with a role gets neither the notes of another role nor their number. `describe` shows only notes of the owner. The order of
  the results depends only on the notes that the client can read. A client with a role learns nothing about notes for hidden collections, apart from the number of notes in the `id` of its
  next one, and the time of a recall. **Limits:** all clients with the role `write` trust each other, so one that obeys a planted text can write a note that all others read. The `space` of a note protects nothing. The search for
  secrets in a note knows only some forms. [Memory](docs/memory.md#a-note-can-lie) tells what to do.
  The desktop app shows a note as plain text, without links and pictures, and shows the codes of signs that nobody can see. Its graph and its counts use the same check
  of the rights as a recall, and a test compares both for each kind of client. A person without the right to the notes gets none
  of them there, and no button to write one. A note that a person corrects there gets the rights of the owner. So the window shows
  each part that it saves, and takes out signs that nobody can see. A person can still approve a false text without reading it.
- **A picture can have instructions for an agent.** `read_file` sends a PNG, JPEG, GIF or WebP as an image. The bytes decide
  what is a picture, and one with more than one frame gets an error. The server writes before each picture that it is data,
  but a model can still obey a text in it. The picture goes to the company that runs the model, with the place and other
  data in the file. Give such an agent a role with only the rights that it needs. `honk serve` reserves the memory
  for a picture until the client has it. Pictures always leave a part of this memory free, over all and for each token, but other
  answers can still wait, see the limit. A token has at most two pictures at a time, also one with the role `admin`. **Limit:** clients that
  read large pictures slowly can still make the pictures of other tokens wait, and these then get an error that says "try again".
  This takes two clients of two tokens with `--memory` from 256 to 465, three of three with 512, eight of four with 1024, and 17
  of nine with 2048. We calculated these numbers from the limits, and measured those for 256, 512 and 1024. A large picture that waits
  also holds back a tiny one of another token, for up to 10 s. With little memory, slow clients
  and a large waiting answer can delay the small answers of other tokens for up to 10 s. A token with the role `admin` did not wait and still gets its pictures, and nobody gets data of another token. Such a client can keep its answer for up to 4 minutes. Then its memory is
  free again, but the client can ask again. The server has no least speed for it yet, see S14 in [docs/release-ready.md](docs/release-ready.md#3-server).
  Large answers to queries use the same memory, and there each token can have a half. A picture that waited goes only to a
  token that is still valid with the same rights, and the wait ends when the client closes its connection. `honk mcp` keeps at
  most four pictures for a client that does not read them. A fifth one waits for up to 10 s and then gets the same error. Other
  answers have at most 40,000 bytes each, and no such limit.
- **An old `.xls` file can need much memory.** The library that reads it has no limit for the texts. So the import
  takes at most 32 MiB and 10 million cells. Save a file from somebody you do not know as `.xlsx`.
- **A deleted record stays in the history** until its days are over. `honk purge` removes it with its
  earlier values and files. It cannot change your backups. Only a client that can write reads the history, also
  with `as of` in a query.
- **Bytes of a deleted, changed or purged record can stay in the file**, in free pages and also in pages in use, until
  `honk upgrade` writes a new file. Parts of a value in an index can stay there too, and a backup that you make before the upgrade
  can have them. So run `honk upgrade`, then make a new backup and check it with `honk check`, and then delete the older copies, including the
  `.before-upgrade` file and older backups. Do not delete them until somebody has checked the new file. But keep a damaged file, also one that is now `.before-restore`, while newer data can be only in it.
  [Erase data](docs/after-purge.md) has the steps.
- **A restored backup does not have the later keys of safe writes.** A client that repeats a write after a restore can save it a second time.
- **The server trusts the clock of the computer.** When the clock is set back, a token whose last day is over works again until the clock is right.
  When it jumps forward, scheduled actions run early, so one that deletes old records can delete newer ones, and the history loses its old changes too
  soon. This is an open point for a later version.
- **The history is not a proof.** A person who can write the file can change the history too.
- A program with the rights of your user, and a fault in the operating system or in the graphics
  driver, are out of scope.

## How we test it

- `crates/honk-store/tests/hostile.rs` changes thousands of files, computes correct checksums and
  uses each operation. It is one of the normal tests.
- `crates/honk-core/tests/limits.rs` and `crates/honk-import/tests/limits.rs` test the limits.
- Ten fuzz targets take any file, query, pattern, import, Excel file, recipe, list of changes, list of ids,
  picture and change of an encrypted file. They need a nightly compiler and `cargo-fuzz`. The first one starts with real files:

  ```bash
  mkdir -p fuzz/corpus/file && cp crates/honk-core/tests/files/*.honk fuzz/corpus/file/
  cargo +nightly fuzz run file
  ```

- `scripts/check-all.sh` runs `cargo deny check`, which stops on known vulnerabilities, unknown sources and licenses
  that are not on the list in [deny.toml](deny.toml). `Cargo.lock` pins all versions.
