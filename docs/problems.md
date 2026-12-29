# Problems

Look for the message that you see. The text before it can name the file. In the table, `...` stands for a name or a
number. No step on this page deletes data.

## The file does not open

| Message | Reason | What to do |
| --- | --- | --- |
| `the database is open in another process` | the app, an agent or the server has the file | close that program. For more than one program at a time, use [the server](server.md) |
| `No such file or directory` | there is no file with this name | look at the path. `honk new` makes a new one |
| `failed to fill whole buffer`, or `the file is damaged or is not a database` | the file is not a database, is not complete, or is damaged | see [A damaged file](#a-damaged-file) |
| `file format version ... is not supported`, or `the file uses '...'` | a newer version wrote the file | install that version, or use the backup from before, see [Before you use a newer version](backup.md#before-you-use-a-newer-version) |
| `the file uses 'changed_schema'` | somebody renamed a field or a collection, or removed a computed field, with a newer version | install that version. The old one cannot read this file any more |
| `the file has an old format without '...'` | an older version wrote the file | `honk upgrade` writes it again, and keeps the old one |
| `the database is encrypted, give its password or key` | the command has no key | add `--key-file` or `--password-file`, see [Encryption](encryption.md) |
| `this is not the password or the key of the database, or somebody changed the file` | the key is wrong, or the file is not as HonkDB wrote it | look for the correct key. Then try the last copy |
| `the database is not encrypted, but there is a password or a key for it` | you gave a key for a file without encryption | when you expected an encrypted file, find out who replaced it before you use it |

## A damaged file

1. Do not write to the file, and make a copy of it as it is.
2. Read what is wrong:

   ```bash
   honk check shop.honk
   ```

3. Make a new database from the last good copy, with another name:

   ```bash
   honk restore shop-copy.honk restored.honk
   ```

4. Save newer data from the damaged file, one collection at a time:

   ```bash
   honk export shop.honk orders --output orders.jsonl
   ```

5. Test the disk of the computer before you use it again.

## A command refuses to write

| Message | Reason | What to do |
| --- | --- | --- |
| `... exists already`, or `File exists` | no command replaces a file that you did not name for it | choose another name. `honk restore` has `--replace`, which keeps the old file |
| `an Excel file needs a name` | an Excel file cannot go to the screen | add `--output FILE.xlsx` |
| `the history has no change ...` | the number is wrong, or the change is older than the history | see the numbers with `honk history` |
| `nothing was changed or purged: ...` | the file is damaged, so the record is still there | do not delete the file, see [Erase a record when the file is damaged](backup.md#erase-a-record-when-the-file-is-damaged). All steps are in [Erase a record from a damaged file](erase.md) |
| `there is a token '...' already` | each name can have one token | remove the old one, or choose another name |

## An import stops

An import saves everything or nothing, so correct the reason and start it again.

| Message | Reason | What to do |
| --- | --- | --- |
| `the file has several tabs` | `--into` takes one tab | add `--tab`, or import without `--into` to get a recipe for all tabs |
| `the column '...' has no field`, or `unknown field in ...` | the file has a column that the collection does not have | correct the name of the column, remove it with the step `drop`, or add it with the line `new fields` in the recipe |
| `the field was renamed to '...'` | the recipe has a name from before a rename | change the recipe, or add the step that the message shows |
| `nobody can answer the question here` | a script cannot say yes to a new field or a rename | read the text above the message, then use the option that it names |
| `... is not a valid decimal`, or another type | a cell does not fit | correct the cell, or add `or empty` to the step, as the message says |
| `the empty cell would remove the file of record ...` | the record has a file, and the file that you import has no value for it | leave the column out with the step `drop`, or [put the file into the cell](import.md#a-column-with-files) |
| `--choice works only for a new collection` | the collection exists | leave out `--choice` |

[Import and export](import.md) has all steps.

## A query gives an error

The error says where the problem is, and often what to write. [Errors](query-reference.md#errors) lists the codes.

- `unknown stage 'limit'`: some words of SQL have another name here. The hint has it.
- `cannot compare string with int`: write text with quotes, and numbers without them.
- `the query has no value for $status`: send the value with `--params`.
- No rows, and no error: capital letters count in a text. Try `lower(name) = "ada"`.
- A slow query: `plan` in the answer says how it ran, and `scanned` how many records it read. An index on the field of
  the first `where` reads fewer.

## The server does not start

| Message | Reason | What to do |
| --- | --- | --- |
| `... is open to other computers` | another address than `127.0.0.1` needs TLS | see [Open it to other computers](server.md#open-it-to-other-computers) |
| `cannot listen on ...`, or `another program answers on ... already` | another program has the port on `127.0.0.1` or on `[::1]`, or the address is not of this computer. The server needs the port on both | stop that program, or choose another port with `--listen` |
| `... where a lock or a sync may not work` | the file is on a network disk | move the file to a local disk |
| `the certificate and the key do not fit` | the two files are not a pair | give the certificate and the key from the same request |

## A command with ssh:// does not connect

| Message | What to do |
| --- | --- |
| `there is no SSH connection to HOST` | read the line of `ssh` above it, and try `ssh HOST` |
| `Connection refused` | no server answers at the port on that computer. Start it, or give its port with `--server-port` |
| `there is no good answer from the database server` | another program has the port, or the server uses TLS: give `--server-cert` |
| `does not accept this token` | the token is wrong, was removed or ended |
| `nobody knows if the change is saved` | the answer did not arrive. Look at `honk history ssh://HOST` before you repeat the change |
| `the server has an older version of HonkDB` | nothing was saved. Install the same version on that computer |
| `the SSH connection to HOST ended` | start the command again. Look at the history before you repeat a change |
| `ssh cannot use the temporary folder` | set `TMPDIR` to a folder with a simple name |

The desktop app shows the same messages, and these:

| Message | What to do |
| --- | --- |
| `This computer does not know that computer yet` | in the app, compare the fingerprint and select **Trust and connect**. For a command, run `ssh HOST` in a terminal, compare the key, and connect again |
| `The key of that computer is not the one that this computer knows` | do not connect. Ask the person who runs that computer if its key is new |
| `Permission denied`, or `did not accept this SSH user` | the server knows no such user, or refuses the password or the key. Correct them with **Edit connection** |
| `does not accept this token` | the token ended after its days, or somebody removed it. On your own server, select **Get a new access**. Else ask for a new token |
| `REMOTE HOST IDENTIFICATION HAS CHANGED` | another computer answers at this address. Only when you made the machine again, remove its old line from `.ssh/known_hosts` in your home folder |
| `This account sees no project`, or `No machine runs in this project` | see [Log in via cloud provider](server.md#log-in-via-cloud-provider) |
| `The program honk next to this app has another version` | install HonkDB again |

## The server refuses a request

| Status | What to do |
| --- | --- |
| 400 | read `message` and `hint` in the answer. Nothing was saved |
| 401 | the token is wrong, was removed or ended. `honk user list` shows the last days. When the server refuses **every** token and its log says `cannot read ....users`, `root` ran a command: see [Commands on the database of the service](install.md#commands-on-the-database-of-the-service) |
| 403 | the role of the token does not permit this. Do not use an admin token for it: make a role that fits |
| 421 | the server does not know the name in the address. Use its literal address, or start it with [`--host`](server.md#open-it-to-other-computers) |
| 429 | too many requests, or too many wrong tokens. Wait for the time in `Retry-After`. A valid token still works after wrong ones |
| 503 | wait for the time in `Retry-After`, then try again |
| 507 | the disk is almost full, see [Watch it](server.md#watch-it) |

When a connection breaks before the answer to a write, the server can have saved it. See
[A write without an answer](parallel-use.md#a-write-without-an-answer).

A [rename](fields.md#rename-a-field-or-a-collection) can also give `400 same_name`, when the name is the same already, `403 owner_only`, when only the owner can do
this rename, and `422 too_many_renames`, when the list of old names is full or the request has more than 100 renames.

`403` with `the role of this client does not work` means that the role is gone, or that its rule does not fit the collections and fields. All clients of
this role get it, and the other clients work. `honk check` and the log of the server show the owner a rule that does not fit, and the reason. `honk describe`
shows which roles there are. Write the rule again with [`honk role`](server.md#tokens), or with `set_roles` while the server runs. Until then, only the owner can
add or rename fields and collections, and others get `403 owner_only`.

| Code with status 409 | What to do |
| --- | --- |
| `name_retired` | a field or a collection had this name before a rename or a removal. Use another name, or see [Names that were used before](fields.md#names-that-were-used-before) |
| `saved_answer_unavailable` | the first try of this write is saved, but the token has no right to its answer any more. Do not send the write again with a new key |
| `record_changed` | another client changed the record after you read it. Read it again and decide |
| `roles_can_use` | a role can use the collection, and so also its new field. The owner of the database looks at a dry run and decides, see [Change a collection](fields.md#change-a-collection) |
| `key_reused` | the same `Idempotency-Key` came with another request, and this one was not saved. Make a new random key for each write |
