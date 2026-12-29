# The server

`honk serve` gives one database to many programs and agents, over HTTP and MCP. To install it in a
cloud, start with [the install guide](deploy.md).

## Start

Make a database with the data of a shop, and start the server:

```bash
honk demo shop.honk
```

```bash
honk serve shop.honk
```

The server listens on `127.0.0.1:7600`, so only programs on the same computer can use it. It also takes the same port
on `[::1]`, the address of this computer in IPv6. If another program has the port on one of the two, or answers there,
the server does not start, see [Problems](problems.md#the-server-does-not-start). On a computer without IPv6, it uses
the first address alone, and the log says so. If IPv6 comes later, the server takes that address too, or stops. In a
client, write the literal address, such as `127.0.0.1`.

While the server runs, no other program can open the file. Stop it with `Ctrl+C` or a SIGTERM: it finishes the running
requests first.

Run the server as an ordinary user that owns only the database folder. As `root`, it starts with a warning.
Run each `honk` command on its database as this user too, such as `user add` or `restore`. A file that `root`
writes there belongs to `root`, and then the server cannot open it.

### A socket and no port

The server can use a private socket:

```bash
honk serve shop.honk --socket ~/.honk-run
```

The socket is the file `honk.sock` in this folder. The server then has a port only when you add `--listen` too.

A port does not tell a client which program answers. While your server does not run, another user of the same computer can take
the port and wait for a token. Only programs of your own user can use the socket, and a client can check the user of the
server before it sends a token. Use the socket when other people have an account on the computer.

- The server makes the folder when it is not there. A folder that other users can open, that belongs to another user or that is a link is an error.
- The server closes a connection of another user without an answer. This is also so for `root`.
- After a crash, the next server removes the old socket. It never removes another kind of file, and never a socket on which a program answers.
- The name for `Host` is `honk.sock`. The API, the tokens and the limits are the same as with a port.
- The path of the socket can have at most 103 bytes.
- With `--socket` and `--listen` together, 64 connections are only for the socket, and 448 for the port.

### A socket on Windows

Windows has no Unix socket with rights. There, `--socket` takes a free port of `127.0.0.1`, and writes its number and a new secret to a file in
`%LOCALAPPDATA%\HonkDB`, which only you, the system and administrators can read. Before the first request, both programs prove that they know the secret,
and none of them sends it. So a program of another user cannot use the socket, and cannot take the place of the server.

The programs of HonkDB do this by themselves. Your own program needs the steps of [the example for live frames](frames.md#the-example-on-windows).

**The requests are not encrypted.** Who may capture the traffic inside the computer can read them, also the tokens. Usually, this is only an administrator. The
driver Npcap, which comes with Wireshark, can give this right to all users. So select **Restrict Npcap driver's access to Administrators only** when you install it.

Another user can also keep the port busy, so that new connections fail. This user gets no data.

## Tokens

Each app sends a token: `Authorization: Bearer hnk_...` A person uses the keys of their computer and no token. [People and apps](users.md) shows
how to make the first admin, add a person, and give and remove rights.

Make a folder for tokens that only you can open:

```bash
mkdir -p ~/.honk && chmod 700 ~/.honk
```

Write the token directly to a new file there. So it is not on the screen, not in the history of the shell and not in the
arguments of a program, which other users of the computer can see:

```bash
(umask 077 && set -C && f=~/.honk/shop.header && [ ! -e "$f" ] && [ ! -L "$f" ] && token="$(honk user add shop.honk reader --role read)" && printf 'Authorization: Bearer %s\n' "$token" > "$f")
```

The command says "This is the only time that you see this token:" and shows no token, because it is in the file. When the
file exists already, the command prints nothing, stops with an error, makes no token and leaves the file as it is.

```bash
curl -q --noproxy 127.0.0.1 http://127.0.0.1:7600/v1/describe -H @"$HOME/.honk/shop.header"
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
| `admin` | also make a backup, read the metrics, remove a record for ever and set how long the history stays. An app needs a last day for this role |
| `backup` | only make a backup and read the metrics |

The notes of agents are hidden until you give [the right to them](users.md#notes-of-agents), for example with `--knowledge use`.

For a client that must not see everything, make a role of the database. The server has the file open, so stop it first,
or change it as an admin with your [key ring](users.md#your-key-ring) and [`ssh://HOST`](#use-it-from-your-computer-over-ssh) or with the operation `set_role`:

```bash
honk role shop.honk sales 'read orders'
```

Then use the name of the role when you make the token, for example `--role sales` and not `--role read`.

- Each part is `read` or `write`, the names of collections and, when only some records are for the
  client, `where` with a condition. A `;` starts the next part. `write` includes `read`. For example, with a field
  `owner` in the orders: `read products; write orders where owner = me()`.
- `me()` is the name of the token, for example `anna`. The condition can use the fields and the computed
  fields of the record, and not its links. When a calculation in it fails, for example because a
  number is too large, the record is hidden.
- To hide records by a word in a text, write `not note contains "secret"`. With `matches`, write `[\s\S]*` and not `.*`:
  `.*` stops at the end of a line, so a line break in the text would show the record.
- `contains` looks at upper and lower case. To ignore it, use `lower(note) contains "secret"`, or `(?i)` at the start
  of a pattern. Without it, `not note contains "secret"` shows a note with `Secret`.
- A collection without a part does not exist for the client. A record that the condition refuses does
  not exist either: not in a total, not through a link and not in an error.
- The client cannot save a record that the condition for `write` refuses. It cannot choose the `id` of a
  new record, change the schema or read the history.
- Triggers and scheduled actions have the rights of the database, and not those of the client.
- `honk query shop.honk 'orders' --role sales --user anna` shows what anna sees.
- A changed role is valid for the next request. The app has the roles under Rules.
- When the rule of a role does not work with the fields of the database, its clients get an error for each request, and the others work.
  `honk check` and the log at the start of the server name the role.
- `honk user add` looks for the role when it can open the file. It makes no token for a role that does not work, and it tells you when the role is not
  there. While a server has the file open, or when the file is encrypted, it cannot look, and says so. The server refuses the token until the role exists and works.

[SECURITY.md](../SECURITY.md#roles) lists what such a client can still learn.

`honk user add` shows the token one time. It stops after 90 days, or after `--days N`, or never
with `--no-end`. `honk user list` shows the names, and `honk user remove` stops a token at
its next request. These commands work while the server runs, and also when all tokens are lost.

The users are in `shop.honk.users` and not in the database. That file has only the SHA-256 of
each token. Backups do not have the users, so make new ones [after a restore](users.md#after-a-restore) on another computer.

## An encrypted database

`honk serve shop.honk --key-file honk.key` opens an [encrypted database](encryption.md). The
variable `HONK_KEY_FILE` does the same. The key file belongs in the secret store of your cloud, and not
on the disk of the database: [the install guide](deploy.md#8-encrypt-the-database) shows how. The backups of
the server are encrypted with the same key. The token file is not encrypted.

## Requests

| Request | Role | Body | Answer |
| --- | --- | --- | --- |
| `GET /v1/info` | read | | the version and the commit of the server, the role of the token and the limits |
| `GET /v1/describe` | read | | collections, fields, links and indexes, as text |
| `GET /v1/schema` | read | | the same as JSON, for a program |
| `GET /v1/rules` | read | | the triggers and scheduled actions, and for `admin` the roles |
| `GET /v1/views` | read | | the [live views](live-views.md). The apps use this |
| `POST /v1/views` | admin, or [permitted](live-views.md#who-can-publish) | what to do with a live view | its name, or a preview |
| `POST /v1/query` | read | `{"query": "...", "max_rows": 100, "zone": "Europe/Berlin"}`; only `query` is necessary. `params` has [values](#values-in-a-query) | columns, rows and statistics |
| `POST /v1/pattern` | read | `{"pattern": "...", "values": ["..."]}`, see [patterns](#try-a-pattern) | what the pattern means, and what fits |
| `POST /v1/recall` | read | `{"text": "refund"}`, see [the contract](api/README.md#memory) | notes of the [memory](memory.md) |
| `POST /v1/content` | read | `{"ask": "outline", "path": "index"}`, see [Read the content](website.md#read-the-content) | the types, drafts, versions and pages of a [website](website.md) |
| `POST /v1/write` | write | `{"changes": [...]}` | the new ids, after the data is on the disk |
| `GET /v1/file?collection=bills&id=7&field=scan` | read | | the file, as a download |
| `PUT /v1/file?collection=bills&id=7&field=scan` | write | the bytes of the file, at most 25 MiB, and the header `Honk-File-Name` | the number of the change |
| `POST /v1/history` | write | `{}`, or see [the history](#history-and-undo) | who changed what, when and why |
| `POST /v1/backup` | admin | | the name of the file and its records |
| `GET /metrics` | admin | | numbers for Prometheus |
| `POST /mcp` | read or write | MCP | tools for an agent |
| `GET /healthz` | | | `ok` while the program runs |
| `GET /readyz` | | | `ok` when it can answer queries |

```bash
curl -q --noproxy 127.0.0.1 http://127.0.0.1:7600/v1/query -H @"$HOME/.honk/shop.header" -d '{"query": "orders | where total > 100 | take 3"}'
```

### Values in a query

Never join text from a person or another program to the text of a query. Write a name with a `$`, and send the value in
`params`. Then the value cannot change what the query does:

```json
{"query": "orders | where status = $status and total > $least | take 3", "params": {"status": "paid", "least": {"type": "decimal", "value": "99.50"}}}
```

[HonkQuery](honkquery.md#parameters) has the types and the rules.

### Writes

A write is one transaction: the server saves all changes in the list, or none. [Parallel use](parallel-use.md) tells what
happens when several clients write at the same time.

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

The same request changes the schema: `create_collection`, `add_fields`, `create_index`, and operations for rules, choices, automatic
numbers, checks and computed fields. [Fields and rules](fields.md) shows each of them. The operations for the content of a website are in
[Website content](website.md#change-a-draft), and the answer has one member of `content` for each of them.

An error has a code for programs, a message, and often a hint:
`{"error": {"code": "not_unique", "message": "...", "hint": "..."}}`. [The contract](api/README.md#errors) lists all
codes. The message does not show the values of a request or a record. To get them in `detail`, send the header
`Honk-Error-Values: yes`.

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
answer of this server has the header `Honk-Api-Version`. Look at the data before you send a write again,
or give each write a key: with the header `Idempotency-Key` and 22 to 64 random characters, the server saves the write only once. For one hour, the same
request with the same key gets the first answer again, with the header `Honk-Replayed: yes`.
[The contract](api/README.md#the-key-for-a-safe-write) has the rules. **After the first write with a key, a HonkDB version before 0.2.0 cannot open the
database any more.** Make a backup before it when you perhaps need the older version.
Each answer also has `Honk-Request-Id`, and the log has the same `id`.

A program that has the token of an admin but does not need its rights can send the header `Honk-Most: write`. The server then does no more
for this request than for a token with the role `write`. Each other value is an error, and the header never gives a right. It is a draft.

## Files

A record with a field of the type `file` must exist first. To send a file, a client needs the role `write`. This makes a
second token for it, which ends after one day:

```bash
(umask 077 && set -C && f=~/.honk/shop-write.header && [ ! -e "$f" ] && [ ! -L "$f" ] && token="$(honk user add shop.honk upload --role write --days 1)" && printf 'Authorization: Bearer %s\n' "$token" > "$f")
```

Send the bytes, and get them back with the token that only reads:

```bash
curl -q --noproxy 127.0.0.1 -T invoice.pdf "http://127.0.0.1:7600/v1/file?collection=bills&id=7&field=scan" -H "Honk-File-Name: invoice.pdf" -H @"$HOME/.honk/shop-write.header"
```

```bash
curl -q --noproxy 127.0.0.1 -o copy.pdf "http://127.0.0.1:7600/v1/file?collection=bills&id=7&field=scan" -H @"$HOME/.honk/shop.header"
```

When you are done, stop the second token and delete its file:

```bash
honk user remove shop.honk upload && rm ~/.honk/shop-write.header
```

The name is in a header, because proxies write addresses into their logs. In it, a character that is not ASCII,
and `%`, needs its `%` code as UTF-8. The ending of the name gives the media type, or send it as
`Content-Type`. A name cannot have a path. Nobody checks that the content agrees with the
name, so treat a file as you treat one from an e-mail. The answer always is a download of the type
`application/octet-stream`, also for HTML and SVG.

A query returns the name, the type, the size and the SHA-256 of a file, and never its content. A client can send the hash back, so that it
[replaces only the file that it read](api/README.md#replace-only-the-file-that-you-read). Keep a hash as private as the file: who has a copy of
some file can compare its hash and find out that you have the same one. This is also so for an export, because it has the hashes.

An agent has the tool `read_file` for files up to 256 KiB, and for [pictures](mcp.md#pictures) up to 3,500,000 bytes. A
long file comes in parts, and each part fits into an answer of 40,000 bytes, see
[the tools of the MCP server](mcp.md#tools). Without a server, use
`honk file put DB bills 7 scan invoice.pdf` and `honk file get DB bills 7 scan copy.pdf`.

## History and undo

A new database keeps its history for 90 days. For an earlier one, start it with
`honk history shop.honk --keep 90`. Each request that writes is one change. Its answer has the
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
too. [HonkQuery](honkquery.md#earlier-data) has the rules.

`{"op": "run", "action": "update orders where id = 7 set status = \"paid\""}` in a write runs [an action](honkquery.md#change-records-by-hand)
of HonkQuery. It must be the only change of its request. It needs a token with the role `write` or `admin` and without a role of the
database. The answer has `ran` with the number of records. (Draft)

`{"op": "undo", "change": 1841}` in a write gives all records of that change their earlier values.
Send it with `dry_run` first to see them. An undo follows all rules, and you can undo it too. It fails
when a later change touched one of the records. The schema always stays as it is, see
[Change a collection](fields.md#change-a-collection).

An undo can need more memory than the write that it takes back. When the server answers `write_too_large`, nothing was saved. Then
stop the server and run `honk undo shop.honk 1841`, which does not have this limit. [Limits](limits.md#a-large-undo) has an example.

Only a token with the role `admin`, or the owner of the file, can remove a part of the history:

| Operation | Command | Effect |
| --- | --- | --- |
| `{"op": "purge", "collection": "users", "id": 7}` | `honk purge shop.honk users 7` | removes the record, and its earlier values from the history. The log still says that it changed. `honk upgrade` must follow |
| `{"op": "keep_history", "days": 30}` | `honk history shop.honk --keep 30` | removes older changes, a part with each write. Without `days`, or with `forever`, it keeps all |
| `{"op": "remove_history"}` | `honk history shop.honk --keep none` | stops the history and removes all changes from it. `honk upgrade` must follow |

When a database of another version has a rule that this one refuses, the program does not open it and
names the rule and the reason: too many levels, too many patterns, or a pattern that is too large or
wrong for this version. `honk repair shop.honk` lists such rules, and with `--remove` it removes
them and keeps the earlier file as `.before-repair`, which only its owner can read. No record changes.
Then write the removed rules again: until then, no write is tested by a removed check, and a token with
a removed role does not work.

A purge does not change your backups, and parts of removed values can remain in the file until `honk upgrade` writes
a new one. The upgrade keeps the earlier file as `.before-upgrade`. These old files still have the data. Do not delete
them until somebody has checked the new file, and it has a new backup without damage. But keep a damaged file, also one
that is now `.before-restore`, while newer data can be only in it. Other records can also have a copy of the value, for
example from a trigger. [After a purge or a deleted history](after-purge.md) has all steps in their order. The answer to
`purge` and `remove_history` names them in `note`.
[Step 7](erase.md#7-remove-what-came-back-and-copies-of-the-value) of the steps for a damaged file says how to find such
copies. Begin there at the words "The erased value can also be in other records".


## Try a pattern

`POST /v1/pattern` explains a [pattern](honkquery.md#patterns) in plain words and tries it. It changes nothing.

```json
{"pattern": "[A-Z]{2}-\\d+", "values": ["DE-1", "DE"], "column": {"collection": "orders", "field": "status"}}
```

- `parts` has one line for each part of the pattern, and `values` one result for each text. `stops_at` is the byte of
  the first character that does not fit. Without it, the text ends too early.
- With `column`, the pattern runs on all values of the field: `fits`, `breaks` and `empty` are numbers of records,
  and `examples` has the first 20 that do not fit. `condition` is the text for a check, when nothing breaks it.
- A token with a role of the database gets only the records that it can see. Others can still break the rule.
- One request tries at most 20 texts with 64 KiB together, and has the time and the memory of a query.
- `honk pattern '[A-Z]{2}-\d+' DE-1 --db shop.honk --field orders.status` does the same without a server.

## Connect an agent

**On one computer, use [`honk mcp`](start.md#connect-an-agent) when no server has the file open.** The agent starts it
itself, so there is no port and no token. It only reads, unless you add `--allow-writes`, and `--role sales` limits it to a
role of the database.

[The MCP server](mcp.md) has the tools, the rights and the limits for both ways.

When the server runs, an agent uses the address `/mcp` with a token. An agent with a `read` token does not see the
tools `write` and `history`.

### Claude Code with a server

These steps are for Claude Code on the same computer as the server.

**1. Make a role** with only the collections that the agent needs, see [Tokens](#tokens). This example uses the role
`sales`. A token with `--role read` reads the complete database, so use it only for an agent that needs everything.

**2. Write the token to a file** that only you can read, in the folder `~/.honk` from [Tokens](#tokens):

```bash
(umask 077 && set -C && f=~/.honk/shop.json && [ ! -e "$f" ] && [ ! -L "$f" ] && token="$(honk user add shop.honk claude --role sales)" && printf '{"Authorization": "Bearer %s"}\n' "$token" > "$f")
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
claude mcp add-json shop --scope local '{"type":"http","url":"http://127.0.0.1:7600/mcp","headersHelper":"cat ~/.honk/shop.json"}'
```

- Do not put the server in the `.mcp.json` of a project. Each person who can change that file can send your token to
  another server.
- Read the `.mcp.json` of a project before you trust the project or approve its servers. A server there can run
  commands on your computer, and such a command can read your token.
- An agent that can read your files can also read the token. So the role is the limit of what it can do.
- The token stops after 90 days, or after `--days N`. To stop it at once, use `honk user remove shop.honk
  claude`, and then delete the file.
- Use `http://` only for `127.0.0.1`. Another address needs [TLS](#open-it-to-other-computers).

**What was tested:** these steps on macOS 27.2 with Claude Code 2.1.356, which connected and showed the tools. A complete
run with queries used the same settings through `--mcp-config`. The proxy test had `NO_PROXY` as `127.0.0.1,localhost`.

## Use it on the same computer

A server has its database file open, so no other command can open the file. Give the command the address of the server instead:

```bash
honk shell unix:$HOME/.honk-run
```

| Address | For |
| --- | --- |
| `unix:DIR` | a server with [`--socket DIR`](#a-socket-and-no-port). Use this one when you can |
| `https://127.0.0.1:7600` | a server with TLS. `--server-cert FILE` has its certificate, and no other server gets the token |
| `http://127.0.0.1:7600` | a server without TLS |

A person who [joined the server](users.md#your-key-ring) types the password of the key ring, and nothing else. With two names at one server, write
the name in the address, or use `--login NAME`:

```bash
honk shell https://anna@127.0.0.1:7600
honk shell unix:$HOME/.honk-run --login anna
```

Without an entry in the key ring, the command asks for a [token](#tokens), or reads it from the private file of `--token-file FILE`. Your role at the
server decides what you can read and change.
The addresses work with the commands of the next section. `honk web-view` takes only `unix:` and `https://` here, and only after this computer
[joined the server](users.md#your-key-ring). Without a port, it is 7600.

- **At `http://`, nothing proves which program answers.** While your server is stopped, another user of the computer can take the port, and
  then gets your token. A socket and a certificate prevent this. So nobody can sign in with a key ring over `http://`.
- `http://` and `https://` work only with `127.0.0.1` or `localhost`. For another computer, use `ssh://HOST`.

## Use it from your computer over SSH

When the server runs on another computer and you can reach that computer with `ssh`, use `ssh://HOST` in the place of the
database file:

```bash
honk shell ssh://HOST
```

**To write all of it only one time,** [save the connection](#save-a-connection) and use `saved:NAME` in the place of `ssh://HOST`.

`HOST` is what you give to `ssh`: a name from `~/.ssh/config`, or an address such as `anna@db.example.com:2222`. This works
with these commands:

| Command | Effect |
| --- | --- |
| `honk shell ssh://HOST` | runs queries and changes interactively |
| `honk write ssh://HOST ACTION` | [changes records](commands.md#change-records) with one line of HonkQuery |
| `honk query ssh://HOST QUERY` | runs one query and prints JSON |
| `honk describe ssh://HOST` | shows the collections, fields, links and indexes |
| `honk export ssh://HOST QUERY -o FILE` | writes a file on your computer |
| `honk history ssh://HOST` | shows who changed what. The token needs the role `write` |
| `honk web-view ssh://HOST` | opens [the web app](web.md#open-a-database-on-another-computer) in your browser |
| `honk import ssh://HOST FILE` | imports a file of your computer |
| `honk file put`, `file get` | saves a file in a record, or writes it to your computer |
| `honk undo`, `zone`, `field`, `collection`, `schema apply`, `memory` | do the same as with a file |
| `honk purge`, `history --keep` | remove data for ever. The token needs the role `admin` |

First `ssh` connects, and asks for a password when it needs one. Then the command asks for a [token](#tokens) of the
server. The token decides what you can read and change. It is only in the memory of the command. The server needs no
open port and no other option, because the connection goes to `127.0.0.1` on its computer.

| Option | Effect |
| --- | --- |
| `--token-file FILE` | reads the token from a private file and does not ask |
| `--server-port PORT` | uses another port than 7600 on the other computer |
| `--server-cert FILE` | is the certificate of a server that uses TLS. No other server gets the token |

Some things to know:

- HonkDB starts the `ssh` of your system, so your keys, your agent and `~/.ssh/config` work as usual. It turns off a shared
  connection (`ControlMaster`), the forwarding of your agent, and commands at the start of a connection. Other
  forwardings in `~/.ssh/config` stay on, and when one of them fails, the connection fails.
- A new computer needs your answer to the question about its key. Without a terminal, `ssh` asks nothing: connect one
  time by hand first.
- SSH proves the computer and not the program at the port. Another user of that computer can take the port while the server is
  stopped, and then gets the token. `--server-cert` prevents this.
- When the connection ends, the command ends too, and does not connect again.
- A command sends a change one time. When the connection ends before the answer, or you stop the command, it says that nobody knows
  if the change is saved. Look with `honk history ssh://HOST` before you try again.
- For daily work, use a token with the role `write`. Make an `admin` token only when you need it, for a short time: `--days 1`.
- `purge`, `history --keep` and an action with `where true` ask first and name the computer. `schema apply` asks when its file has one of
  them, also in a trigger or a scheduled action. A script needs `--yes`.
- An import that is too large for one request sends new collections, fields and indexes first. It says so. The records are always one
  transaction. It cannot replace files in old records.
- `field add` and `import` ask when a role can use the new fields. Only an `admin` token shows the names of the roles.
- `schema apply` has [the limits of the server](limits.md), and not the ones of the command with a file.
- `memory forget` needs `--note-version`, the version that `memory recall` shows, because others can write at the same time.
- `query` prints the JSON of [the server](#requests), which has whole and decimal numbers as texts, and at most 100,000 rows.
- `trigger`, `schedule` and `role` need an `admin` token for a change, and `role` also for its list. They change one entry and keep the
  others, so two people can work at the same time.
- `role` shows the old and the new rule and asks. `trigger` and `schedule` ask when an action has `where true`. A script needs `--yes`.
- The commands that need the file itself, such as `backup` and `token`, run on the computer with the file.

### Save a connection

The command, the desktop app and [the web interface](web.md#your-saved-connections) have one list of saved connections. What you save in one of them is there
in the others:

```bash
honk connection add shop --ssh anna@203.0.113.10 --ssh-key ~/.ssh/id_ed25519
honk connection list
honk connection open shop
honk connection remove shop
```

`add` asks for the token, connects one time, and saves only a connection that works. After that, `saved:shop` stands for the complete connection, in all commands
of the table above:

```bash
honk query saved:shop 'orders | take 3'
honk web-view saved:shop
```

| Option of `add` | Effect |
| --- | --- |
| `--host ADDRESS`, `--port PORT` | the address and the port of the server. With `--ssh`, the address is the one that the SSH host sees, and `localhost` without this option |
| `--ssh USER@ADDRESS:PORT` | connects through SSH, with the real address of the machine |
| `--ssh-key FILE`, `--ssh-password` | the private key, and a question for the password or for the passphrase of the key |
| `--new-token` | makes a token on your own server, see [Where the token comes from](#where-the-token-comes-from) |
| `--token-file FILE` | reads the token from a private file |
| `--google-project ID --google-zone ZONE` | uses the tunnel of Google Cloud. `--ssh` then has the name of the machine |
| `--ssh-proxy COMMAND` | uses your own command for the tunnel, for example of AWS, see [A server without a public address](#a-server-without-a-public-address) |
| `--server-cert FILE` | is the certificate of the server |
| `--yes` | agrees to a new user of the database and a key at Google. Without it, the command asks |

A saved connection does not read `~/.ssh/config`, except one that version 0.4.0 saved. A token with the role `admin` is refused.
[Where the token is saved](#where-the-app-keeps-the-token) is the same as for the app.

`honk connection list` shows the name, [where the database is](#where-a-database-is) and the address. With `--json`, each line is an object for another program:

```json
{"name":"shop","address":"saved:shop","where":"GCloud","host":"honk","port":7600}
```

`address` is what a command takes as the database. A file has `path` in place of `host` and `port`. The list never has a token, the user or the key of SSH, or the text of an
own command. It also has no role, because only the server knows the role of a token.

### In the desktop app

The desktop app opens the same database in its own windows. You need no terminal, no entry in a settings file and no name that only your computer
knows. Select **Connect to a cloud database** on the start page or under **Add a database**. The form has these steps:

1. Select how you reach your database: **Log in via cloud provider**, **SSH**, **Address and token** or **Another tunnel**.
2. Fill in the few fields of this way. One line above the button says what comes next. All other fields are under **Advanced**.
3. When the line says **Ready to connect**, select **Connect**. When this also changes something at the server or at Google, the form says so
   above the button, before you click.

The app then shows each step of the connection with its time, and opens the database. From then on, one click on the name opens it, also after a
restart. **Edit** in the menu of the database changes each value.

#### Fill in the form

For **Log in via cloud provider**, see [the next part](#log-in-via-cloud-provider).

With **Address and token**, the server answers at a public address:

| Field | Value |
| --- | --- |
| Host, port | the address of the server, such as `203.0.113.10` or `db.example.com`, and the port of `honk serve`: 7600, or the one that you selected |
| Token | the key to the database, see [Where the token comes from](#where-the-token-comes-from) |

Most servers let nobody reach the port of the database from outside. With **SSH**, you need these values, and no token:

| Field | Value |
| --- | --- |
| SSH host | the public address of the machine, as the page of your cloud shows it |
| SSH user | your user on that machine |
| SSH password | the password of this user, or the passphrase of your private key |
| Private key | a key from your `.ssh` folder, or another file. Without one, `ssh` uses the usual one or the password |

With each way, you can also give the connection a name and a color. They are only for you, see
[Several databases in one window](install.md#several-databases-in-one-window). With a cloud provider, the name of the server is there already.

Under **Advanced** are the fields that most people leave as they are:

| Field | Value |
| --- | --- |
| SSH port | 22 when you did not select another one |
| Database host, port | the address of the database, as the SSH host sees it. `localhost` is right when both are on one machine |
| Token | with SSH: one that you have already. Without it, HonkDB makes one |
| Certificate | without SSH, only for a server with its own certificate. No other server gets the token |

The first time, the app shows the fingerprint of the SSH host. Compare it with the one that your cloud or the owner of the server shows, and
select **Trust and connect**. When another computer answers at that address later, the app refuses it.

The app does not read `~/.ssh/config`. Only connections that version 0.4.0 saved still use it.

### Log in via cloud provider

With this way, you need no address, no key and no user name. It works for a machine on Google Cloud, also without an external address. For AWS, Azure and each
other server, use **SSH** or [another tunnel](#a-server-without-a-public-address). The form has three steps:

1. **Provider:** the app shows the Google account of this computer. When there is none, Google's page opens in your browser. **Use another account** changes it.
2. **Project:** select the project. When your account sees only one, it is selected already. The next time, the form starts with your last project.
3. **Database:** select your server. The machines with HonkDB come first, and all others are under **Other machines**. When there is only one with HonkDB, it is
   selected already.

With more than eight projects or machines, a field above the list finds one by a part of its name. **Look again** asks Google again.

**The app only reads these lists.** It connects to no machine and changes nothing at Google before you select **Connect**. The form shows above the button what
**Connect** changes: Google then accepts a key of this computer. A key that Google's program makes has no passphrase, and a key of the project opens each machine
there that takes the keys of the project.

**How the app knows which machine has HonkDB:** it has the label `honkdb`, or a disk with the device name `honk-data` as in
[our guide](deploy-gcp.md#4-the-machine), or you opened it before on this computer. This is a help and no proof, because each person who can change the project can set a label. When
no machine has such a mark, the form shows all machines that run.

| The form says | What to do |
| --- | --- |
| Google's program `gcloud` is not on this computer | [install it](https://cloud.google.com/sdk/docs/install), and then select **Look again**. Only this way needs it |
| You are not signed in to Google, or the sign-in ended | select **Sign in to Google**. The selected project and server stay |
| This account sees no project | use another account, or ask the owner of the project for access |
| No machine runs in this project | start the server in the Google Cloud console, or select another project |
| A project is not in the list | the list has the first 1,000. Select **Enter the names by hand** |

For **Enter the names by hand**, the page **Compute Engine > VM instances** of the Google Cloud console shows the name and the zone of the machine, and the list of
projects at the top of the page shows the project ID.

### Where a database is

Each database in a list has a word that says where it is. The desktop app, the web interface and `honk connection list` show the same word:

| Word | The database |
| --- | --- |
| Local | a file or a server on this computer |
| GCloud | on Google Cloud: you selected it with your account, or its tunnel uses `gcloud` |
| AWS | on AWS: its tunnel uses `aws`, or its address ends with `.amazonaws.com` |
| Azure | on Azure: its tunnel uses `az`, or its address ends with `.cloudapp.azure.com` or `.cloudapp.net` |
| Cloud | on another server |

The word comes from the way of the connection. You cannot change it, and your own name and color stay as they are. An address such as `203.0.113.10` or your
own domain says nothing about the cloud, so the word is then **Cloud**, also for a server on AWS.

### Where the token comes from

A token is the key to one database. It starts with `hnk_`, it belongs to one user, and it ends after 90 days. The server shows it one time and
saves only its fingerprint, so nobody can look it up later. There are three ways to get one:

- **The server is yours, and you connect through SSH:** you need none. The form says above the button what **Connect** does: it makes a new
  user for this computer, with the role `write` and an end after 90 days, and saves its token. This needs a
  server from [our package for Ubuntu and Debian](install.md#ubuntu-and-debian), and an SSH user who is root or can use `sudo`. With another
  server, the app says so and shows the field for a token. When the token
  ended, the app shows **Get a new access**, which does the same again.
- **The server is of another person:** ask that person for a token with the role `read` or `write`, and paste it.
- **You run the server in another way,** such as with Docker or with `honk serve` in a terminal: make the token there, with the path of your
  database, and paste what the command prints:

  ```bash
  honk user add shop.honk desktop --role write
  ```

The desktop app refuses a token with the role `admin`. See [Tokens](#tokens) for the roles.

### A server without a public address

Two ways are for a server that has no address of its own: [your account at a cloud](#log-in-via-cloud-provider), and a tunnel of your own.

- **Another tunnel:** a program on your computer that connects its input and output with the SSH host, the same as `ProxyCommand` of `ssh`. `%h` is
  the SSH host, and `%p` the port. For AWS Session Manager, write the ID of the instance as the SSH host, and this command:

  ```text
  aws ssm start-session --target %h --document-name AWS-StartSSHSession --parameters portNumber=%p
  ```

  The app starts this command with your rights, each time that it connects. Write only a command that you know, and no password in it: other
  users of your computer can see the command while it runs.

For Azure Bastion, `az network bastion tunnel` opens a port on your computer. While it runs, select **SSH**, with `localhost` as the SSH host, and that
port as the SSH port under **Advanced**.

### Where the app keeps the token

With **Save the token and the password on this computer**, they are in the Keychain on a Mac, in the Credential Manager on Windows, and in the
Secret Service on Linux. A Linux computer without a Secret Service has no such place. There, they are in a file that only your user can read, and
this file is not encrypted. The form then says so, with the path of the file. Without this option, the app asks again after a restart.

A saved token goes only to the server that you saved it for. When you change the address or the tunnel in the form, give the token again.

### With your key ring

The page lists each server that this computer [joined](users.md#your-key-ring), also one on this computer. Select one and type the password of your
key ring. You type it one time, and the other databases of the key ring then open with a click. The key ring closes with the app, and after 30
minutes in which you open no database with it. A database that is open stays open. An admin can do no more here than with the role `write`. To
change users, use [the Web view or `honk user`](users.md).

#### Good to know

You can read records, charts, plots, queries and the history, and export them to a file on your computer. With the role `write`, you
can also add, change and delete records. For all other changes, such as an import, a new field, a file in a record or an undo, use
`honk web-view ssh://HOST`. Some things are different from a file:

- The app answers the questions of `ssh` with the password or the passphrase that you saved. A new password at the server needs a new one in
  the form: the app then shows the form by itself.
- The address of the other computer and a cloud are always at the top left. The name that you gave stands over the address. The question before a delete
  has the address.
- The app does not see when another program changes the data. **Refresh** reads it again.
- A list shows at most 100,000 records. Use a filter to see others.
- A save and a delete compare the values that you saw with the ones on the server. When somebody changed them, nothing is saved, and the form
  marks the new values. The server cannot compare fields with JSON, and the app does not
  know a field with a type of a later version. The question before a delete says so.
- When no answer comes to a change, the app says that nobody knows if it was saved. It never sends the change again. Load the
  record again before you try once more.
- When the connection ends, the data that you see stays. **Connect again** needs nothing more from you when the token is saved. With the key
  ring, it asks for nothing, or for the password of the key ring.
- The app keeps the address, the port and the certificate in [its list of databases](install.md#several-databases-in-one-window), and the
  token and the password [in another place](#where-the-app-keeps-the-token). For a database of the key ring, it keeps the address and your name there.
- A machine that you made again under the same address has another key, and `ssh` refuses it, because this can also be an attack. When you know that it is
  your new machine, remove the line of the old key from the file `.ssh/known_hosts` in your home folder.

## Open it to other computers

Another address needs TLS, because a token on an open network is not a secret:

```bash
honk serve shop.honk --listen 0.0.0.0:7600 --tls-cert fullchain.pem --tls-key privkey.pem
```

The server accepts TLS 1.2 and 1.3, and looks for a new certificate every 5 s. When a proxy on the
same computer adds TLS, keep the address `127.0.0.1`. The option `--without-tls` permits another address without TLS: use
it only where nothing but that proxy can reach the address. A private network is not sufficient, because other computers
in it can read the token. For a proxy on another computer, use TLS here too.

A client can use the server under the literal address on which it listens, such as `127.0.0.1`, under a name in its
certificate, or under a name that you give with `--host`. If the certificate has `*.example.com`, give the whole name
with `--host`. The server refuses all others with the status 421 and the code `wrong_host`, because a web page can make
its own name point to your computer. Then use the address, or start the server with the name:

```bash
honk serve shop.honk --listen 0.0.0.0:7600 --host db.example.com --tls-cert fullchain.pem --tls-key privkey.pem
```

Repeat `--host` for more names. A proxy or a container can hide the address that a client used: then give this address
as a name too. Through an SSH tunnel to `127.0.0.1`, no `--host` is necessary. `/healthz` and `/readyz` work with each
name.

## Backups

Start the server with `--backup-dir DIR`. Each `POST /v1/backup` writes one complete copy there while
clients continue to write, and checks it. The name ends in `.partial` until the check is done. The
server refuses a backup when the disk does not have 1.25 times the size of the database free, and it
does not delete old copies.

Copy them to another place: a backup on the same disk does not help when the disk is lost.
The Debian package has a service that does [this each hour](install.md#back-up-each-hour), and keeps three copies here. It runs as another user than the
server. So the server has the option `--backup-group-read`, which lets the group of the folder read each finished copy. Without it, only the user of
the server can read them.

To restore, stop the server:

```bash
honk restore shop-20261223T055451Z.honk shop.honk --replace
```

This checks the backup before it changes anything, and keeps the earlier database as
`shop.honk.before-restore`.

## Docker

[Docker for local development](docker.md) starts the server in a container on your own computer. For production, install it on the machine as a service: see
[Ubuntu and Debian](install.md#ubuntu-and-debian), and [Install in a cloud](deploy.md).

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
| Size of a request | 4 MiB, or 1 MiB with less than 512 MiB of memory. 1 MiB for `/mcp`, and 25 MiB for a file. A load of many records can have 2 MiB with 256 MiB of memory, 14 MiB with 1 GiB, 126 MiB with 8 GiB, and at most 256 MiB |
| Work of the changes in one request | 128 MiB of records that they read and write, and no new change after 30 s. A load can have 64 bytes more for each of its bytes, and has no limit for the time. Then the answer is `write_too_large`, and nothing is saved |
| Values in the JSON of a request | 200,000, or 120,000 with less than 512 MiB of memory. At most 100,000 in one list, and 64 levels. 50,000 for `/mcp` |
| Size of an answer | 16 MiB, 25 MiB for a file, and 40,000 bytes for an agent |
| Files at the same time | one for each 1.2 GiB of memory, at least 1 and at most 8. Others wait for 10 s |
| Requests of one token | `--rate`, 1,000 in a second without it, and twice as many at once |
| Writes with an `Idempotency-Key` | 200,000 of one token in 70 minutes, which is about 47 in a second. More get "503", and nothing is saved. Keys from before a start of the server count until it has run for 70 minutes, or until they are 7 days old |
| Wrong tokens of one address | 20, and then 1 in a second. After that, the address waits for 1 s, and up to 60 s. A valid token always works |
| Rows of a query | 1,000 without `max_rows`, and at most 100,000 |
| An agent | Fewer rows and calls, see [the MCP server](mcp.md#limits) |
| Queries at the same time | the number of processors, at least 3 and at most 16, and one for each 128 MiB of memory. Others wait for 10 s. **With less than 384 MiB of memory, one user can make the others wait until a query ends.** |
| Exports at the same time | two, or one with less than 512 MiB of memory or 4 processors. A token can have one. An export ends after 10 minutes, or after 30 s without progress |
| A backup | one at the same time. The rules have 30 minutes to check the copy. The time to copy and to read the records does not count, so only slow patterns on many records need so much |
| Loads at the same time | one. A token can also send only one. Others wait for 10 s |

While the server writes a load, other writes wait: in a test on a laptop at most 0.4 s for 14 MiB and 3.4 s for 126 MiB.

The server divides `--memory` in MiB, or 70% of the memory of its container or computer. A half is
for the rows and groups of queries, for exports and for loads, an eighth for answers, and one sixteenth for files. The queries also give 1/32, and at least 8 MiB, for
[the copy of the notes](memory.md#limits). One file
needs 75 MiB, so with less than 1.2 GiB the queries give the rest. The answers have at least 48 MiB, which the queries also
give. With 256 MiB, one query then has about 6 MiB for its rows and groups. A query that needs more gets an error, and the others continue.
With a value below 512, the program can use about twice as much for a short time, because the system keeps memory
that the program gave back. Give such a container a limit of 512 MiB or more. A larger value has the same effect, but
less of it: with 32 busy clients on a Mac, a server with 512 MiB used up to 700 MiB, and one with 1024 MiB up to 1280 MiB.
So the limit of a container must be higher than `--memory`. Without `--memory`, the 70% leave enough space.

In the table, "memory" is this value of the server. A container with 512 MiB and no `--memory` gives the server 358 MiB, so
its largest request has 1 MiB. `request_bytes` in `/v1/info` shows the number of a server.

One token can use only a part of the connections, the memory for requests and answers, and the places for queries,
writes and files. Of the memory for complete requests and for answers, it is at most half of what the tokens without the
role `admin` share. So a client that sends its request slowly, or many of them, does not stop the others. Some places are
only for tokens with the role `admin`. With less than 512 MiB of memory, there is one place for queries and
one for files, and then a client can still delay the others.

## Watch it

The log on the standard error has one line of JSON for each request: the time, the route, the
status, the milliseconds, the address of the client, the name of the token and the size. It has no
token, no query and no value. After 20 lines for wrong tokens in a short time, one line has the number of the others. When nobody reads the log, lines are lost and the server continues:
`honk_log_lines_lost_total` counts them.

These metrics need an alarm:

- `honk_disk_free_bytes`: below 128 MiB, or 5% of a small disk, the server refuses new data with the status 507. Reading
  and deleting still work. A deleted record stays in the history, so this gives no space back. To get
  space, give the server a larger disk. You can also purge records, or keep the history for fewer days. For space
  alone, keep your older backups. Then stop the server and follow [After a purge or a deleted history](after-purge.md).
  For its step `honk upgrade`, the disk needs space for both files, until you delete the earlier one, `.before-upgrade`.
- `honk_last_backup_timestamp_seconds`: the time of the newest checked backup. It is missing until the first one, so set an alarm for that too.
- `honk_requests_total` with a status of 500 or more.
- `honk_oldest_snapshot_commits`: when it only grows, a long query keeps old pages in the file.

If a sync of the disk fails, nobody knows what is on the disk. The server then stops with an error, and
a new start continues from the last complete commit.
