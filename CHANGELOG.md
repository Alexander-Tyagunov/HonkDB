# Changes

The version numbers follow [semantic versioning](https://semver.org). Before 1.0, a new middle number
(0.1 to 0.2) can change the API, the commands or the answers of the server, and this file says what to do.

The format of a file has its own number and its own list of features, see [docs/format.md](docs/format.md). A
program never writes a file that it does not know, and `lobster upgrade` keeps the earlier file.

## Not released: 0.2.0

New in the server, see [the API](docs/api/README.md):

- `Idempotency-Key`: a client that got no answer to `/v1/write` or `/v1/load` can send it again, and it runs only once.
  A clock of the computer that jumps forward does not end a key early while the server runs.
- `/v1/load` can create a collection with `create` in its first line, and `ref` gives a new record a label for links in the same load. Both are drafts.
- An error of `/v1/load` about a broken link has the `position` of its line, and never an id.
- `null` as the `expected` of a change is an error now, as an empty object is. Before, the server saved such a change without a comparison.
- `Lobster-Request-Check`: the server sends the value of this header back. Some builds with the number 0.1.0 do that already. An SDK always sends the
  header. When the value in the answer is missing or wrong, the result is unknown, whatever the version is. `request_check` in `/v1/info` is only
  information.
- `commit` in `/v1/info`, and in `lobster --version`: the commit of the source, or `unknown` for a build without a git repository.
- The changes of one request can read and write 128 MiB of records, and no new change starts after 30 seconds. More get `422 write_too_large`, and
  nothing is saved. `write_work_bytes` in `/v1/info` has the number. A load can have more. Send fewer changes in one request.
- The first change whose `expected` has a different value stops the request. An error that only a later change would find is not in the answer.

New in the web app, see [the guide](docs/web.md#files-and-pictures):

- A record shows its files. You can add, replace, download and remove a file, and see PNG, JPEG, GIF and WebP pictures.
- Before an upload, the page warns when it finds a place in a photo.
- A record of a collection with only `json` and `file` fields can be deleted.

New for agents, see [pictures](docs/mcp.md#pictures):

- `read_file` returns a PNG, JPEG, GIF or WebP with one frame as an image, up to 3,500,000 bytes and 8000 x 8000 pixels. Before, a small one came in
  base64 and a larger one gave an error. A picture with more than one frame gives an error now. All other files come as before.

New in LobsterQuery:

- A number can have an exponent: `where part < 1.5e-7`.

Corrected:

- A `float` that a client sends as a JSON number keeps its exact value. Before, the last digit of a number with 16 or 17 digits could change, `expected`
  could refuse an unchanged value, and the server refused the largest float in the form of its own answers.
- A number in a `json` field keeps all its digits and its form, in `/v1/write`, `/v1/load`, `/mcp` and `lobster mcp`. Before, a number with a fraction,
  an exponent or more digits than 64 bits was rounded to a float. An import of a file and a `default` still round it. A number in a `json` field has at
  most 1,000 digits and an exponent from -400 to 400. Others get `400 invalid_value`, because some programs cannot read them.
- A query compares a `float` with the nearest float of the number in its text. Before, a number above nine million with a fraction could become a
  neighbour of it, and find nothing.
- The negative zero of a `float` is `-0.0` in an answer and an export. Before, it was `-0`, and a JSON parser such as the one of Python read that as the
  integer 0.
- The `version` of `/v1/schema` for a token with a role of the database also changes when the rule of this role changes. It is another one after each
  start of the server.
- `lobster export` and the app put quotes around a CSV text that has a semicolon or a tab. Each CSV reader gives the same text as before.
- An error that repeats a name or a value of the client has at most the first 200 bytes of it, and `…`.
- A write of an agent over HTTP and a new file use the places for writes. Before, they used the places for queries while they waited for another write.
- One token can use at most half of the memory for answers that the tokens without the role `admin` share, and an agent uses less of it. For this, a
  server with less than 384 MiB keeps 48 MiB for answers, and a query there has less memory: with 256 MiB, about 6 MiB in place of 10 MiB.
- One token can use at most half of the memory for complete requests too. A server with less than 512 MiB of memory therefore takes requests of
  1 MiB with 120,000 values, in place of 4 MiB with 200,000. `request_bytes` in `/v1/info` has the number of the server. With 512 to 682 MiB, a query has less
  memory: with 512 MiB, about 24 MiB in place of 30 MiB.

**What to do:** after the first write with an `Idempotency-Key`, LobsterDB 0.1.0 cannot open the database any more. Make a backup before it when you
perhaps need 0.1.0 again.

A saved rule with an exponent, such as `1.5e-7` in a trigger, a role, a schedule, a check, a default or a calculated field, also needs 0.2.0. LobsterDB
0.1.0 does not open a file that had such a rule, also when the rule is gone. Write the number without an exponent when you perhaps need 0.1.0 again.

## Not released: 0.1.0

The first version. It has:

- A database in one file, with commits that survive a power cut, snapshots, a check and backups.
- LobsterQuery, with links between collections, groups, and data of an earlier time.
- Choices, money, dates with a time zone, appointments, files, automatic numbers, defaults, calculated fields,
  and rules for required, unique and valid values.
- Triggers, scheduled actions, a history with undo, and roles with rules for records.
- Encryption of the file, which is **experimental**.
- The desktop app, the `lobster` command, a server with TLS and tokens, and an MCP server for agents.
- Guides for AWS, Google Cloud and Azure. Nobody has followed them in a real account yet.

Nobody has run it on Windows since the server exists.
