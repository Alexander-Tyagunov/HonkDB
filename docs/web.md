# The web app

`lobster web` lets people use a database of `lobster serve` in a browser on the same computer. For now it has only
the sign-in, the sign-out and the requests for data. The screens for records, import and charts are not ready.

## Start it

`lobster web` sends a token only to a server that it can check. These commands use a certificate for that. You need
`openssl` and a directory that only you can write to.

Make a database with example data, and a certificate:

```bash
lobster demo shop.lobster
```

```bash
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 30 -subj /CN=localhost -keyout server-private -out server-cert
```

```bash
chmod 600 server-private server-cert
```

Add a person. The command asks for a password of at least 12 characters:

```bash
lobster web-account add shop.lobster anna --role write
```

Start the database server, and then the web app in a second terminal:

```bash
lobster serve shop.lobster --listen 127.0.0.1:7600 --tls-cert server-cert --tls-key server-private
```

```bash
lobster web shop.lobster --server 127.0.0.1:7600 --server-cert server-cert
```

The second command prints an address such as `http://3f0c…9a.localhost:7700/`. Open it in a browser. Each start makes a
new address, so a bookmark does not work. `127.0.0.1:7700` and an old address show only an error. With `--tls-cert`,
use `https://localhost:7700/`, which does not change.

The program needs its port on `127.0.0.1` and on `[::1]`. If another program uses one of them, stop that program, or
select another port with `--listen 127.0.0.1:PORT`. With port 0, `lobster web` finds a free one.

Google Chrome is the only supported browser. The tests ran in Chrome 159. Safari and Firefox are not tested. A browser
without WebCrypto gets no form for the sign-in.

`--socket DIR` is for a server with a Unix socket. `lobster serve` cannot make this socket yet.

## Accounts

| Command | Result |
| --- | --- |
| `lobster web-account add DB NAME --role read` | Adds a person, and makes a token of the server for this person |
| `lobster web-account list DB` | Shows the names |
| `lobster web-account remove DB NAME` | Removes the person and the token. Open sessions end at the next request |

The role can be `read`, `write` or a role of the database, but not `admin`. An account ends after 365 days, or after
the time in `--days`. The accounts are in `DB.web-accounts`, and only its owner can read this file.

## What a session can do

A session ends after 30 minutes without a request and after 12 hours. A new password ends all sessions of the person
and replaces the token for the server.
After a session ends, the data leaves the page. When the same person signs in again on this page, it opens the same
collection with the same filter, or the same query text. Select **Change password** at the side to change the password.

The web app refuses operations that remove data for ever, and those that change roles, triggers, schedules, the
history or the time zone. Use the command `lobster` for them.

## Before you use it on a shared computer

Do not use `lobster web` without `--tls-cert` on a computer that other people use. The security review of the
protection against other programs on the same computer is not complete.

Without TLS, a browser cannot know which program answers. While `lobster web` is stopped, another program on this
computer can take the port. It can then:

- show a false page for the sign-in in a tab that is still open, and get the password,
- use what the browser stores for the old address, such as the key for the session. The session itself ended with the
  program.

It cannot reach the address of the next start. Close the tabs of `lobster web` when you stop it.

Use `--tls-cert` and `--tls-key` with a certificate that the browser trusts. `lobster web` refuses each address that is
not on this computer, also with TLS. [SECURITY.md](../SECURITY.md#the-web-app) has all protections and their limits.

## Test it in Chrome

With Node 24 and Google Chrome:

```bash
cargo build -p lobster-cli
```

```bash
node --test crates/lobster-cli/tests/browser/*.mjs
```

The tests use a new profile of Chrome, example data and no library.
