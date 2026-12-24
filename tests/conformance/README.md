# Conformance tests of the HTTP API

These files have requests, and the answers that [the contract](../../docs/api/README.md) wants. A test in
Rust, `crates/lobster-cli/tests/conformance.rs`, starts a real `lobster serve` for each file and checks all
cases. The tests of an SDK can read the same files.

```bash
cargo test -p lobster-cli --test conformance
```

## Before the cases

[setup.json](setup.json) is the start of each file: `options` for `lobster serve`, the `changes` that a token
with the role `admin` writes, and `tokens` with their roles. A file can add its own `options`. A file with
`other` needs a second server: its database gets these changes too, and **each case must give the same answer
on both**. That shows that hidden data changes nothing.

## A case

The cases of a file run in their order on one database.

| Member | |
| --- | --- |
| `name` | one time in a file |
| `method`, `path` | without a method, it is `POST` |
| `token` | a name from `tokens`. Without it, the request has no `Authorization` |
| `json` | the body |
| `parts` | the body as text, from strings and `{"repeat": "x", "times": 9}`. For bodies that a JSON library does not write |
| `headers` | a list of names and values. `$PORT` and `$TOKEN(name)` in a value or in the path get replaced. A `Host` here replaces the one of the client, and `null` leaves it out |
| `raw` | `true` when a usual HTTP library cannot send this request. An SDK leaves the case out |
| `times` | send it this many times, and look at the last answer |
| `answer` | what must come back |

| Member of `answer` | |
| --- | --- |
| `status`, `code` | the status, and `error.code` |
| `json` | the complete body |
| `has` | a part of the body: an object can have more members, but a list must be complete |
| `lacks` | members that must be missing, for example `stats.plan` |
| `headers` | a value, `$text` for each value, or `null` when the header must be missing |
| `text` | the complete body when it is not JSON |
| `same_as` | the name of an earlier case with the same status, headers and body, apart from `Date`, `Lobster-Request-Id` and the id that the client sent |

In `json` and `has`, `"$count"` is each JSON number without a fraction from 0, `"$text"` is each string that is
not empty, and `"$any"` is each value.

Each answer must also have the headers of the contract, and each error only the members of the contract.
