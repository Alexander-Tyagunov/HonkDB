# Configuration

LobsterDB has no configuration file. Settings that belong to the data are in the database. All others are options of the
command that you start. A new database works without a change to any of them.

This page comes from the source code. No test runs its commands yet.

## Settings in the database

They stay in the file, so they are also valid in the app, on the server and in a backup.

| Setting | A new database | Change it |
| --- | --- | --- |
| Time zone: when a day starts, for `today()` and for reports | `UTC` | `lobster zone shop.lobster Europe/Berlin` |
| History: how long you can look back and undo | 90 days | `lobster history shop.lobster --keep 365` |

`--keep forever` never removes old states, so the file grows with each change. `--keep none` stops the history
and removes all changes from it. Only a backup can bring them back, so make a [backup](backup.md) before it. This older
backup still has the history.

To erase the history, `--keep none` alone is not enough. [After a purge or a deleted history](after-purge.md) has the
next steps in their order.

A shorter time also shortens how far you can undo a mistake.

## Options of the server

Without options, `lobster serve shop.lobster` listens only on this computer, at `127.0.0.1:7600`.

| Option | Without it | Use it |
| --- | --- | --- |
| `--listen ADDRESS:PORT` | `127.0.0.1:7600` | for another port, or for [other computers](server.md#open-it-to-other-computers) |
| `--socket DIR` | no socket | on Linux and macOS, for a socket that only programs of your own user can use. The server then has a port only with `--listen`, see [A socket and no port](server.md#a-socket-and-no-port) |
| `--host NAME` | clients use the address, or a name in the certificate | for another name, or an address that a proxy or a container hides. Write only the name, without `https://` and without a port. Repeat it for more names |
| `--web-address ADDRESS` | an agent cites a section or a record without a link | for [citations](agent-docs.md#citations) that a click opens, for example `https://localhost:7700`. `lobster web` then needs `--tls-cert`. `lobster mcp` has this option too |
| `--rate N` | 1000 | for another number of requests that one token can send in a second. 0 means no limit |
| `--tls-cert FILE`, `--tls-key FILE` | no TLS | for other computers. Always give both. The server takes a new certificate without a new start |
| `--backup-dir DIR` | the server makes no backups | for a folder that exists, best on another disk |
| `--backup-group-read` | only the user of the server can read a backup | for a service that runs as another user and takes the copies away. The folder must give its group to new files, and others must have no right in it: `chmod 2770`. Not on Windows |
| `--memory MIB` | the limit of the container or service, or 1024 | for more or less memory, from 256. More than 70% of the computer leaves too little for other programs |
| `--without-tls` | the server refuses an address for other computers without TLS | **Sends tokens and data unencrypted.** Use it only when a proxy on the same computer handles TLS, and nothing else can reach this address. Do not use it to skip the setup of a certificate. See [Open it to other computers](server.md#open-it-to-other-computers) |
| `--allow-network-disk` | the server refuses a network disk that it finds | not for data that you need: a lock or a sync can fail there without an error, and damage the file |

A changed option is valid after a new start.

## Options of the web app

`lobster web shop.lobster` needs `--socket`, or `--server` with `--server-cert`. It works on macOS and Linux, and only for
browsers on the same computer. [The web app](web.md) shows how to start it.

| Option | Without it | Use it |
| --- | --- | --- |
| `--socket DIR` | use `--server` | for a server that you started with the same `--socket DIR`, as the same user |
| `--server ADDRESS:PORT`, `--server-cert FILE` | use `--socket` | for a server that uses TLS. Always give both. No server with another certificate gets a token |
| `--listen 127.0.0.1:PORT` | `127.0.0.1:7700` | for another port. The program refuses an address that other computers can reach, also with TLS |
| `--tls-cert FILE`, `--tls-key FILE` | no TLS between the browser and the program | always on a computer that other people use, with a certificate that the browser trusts. Always give both |

The accounts have their own options: `lobster web-account add` takes `--role`, `--days`, and `--from FILE` for the
password.

## Encryption

These work with each command that opens a database. The encryption is [experimental](encryption.md).

| Setting | Effect |
| --- | --- |
| `--key-file FILE` | reads the key from this file |
| `--password-file FILE` | reads the password from this file |
| `LOBSTER_KEY_FILE` | a variable with the **name** of the key file, and not the key. An option replaces it |

It is the only variable that the program `lobster` reads for its settings.

## Files beside the database

For a database `shop.lobster`, these files can be in the same folder:

| File | What it is |
| --- | --- |
| `shop.lobster.tokens` | the names, roles and ends of the [tokens](server.md#tokens), with a hash and not the token. A backup does not have it |
| `shop.lobster.web-accounts` | the accounts of [the web app](web.md#accounts), with the token of each person, encrypted with their password. A backup does not have it |
| `shop.lobster.before-restore` | the database before a restore. Delete it when the new one is good. But keep a damaged file while newer data can be only in it |
| `shop.lobster.before-upgrade` | the database before an upgrade or a change of the encryption. After you encrypt a database, this file is **not encrypted** |
| `shop.lobster.before-repair` | the database before `lobster repair --remove` |
| `shop.lobster.tokens.new`, `shop.lobster.web-accounts.new` | exist for a moment while a command changes the tokens or the accounts |
| `shop.lobster.tokens.lock`, `shop.lobster.web-accounts.lock` | empty files that stop two commands from changing the same file at one time. They stay |

[Saved answers](format.md#saved-answers) names more files, which a command can leave when the computer stops.

On macOS and Linux, other normal users cannot read a new database, its token file or its file of accounts. On Windows,
they have the rights of their folder.
