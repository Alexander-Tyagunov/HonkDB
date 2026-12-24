# The server

`lobster serve` gives one database to many programs and agents, over HTTP and MCP. To install it in a
cloud, start with [the install guide](deploy.md).

## Start

Make a database with the data of a shop, and start the server:

```bash
lobster demo shop.lobster
```

```bash
lobster serve shop.lobster
```

The server listens on `127.0.0.1:7600`, so only programs on the same computer can use it. It also takes the
same port on `[::1]`, the address of this computer in IPv6. If another program has one of the two, or
answers on that port, the server does not start. On a computer without IPv6, the log says so. If IPv6 comes
later, the server takes that address too, or stops. Use the address and not the name `localhost`. While the server
runs, no other program can open the file. Stop it with `Ctrl+C` or a SIGTERM: it finishes the
running requests first.

### A socket and no port

On Linux and macOS, the server can use a Unix socket:

```bash
lobster serve shop.lobster --socket ~/.lobster-run
```

The socket is the file `lobster.sock` in this folder. The server then has a port only when you add `--listen` too.

A port does not tell a client which program answers. While your server does not run, another user of the same computer can take
the port and wait for a token. Only programs of your own user can use the socket, and a client can check the user of the
server before it sends a token. Use the socket when other people have an account on the computer.

- The server makes the folder when it is not there. A folder that other users can open, that belongs to another user or that is a link is an error.
- The server closes a connection of another user without an answer. This is also so for `root`.
- After a crash, the next server removes the old socket. It never removes another kind of file, and never a socket on which a program answers.
- The name for `Host` is `lobster.sock`. The API, the tokens and the limits are the same as with a port.
- The path of the socket can have at most 103 bytes.
- With `--socket` and `--listen` together, 64 connections are only for the socket, and 448 for the port.

## Tokens

Each client sends a token: `Authorization: Bearer lob_...`

Make a folder for tokens that only you can open:

```bash
mkdir -p ~/.lobster && chmod 700 ~/.lobster
```

Write the token directly to a new file there. So it is not on the screen, not in the history of the shell and not in the
arguments of a program, which other users of the computer can see:

```bash
(umask 077 && set -C && f=~/.lobster/shop.header && [ ! -e "$f" ] && [ ! -L "$f" ] && token="$(lobster token add shop.lobster reader --role read)" && printf 'Authorization: Bearer %s\n' "$token" > "$f")
```

The command says "This is the only time that you see this token:" and shows no token, because it is in the file. When the
file exists already, the command prints nothing, stops with an error, makes no token and leaves the file as it is.

```bash
curl -q --noproxy 127.0.0.1 http://127.0.0.1:7600/v1/describe -H @"$HOME/.lobster/shop.header"
```

- `-q` must be the first option. Then `curl` does not read the file `.curlrc`, whose settings could write the token to
  another file.
- `--noproxy 127.0.0.1` is necessary when your computer uses a proxy. Without it, `curl` sends also this request to the
  proxy, with the token in clear text.
- A token with the role `read` reads the complete database. For less, use a role of the database, see below.
- Keep the file outside the folder of a project, so that it cannot go into Git. Never put a token in an address, in code
  or in a web page. For a program on a server, use the store for secrets of your cloud.
