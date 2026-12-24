# Changes

The version numbers follow [semantic versioning](https://semver.org). Before 1.0, a new middle number
(0.1 to 0.2) can change the API, the commands or the answers of the server, and this file says what to do.

The format of a file has its own number and its own list of features, see [docs/format.md](docs/format.md). A
program never writes a file that it does not know, and `lobster upgrade` keeps the earlier file.

## Not released: after 0.2.0

New in LobsterQuery:

- `matches` tests a complete text with a regular expression: `code matches "[A-Z]{2}-\d+"`. It works in queries, checks, calculated fields,
  defaults, triggers, scheduled actions and roles, see [Patterns](docs/lobsterquery.md#patterns).

New in the command and the server:

- `lobster pattern` and `POST /v1/pattern` explain a pattern in words, and try it on texts and on all values of a field. They change nothing.
  The address of the server is a draft.

Changed:

- A new field or collection cannot have a name that a query reads as a word, such as `True` for a field or `select` for a collection. A file
  that has such a name already still opens.
- The checks, calculated fields, defaults and roles of one change have 30 seconds together when the change comes through the server or
  `lobster mcp`. After that, the change fails with `query_timeout` and saves nothing. A new check reads all records of its collection in this
  time.

**What to do:** LobsterDB 0.2.0 and older cannot open a file that had a pattern in a saved rule, also when the rule is gone. Make a backup before
you save the first one when you perhaps need an older version again.

## Not released: 0.2.0

New in the server, see [the API](docs/api/README.md):

- `Idempotency-Key`: a client that got no answer to `/v1/write` or `/v1/load` can send it again, and it runs only once.
- `/v1/load` can create a collection with `create` in its first line, and `ref` gives a new record a label for links in the same load. Both are drafts.
- An error of `/v1/load` about a broken link has the `position` of its line, and never an id.
- `Lobster-Request-Check`: the server sends the value of this header back. Some builds with the number 0.1.0 do that already. An SDK always sends the
  header. When the value in the answer is missing or wrong, the result is unknown, whatever the version is. `request_check` in `/v1/info` is only
  information.

New in LobsterQuery:

- A number can have an exponent: `where part < 1.5e-7`.

Corrected:

- A `float` that a client sends as a JSON number keeps its exact value. Before, the last digit of a number with 16 or 17 digits could change, `expected`
  could refuse an unchanged value, and the server refused the largest float in the form of its own answers.
- A query compares a `float` with the nearest float of the number in its text. Before, a number above nine million with a fraction could become a
  neighbour of it, and find nothing.
- A write of an agent over HTTP and a new file use the places for writes. Before, they used the places for queries while they waited for another write.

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
