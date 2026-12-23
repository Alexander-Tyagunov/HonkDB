# Changes

The version numbers follow [semantic versioning](https://semver.org). Before 1.0, a new middle number
(0.1 to 0.2) can change the API, the commands or the answers of the server, and this file says what to do.

The format of a file has its own number and its own list of features, see [docs/format.md](docs/format.md). A
program never writes a file that it does not know, and `lobster upgrade` keeps the earlier file.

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