- `http://` is only for `127.0.0.1`. For another computer, the server needs [TLS](#open-it-to-other-computers).

| Role | A client can |
| --- | --- |
| `read` | describe the database and query it |
| `write` | also add, change and delete records, and add collections and indexes |
| `admin` | also make a backup, read the metrics, remove a record for ever and set how long the history stays |

For a client that must not see everything, make a role of the database. The server has the file open, so stop it first,
or use the app or `set_roles` with an `admin` token:

```bash
lobster role shop.lobster sales 'read orders'
```

Then use the name of the role when you make the token, for example `--role sales` and not `--role read`.

- Each part is `read` or `write`, the names of collections and, when only some records are for the
  client, `where` with a condition. A `;` starts the next part. `write` includes `read`. For example, with a field
  `owner` in the orders: `read products; write orders where owner = me()`.
- `me()` is the name of the token, for example `anna`. The condition can use the fields and the computed
  fields of the record, and not its links. When a calculation in it fails, for example because a
  number is too large, the record is hidden.
- A collection without a part does not exist for the client. A record that the condition refuses does
  not exist either: not in a total, not through a link and not in an error.
- The client cannot save a record that the condition for `write` refuses. It cannot choose the `id` of a
  new record, change the schema or read the history.
- Triggers and scheduled actions have the rights of the database, and not those of the client.
- `lobster query shop.lobster 'orders' --role sales --user anna` shows what anna sees.
- A changed role is valid for the next request. The app has the roles under Rules.

[SECURITY.md](../SECURITY.md#roles) lists what such a client can still learn.

`lobster token add` shows the token one time. It stops after 90 days, or after `--days N`, or never
with `--no-end`. `lobster token list` shows the names, and `lobster token remove` stops a token at
its next request. These commands work while the server runs, and also when all tokens are lost.

The tokens are in `shop.lobster.tokens` and not in the database. That file has only the SHA-256 of
each token. Backups do not have the tokens, so make new ones after a restore on another computer.

## An encrypted database

`lobster serve shop.lobster --key-file lobster.key` opens an [encrypted database](encryption.md). The
variable `LOBSTER_KEY_FILE` does the same. The key file belongs in the secret store of your cloud, and not
on the disk of the database: [the install guide](deploy.md#8-encrypt-the-database) shows how. The backups of
the server are encrypted with the same key. The token file is not encrypted.

## Requests

| Request | Role | Body | Answer |
| --- | --- | --- | --- |
| `GET /v1/info` | read | | the version of the server, the role of the token and the limits |
| `GET /v1/describe` | read | | collections, fields, links and indexes, as text |
| `GET /v1/schema` | read | | the same as JSON, for a program |
| `POST /v1/query` | read | `{"query": "...", "max_rows": 100, "zone": "Europe/Berlin"}`; only `query` is necessary. `params` has [values](#values-in-a-query) | columns, rows and statistics |
| `POST /v1/write` | write | `{"changes": [...]}` | the new ids, after the data is on the disk |
| `GET /v1/file?collection=bills&id=7&field=scan` | read | | the file, as a download |
| `PUT /v1/file?collection=bills&id=7&field=scan` | write | the bytes of the file, at most 25 MiB, and the header `Lobster-File-Name` | the number of the change |
| `POST /v1/history` | write | `{}`, or see [the history](#history-and-undo) | who changed what, when and why |
| `POST /v1/backup` | admin | | the name of the file and its records |
| `GET /metrics` | admin | | numbers for Prometheus |
| `POST /mcp` | read or write | MCP | tools for an agent |
| `GET /healthz` | | | `ok` while the program runs |
| `GET /readyz` | | | `ok` when it can answer queries |

```bash
curl -q --noproxy 127.0.0.1 http://127.0.0.1:7600/v1/query -H @"$HOME/.lobster/shop.header" -d '{"query": "orders | where total > 100 | take 3"}'
```

### Values in a query

Never join text from a person or another program to the text of a query. Write a name with a `$`, and send the value in
`params`. Then the value cannot change what the query does:

```json
{"query": "orders | where status = $status and total > $least | take 3", "params": {"status": "paid", "least": {"type": "decimal", "value": "99.50"}}}
```

[LobsterQuery](lobsterquery.md#parameters) has the types and the rules.

### Writes

A write is one transaction: the server saves all changes in the list, or none.

```json
{"changes": [
  {"op": "insert", "collection": "products", "record": {"name": "Lamp", "price": "19.90"}},
  {"op": "update", "collection": "products", "id": 7, "record": {"price": "24.50"}},
  {"op": "delete", "collection": "products", "id": 9}
]}
```

Decimals and amounts of money must be texts such as `"19.90"`, because many programs round a JSON number. In an
answer, whole numbers, links and ids are texts too, and `types` has the type of each field.

Add `"dry_run": true` beside `changes` to see the result before you save it. The server checks all
rules, saves nothing, and returns each record before and after. A changed record shows only the
fields that differ, and the computed fields are included:

```json
{"committed": false, "dry_run": true, "types": {"products": {"price": "decimal"}}, "records": [
  {"collection": "products", "id": "7", "before": {"price": "19.9"}, "after": {"price": "24.5"}}
], "more": 0}
```

It shows at most 100 records or 256 KiB, and `more` counts the others. Ids and automatic
numbers can be different later if another client writes first. Other writes wait during a dry run. A
schema change is checked, but its effect on existing records is not in the list.

`create_collection`, `create_index`, `set_rules`, `set_choices`, `set_numbers` and
`set_currency` change the schema:

```json
{"changes": [
  {"op": "create_collection", "collection": "users", "fields": [
    {"name": "email", "type": "string", "required": true, "unique": true},
    {"name": "plan", "type": "string", "default": "free"},
    {"name": "joined", "type": "date", "default": "today()"}
  ]},
  {"op": "set_rules", "collection": "products", "field": "name", "required": true}
]}
```

- `required` refuses null. `unique` refuses a value that another record has, and it makes an index.
  Records without a value do not conflict.
- A new record without a field gets its `default`, and the answer shows these values. A null that you
  write stays null.
- `set_rules` replaces all rules of the field. If records break the new rule, nothing changes, and the
  error gives their number and the first ids.
- `"type": "choice [draft, sent, paid]"` accepts only these texts. A sort uses the order of the list.
- `set_choices` changes the list, or gives a list to a text field. `choices` is the complete new list.
  `replace` gives a new choice, or null, for each old one that is not in the list:
  `{"op": "set_choices", "collection": "bills", "field": "status", "choices": ["open", "paid"], "replace": {"draft": "open"}}`.
  If a record has a value without a place in the list, nothing changes, and the error names the value.
- `"auto": "INV-{year}-{0000}"` gives each new record of a string field the next number, and the answer
  shows it. The numbers start again each year, or each month with `{month}`. A write that fails leaves
  no gap. Nobody can write or change a number, and a record that has one cannot be deleted.
- `set_numbers` starts this for an existing field, after the highest number in its records:
  `{"op": "set_numbers", "collection": "bills", "field": "number", "auto": "INV-{year}-{0000}"}`. Without
  `auto`, it stops the numbers. Then a client with a `write` token can change and delete the records.
- `"type": "money EUR"` is an exact amount. An amount with more digits than the currency has is an error.
  `{"op": "set_currency", "collection": "bills", "field": "total", "currency": "EUR"}` changes a decimal
  field to this type.
- `"type": "file"` stores a file such as a PDF or a photo. A small one can be in the record:
  `{"name": "a.pdf", "content": "<base64>"}` or `{"name": "a.txt", "text": "..."}`. For a large one, see
  [files](#files). An update without the field keeps its file, and null removes it.
- `checks` are conditions for each record, written as after `where`:
  `{"op": "set_checks", "collection": "bills", "checks": [{"condition": "total >= 0", "message": "the total cannot be negative"}]}`.
  `set_checks` replaces all of them, and `create_collection` also takes `checks`. A check uses only the
  fields of its record, and not `today()`. It must be true, so `total >= 0` also refuses a null: write
  `total = null or total >= 0` to accept it. If records break a new check, nothing changes.
- `default_expression` calculates a default from the other fields of a new record:
  `{"op": "set_rules", "collection": "bills", "field": "due", "default_expression": "issued + 14"}`. It
  can use `today()`, and stored fields that are not calculated themselves. A later change of `issued`
  does not change `due`. The answer to the insert has the value.
- `computed` are fields that a query computes, and nobody can write them:
  `{"op": "set_computed", "collection": "bills", "computed": [{"name": "overdue", "expression": "status = \"sent\" and due < today()"}]}`.
  `set_computed` replaces all of them, and `create_collection` also takes `computed`. The expression
  uses only stored fields of its record.
- `{"op": "set_time_zone", "zone": "Europe/Berlin"}` sets the time zone of the database. It decides when a
  day starts, for `today()`, for the months of a report and for the year in automatic numbers. Saved
  times do not change. The rules of all zones are in the program: it never reads those of the computer.
- `unique_together` are groups of fields. Two records cannot have the same values in all fields of a
  group: `{"op": "set_unique_together", "collection": "budgets", "unique_together": [["customer", "month"]]}`.
  This replaces all groups, and `create_collection` also takes `unique_together`. A record with an
  empty field in the group does not conflict.
- `triggers` are writes that follow a write, see [lobsterquery.md](lobsterquery.md#triggers):
  `{"op": "set_triggers", "collection": "orders", "triggers": [{"name": "pay", "rule": "on update when …"}]}`.
  Only a token with the role admin can save them. The answer has `triggers` with what they did.
- `schedules` are writes at planned times, see [lobsterquery.md](lobsterquery.md#scheduled-actions):
  `{"op": "set_schedules", "schedules": [{"name": "late", "rule": "every day at 09:00 do …"}]}`. It replaces
  all of them, and only a token with the role admin can save them. The log has a line for each run, and
  `/metrics` has `lobster_schedule_runs_total`.
- `roles` limit clients to some records, see [Tokens](#tokens):
  `{"op": "set_roles", "roles": [{"name": "sales", "rule": "write orders where owner = me()"}]}`. It replaces all
  of them, and only a token with the role admin can save them.
- The server checks `unique` after the last change in the list, so two records can exchange a value.

An error has a code for programs, a message, and often a hint:
`{"error": {"code": "not_unique", "message": "...", "hint": "..."}}`. [The contract](api/README.md#errors) lists all
codes. The message does not show the values of a request or a record. To get them in `detail`, send the header
`Lobster-Error-Values: yes`.

| Status | Meaning |
| --- | --- |
| 400 | The request or the query is not correct. Nothing was saved |
| 401, 403 | The token is not valid, or its role is not sufficient |
| 404, 409, 422 | The record does not exist, there is a conflict, or a value or a rule refuses it. Nothing was saved |
| 413 | The request is too large |
| 421 | The server does not know the name in `Host`, see [below](#open-it-to-other-computers) |
| 429 | Too many requests, or too many wrong tokens. Wait for the time in `Retry-After` |
| 503 | The server is busy, and **it saved nothing**. Wait for the time in `Retry-After` |
| 507 | The disk is almost full |
| 500 | The server cannot use its file. See the log |

If the connection breaks before the answer, or an error comes from a proxy, the changes can be saved or not. An
answer of this server has the header `Lobster-Api-Version`. Look at the data before you send a write again.
Each answer also has `Lobster-Request-Id`, and the log has the same `id`.

## Files

A record with a field of the type `file` must exist first. To send a file, a client needs the role `write`. This makes a
second token for it, which ends after one day:

```bash
(umask 077 && set -C && f=~/.lobster/shop-write.header && [ ! -e "$f" ] && [ ! -L "$f" ] && token="$(lobster token add shop.lobster upload --role write --days 1)" && printf 'Authorization: Bearer %s\n' "$token" > "$f")
```

Send the bytes, and get them back with the token that only reads:

```bash
curl -q --noproxy 127.0.0.1 -T invoice.pdf "http://127.0.0.1:7600/v1/file?collection=bills&id=7&field=scan" -H "Lobster-File-Name: invoice.pdf" -H @"$HOME/.lobster/shop-write.header"
```

```bash
curl -q --noproxy 127.0.0.1 -o copy.pdf "http://127.0.0.1:7600/v1/file?collection=bills&id=7&field=scan" -H @"$HOME/.lobster/shop.header"
```

When you are done, stop the second token and delete its file:

```bash
lobster token remove shop.lobster upload && rm ~/.lobster/shop-write.header
```

The name is in a header, because proxies write addresses into their logs. In it, a character that is not ASCII,
and `%`, needs its `%` code as UTF-8. The ending of the name gives the media type, or send it as
`Content-Type`. A name cannot have a path. Nobody checks that the content agrees with the
name, so treat a file as you treat one from an e-mail. The answer always is a download of the type
`application/octet-stream`, also for HTML and SVG.

An agent has the tool `read_file` for files up to 256 KiB. Without a server, use
`lobster file put DB bills 7 scan invoice.pdf` and `lobster file get DB bills 7 scan copy.pdf`.

## History and undo

A new database keeps its history for 90 days. For an earlier one, start it with
`lobster history shop.lobster --keep 90`. Each request that writes is one change. Its answer has the
number, and `reason` beside `changes` tells the others why:

```json
{"reason": "the bank confirmed the payment", "changes": [
  {"op": "update", "collection": "orders", "id": 7, "record": {"status": "paid"}}
]}
```

`POST /v1/history` shows the newest change first. The name comes from the token, so a client cannot
write as another one:

| Body | Answer |
| --- | --- |
| `{"limit": 50, "before": 1200}` | the last changes, or those before a number |
| `{"collection": "orders", "id": 7}` | the changes of one record, with its values before and after |
| `{"change": 1841}` | the records of one change |

A query can also show earlier data: `orders as of "2026-12-01" | agg sum(total)`. It needs the role `write`
too. [LobsterQuery](lobsterquery.md#earlier-data) has the rules.

`{"op": "undo", "change": 1841}` in a write gives all records of that change their earlier values.
Send it with `dry_run` first to see them. An undo follows all rules, and you can undo it too. It fails
when a later change touched one of the records, or when the change also changed the schema.

Only a token with the role `admin`, or the owner of the file, can remove a part of the history:

| Operation | Command | Effect |
| --- | --- | --- |
| `{"op": "purge", "collection": "users", "id": 7}` | `lobster purge shop.lobster users 7` | deletes the record and all its earlier values. The log still says that it changed |
| `{"op": "keep_history", "days": 30}` | `lobster history shop.lobster --keep 30` | removes older changes, a part with each write. Without `days`, or with `forever`, it keeps all |
| `{"op": "remove_history"}` | `lobster history shop.lobster --keep none` | stops the history and removes all of it |

When a database of an earlier version has a rule with too many levels, the program refuses it and names
the rule. `lobster repair shop.lobster` lists such rules, and with `--remove` it removes them and keeps
the earlier file as `.before-repair`, which only its owner can read. No record changes.

A purge does not change your backups. Free pages of the file can also have the values until
`lobster upgrade` writes a new file, which keeps the earlier one as `.before-upgrade`.

## Connect an agent

**On one computer, use [`lobster mcp`](start.md#connect-an-agent) when no server has the file open.** The agent starts it
itself, so there is no port and no token. It only reads, unless you add `--allow-writes`, and `--role sales` limits it to a
role of the database.

When the server runs, an agent uses the address `/mcp` with a token. An agent with a `read` token does not see the
tools `write` and `history`.

### Claude Code with a server

These steps are for Claude Code on the same computer as the server.

**1. Make a role** with only the collections that the agent needs, see [Tokens](#tokens). This example uses the role
`sales`. A token with `--role read` reads the complete database, so use it only for an agent that needs everything.

**2. Write the token to a file** that only you can read, in the folder `~/.lobster` from [Tokens](#tokens):

```bash
(umask 077 && set -C && f=~/.lobster/shop.json && [ ! -e "$f" ] && [ ! -L "$f" ] && token="$(lobster token add shop.lobster claude --role sales)" && printf '{"Authorization": "Bearer %s"}\n' "$token" > "$f")
```

**3. Exclude the server from your proxy**, if your computer uses one. Without this step, Claude Code sends the token
to the proxy in clear text. Do it in the terminal before you start Claude Code:

```bash
export NO_PROXY="127.0.0.1,localhost${NO_PROXY:+,$NO_PROXY}${no_proxy:+,$no_proxy}" && export no_proxy="$NO_PROXY"
```

Many programs prefer the name in small letters, so this sets both. It keeps the names that either of them has now. To
keep the setting, add this to the `settings.json` of Claude Code. It can replace the names that you have now, so write
them there too, in both values:

```json
{"env": {"NO_PROXY": "127.0.0.1,localhost", "no_proxy": "127.0.0.1,localhost"}}
```

**4. Add the server** to your own configuration:

```bash
claude mcp add-json shop --scope local '{"type":"http","url":"http://127.0.0.1:7600/mcp","headersHelper":"cat ~/.lobster/shop.json"}'
```

- Do not put the server in the `.mcp.json` of a project. Each person who can change that file can send your token to
  another server.
- Read the `.mcp.json` of a project before you trust the project or approve its servers. A server there can run
  commands on your computer, and such a command can read your token.
- An agent that can read your files can also read the token. So the role is the limit of what it can do.
- The token stops after 90 days, or after `--days N`. To stop it at once, use `lobster token remove shop.lobster
  claude`, and then delete the file.
- Use `http://` only for `127.0.0.1`. Another address needs [TLS](#open-it-to-other-computers).

**What was tested:** these steps ran by hand, and not in an automated test, on macOS 27.2 with Claude Code 2.1.356.
Claude Code connected and showed the tools. A complete run with queries used the same settings through `--mcp-config`,
and not through `--scope local`. A proxy was tried only with `NO_PROXY` as `127.0.0.1,localhost` alone. The
line that sets both names did not run in this form, and nobody tested `no_proxy` in Claude Code. Nobody tried the steps
on Linux, on Windows or with other agents.

## Open it to other computers

Another address needs TLS, because a token on an open network is not a secret:

```bash
lobster serve shop.lobster --listen 0.0.0.0:7600 --tls-cert fullchain.pem --tls-key privkey.pem
```

The server accepts TLS 1.2 and 1.3, and looks for a new certificate every 5 s. When a proxy on the
same computer adds TLS, keep the address `127.0.0.1`. The option `--without-tls` permits another address without TLS: use
it only where nothing but that proxy can reach the address. A private network is not sufficient, because other computers
in it can read the token. For a proxy on another computer, use TLS here too.

Clients can use the server under its own address, a name in its certificate or a name that you give
with `--host`. If the certificate has `*.example.com`, give the whole name with `--host`. The server refuses all
others with the status 421, because a web page can make its own name point to your computer:

```bash
lobster serve shop.lobster --listen 0.0.0.0:7600 --host db.example.com --tls-cert fullchain.pem --tls-key privkey.pem
```

Repeat `--host` for more names. A proxy or a container can hide the address that a client used: then give this
address as a name too. `/healthz` and `/readyz` work with each name.

## Backups

Start the server with `--backup-dir DIR`. Each `POST /v1/backup` writes one complete copy there while
clients continue to write, and checks it. The name ends in `.partial` until the check is done. The
server refuses a backup when the disk does not have 1.25 times the size of the database free, and it
does not delete old copies.

Copy them to another place: a backup on the same disk does not help when the disk is lost.
[`deploy/lobster-backup.sh`](../deploy/lobster-backup.sh) does this each hour, and keeps three copies here.

To restore, stop the server:

```bash
lobster restore shop-20261223T055451Z.lobster shop.lobster --replace
```

This checks the backup before it changes anything, and keeps the earlier database as
`shop.lobster.before-restore`.

## The container

The image has only the program, runs as user 65532 and keeps its data in `/data`:

```bash
docker build -t lobsterdb .
```

```bash
docker run --rm -v lobster:/data lobsterdb demo /data/main.lobster
```

```bash
docker run -d --name lobster --read-only --cap-drop ALL --security-opt no-new-privileges --memory 1g --restart unless-stopped --stop-timeout 40 -p 127.0.0.1:7600:7600 -v lobster:/data lobsterdb serve /data/main.lobster --listen 0.0.0.0:7600 --without-tls
```

Make a token in a file, as in [Tokens](#tokens):

```bash
(umask 077 && set -C && f=~/.lobster/main.header && [ ! -e "$f" ] && [ ! -L "$f" ] && token="$(docker exec lobster lobster token add /data/main.lobster reader --role read)" && printf 'Authorization: Bearer %s\n' "$token" > "$f")
```

In a container, `127.0.0.1` is the container itself, so the server listens on all addresses there.
The part `-p 127.0.0.1:7600:7600` keeps it private to the computer, so `--without-tls` sends nothing over a
network here. Do not remove `127.0.0.1` from it without TLS.

On Linux, the server refuses NFS, SMB, FUSE and similar disks, because a lock or a sync can fail
there without an error. Use a local disk or a block volume of the cloud.

## Limits

| Limit | Value |
| --- | --- |
| Connections | 512, and 256 from one address. For IPv6, a /64 network is one address. With a socket, 64 of them are only for it |
| Time for the head of a request, a TLS handshake, or an idle connection | 10 s |
| Time for the body of a request | 30 s, and 120 s for a file. In each 10 s, 32 KiB or the end of the body must arrive |
| Time to send an answer to a slow client | 120 s, and at most 120 s more when it stops reading |
| Time for a query | 30 s |
| Size of a request | 4 MiB, and 25 MiB for a file. A load of many records can have 2 MiB with 256 MiB of memory, 14 MiB with 1 GiB, 126 MiB with 8 GiB, and at most 256 MiB |
| Values in the JSON of a request | 200,000, at most 100,000 in one list, and 64 levels. 50,000 for `/mcp` |
| Size of an answer | 16 MiB, 25 MiB for a file, and 40,000 bytes for an agent |
| Files at the same time | one for each 1.2 GiB of memory, at least 1 and at most 8. Others wait for 10 s |
| Requests of one token | `--rate`, 1,000 in a second without it, and twice as many at once |
| Wrong tokens of one address | 20, and then 1 in a second. After that, the address waits for 1 s, and up to 60 s. A valid token always works |
| Rows of a query | 1,000 without `max_rows`, and at most 100,000 |
| An agent | Fewer rows and calls, see [the MCP server](mcp.md#limits) |
| Queries at the same time | the number of processors, at most 16, and one for each 128 MiB of memory. Others wait for 10 s |
| Exports at the same time | two, or one with less than 512 MiB of memory or 4 processors. A token can have one. An export ends after 10 minutes, or after 30 s without progress |
| Loads at the same time | one. A token can also send only one. Others wait for 10 s |

While the server writes a load, other writes wait: in a test on a laptop at most 0.4 s for 14 MiB and 3.4 s for 126 MiB.

The server divides `--memory` in MiB, or 70% of the memory of its container or computer. A half is
for the rows and groups of queries, for exports and for loads, and one sixteenth for files. One file
needs 75 MiB, so with less than 1.2 GiB the queries give the rest. A query that needs more gets an error, and the others continue.
With a value below 512, the program can use about twice as much for a short time, because the system keeps memory
that the program gave back. Give such a container a limit of 512 MiB or more.

One token can use only a part of the connections, the memory for requests and answers, and the places for queries,
writes and files. So a client that sends its request slowly, or many of them, does not stop the others. Some places are
only for tokens with the role `admin`. With less than 512 MiB of memory, there is one place for queries and
one for files, and then a client can still delay the others.

## Watch it

The log on the standard error has one line of JSON for each request: the time, the route, the
status, the milliseconds, the address of the client, the name of the token and the size. It has no
token, no query and no value. After 20 lines for wrong tokens in a short time, one line has the number of the others. When nobody reads the log, lines are lost and the server continues:
`lobster_log_lines_lost_total` counts them.

These metrics need an alarm:

- `lobster_disk_free_bytes`: below 128 MiB, or 5% of a small disk, the server refuses new data with the status 507. Reading
  and deleting still work. A deleted record stays in the history, so this gives no space back. To get
  space, give the server a larger disk, delete records for ever, or keep the history for fewer days.
- `lobster_last_backup_timestamp_seconds`: the time of the newest checked backup.
- `lobster_requests_total` with a status of 500 or more.
- `lobster_oldest_snapshot_commits`: when it only grows, a long query keeps old pages in the file.

If a sync of the disk fails, nobody knows what is on the disk. The server then stops with an error, and
a new start continues from the last complete commit.
