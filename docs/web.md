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

Open `http://127.0.0.1:7700/`. `localhost` is a different address for the browser, and has its own sign-in.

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

A session ends after 30 minutes without a request and after 12 hours. A new password ends all sessions of the person.
The web app refuses operations that remove data for ever, and those that change roles, triggers, schedules, the
history or the time zone. Use the command `lobster` for them.

## Before you use it on a shared computer

Without TLS, a browser cannot know which program answers at `127.0.0.1:7700`. While `lobster web` is stopped, another
program on this computer can take the port. It can then:

- show a false page and get the password,
- leave a service worker in the browser, which shows a false page after `lobster web` is back,
- keep a tab open, which can use the next session after `lobster web` is back,
- use what the browser stores for this address.

Use `--tls-cert` and `--tls-key` with a certificate that the browser trusts. `lobster web` refuses each address that is
not on this computer, also with TLS. [SECURITY.md](../SECURITY.md#the-web-app) has all protections and their limits.
