# The HTTP API of `honk serve`, version 1

This text and [openapi.yaml](openapi.yaml) are the contract between the server and its clients: the SDKs,
the web app, the MCP server and your own programs. If the server does something else, the server has a
defect.

**State of this text.** *Fixed* means that the rule does not change any more. *Draft* means that the shape of a request or an
answer can still change. It is never about the saved data: a later version reads all of it, see
[Before you use a newer version](../backup.md#before-you-use-a-newer-version). *Not built* means that this is only a plan, and
that no server has it. The [conformance tests](../../tests/conformance/README.md) show what a server does now.

| Section | State |
| --- | --- |
| [Connection and host](#connection-and-host) | fixed |
| [Tokens](#tokens) | fixed, `--can` is not built |
| [What a client cannot see](#what-a-client-cannot-see) | fixed |
| [Errors](#errors) | fixed |
| [Values](#values) | fixed |
| [Queries](#queries) | fixed. Pages and `state` are drafts that no server has yet |
| [Files](#files) | fixed |
| [Writes](#writes) | fixed, [`expected`](#a-change-only-when-the-record-is-still-the-same) is a draft |
| [When to send a request again](#when-to-send-a-request-again) | fixed, also the [key](#the-key-for-a-safe-write) |
| [Schema, load and export](#schema-load-and-export) | the schema is fixed, load, export and rules are drafts |
| [Limits](#limits) | draft: the numbers |
| [Versions](#versions) | fixed |

MUST and MUST NOT are requirements.

## Connection and host

- The server speaks HTTP/1.1. By default it listens on `127.0.0.1:7600`. On a loopback address, it always has the same
  port on `127.0.0.1` and on `[::1]`, or it does not start. Only a computer without IPv6 has the first one alone, and
  the log says so. It also does not start when another program answers on that port already. When the computer gets IPv6 later, the server takes `[::1]` too, or stops. A client uses the
  address, such as `http://127.0.0.1:7600`, and not a name for it. For another address, the server needs TLS
  1.2 or 1.3, or the option `--without-tls` for a proxy in front of it. A client MUST refuse `http://` for
  an address that is not a loopback address.
- `honk serve DB --socket DIR` listens on the Unix socket `DIR/honk.sock`, and on a port only with `--listen`. The
  API, the tokens and the limits are the same. The `Host` is `honk.sock`, and no other one. (Draft)
  - The server closes a connection of another user without an answer.
  - Before a client sends a byte, it MUST check that `DIR` is a folder and not a link, that it belongs to the user of the client, and that
    other users cannot open it. After it connects, it MUST check that the program on the other side has the same user
    (`SO_PEERCRED` on Linux, `getpeereid` on macOS).
  - When a check or the connection fails, the client reports an error. It MUST NOT try a port instead.
- **`Host` has a list of permitted names.** They are:
  - each loopback address, such as `127.0.0.1` and `[::1]`, and the address on which the connection arrived,
  - each name from `--host NAME`, and with TLS each whole name in the certificate of the server. A name that
    only fits `*.example.com` in the certificate needs `--host`,
  - `localhost:PORT`, only when the server listens on a loopback address, and only with its exact port.

  For the first two, the port does not matter. Capital letters never matter. All others get `421 wrong_host`, also
  `localhost.`, `a.localhost`, a missing `Host` and two of them. An absolute address in the request line
  (`GET http://name/v1/info`) needs a permitted name too. The server does not repeat the name in the answer.
  Only `/healthz` and `/readyz` accept each host.
- A request with an `Origin`, whatever its value, gets `403 forbidden`. No answer has a CORS header. A web page
  must use a server of its own, such as `honk web`.
- The order of the checks is: address (404), host (421), method (405), `Origin` (403), token (401 or 429), role
  (403), rate (429), address parameters (400), `Honk-Request-Check` (400), `Idempotency-Key` (400), the role of the database (403), body. A client whose
  role is gone or does not work gets the same `403 not_allowed` for each body, also for one that is not JSON. Only a [saved write](#the-key-for-a-safe-write) with its key has another
  answer.

Each answer has these headers:

| Header | Value |
| --- | --- |
| `Honk-Request-Id` | 32 random hexadecimal digits. The log of the server has the same ones |
| `Honk-Api-Version` | `1` |
| `Honk-Request-Check` | the value of the request, only when the request has [this header](#an-answer-for-another-request) |
| `Cache-Control` | `no-store` |
| `X-Content-Type-Options` | `nosniff` |

**Two kinds of answers do not have them.** When the head of a request is not HTTP or is too large, the HTTP library answers
before the API sees the request: `400`, `414` or `431` without a body and without these headers. And a proxy has its own errors.
So an answer without `Honk-Api-Version` does not come from the API, and this text does not describe it.
After a write, such an answer does not tell if the write was saved. This is also so for an empty `400`, `414` or `431`. An SDK MUST report that the result is unknown.

### An answer for another request

On a connection that a client uses again, a proxy or a server with a defect can send one answer too many. The client then takes
it for the answer to its next request. `Honk-Request-Check` finds this:

- The client sends a new random value with each request, also with each repeated one: exactly 32 of the characters `0-9` and `a-f`.
- The server puts the same value in the same header of its answer. This is so for each status, and for backups, files and exports too.
- With another form, or with the header two times, the answer is `400 invalid_request`, or the error of an earlier check. It does not
  have the header.
- The value has no other meaning. It is not a key for a safe write, and it gives no right. The server does not store it or write it to its log.
- The server does not require the header, so a request from `curl` works without it, and nothing changes. An official SDK MUST send it
  with each request and MUST compare the answer. It MUST NOT use `request_check` of `/v1/info` to leave the check out, because
  a proxy with a defect can also change that answer. The member is only information.
- An answer without `Honk-Api-Version` does not have it either, because it does not come from the API.

A client that sent a value MUST compare it. When the value is missing or different, the client cannot know that the answer is for this
request. A server from before the first release can also be the reason, and an error of an SDK can say so. The client closes the connection and does not use the answer. It can send a read again one time, on a new
connection. For a write without an `Idempotency-Key`, it reports that the result is unknown.

**A write with an `Idempotency-Key`** is the exception. An SDK can send it again on a new connection, with the same key, exactly the same bytes and a new
value of `Honk-Request-Check`, before the [time of the key](#the-key-for-a-safe-write) ends. It MUST NOT do this when `idempotency` in `/v1/info` is `null` or missing, which is so for
a database with the first file format. The answer to the repeated write then counts, when its value is right: a 200 means that the write is saved one time.
`409 saved_answer_unavailable` also means that it is saved. Each other error [tells only about the second try](#the-key-for-a-safe-write), so the result stays unknown.

## Tokens

- Each request, except `/healthz`, `/readyz` and `/v1/join`, needs exactly one `Authorization: Bearer hnk_...`. Two of them
  get 401. The server does not look for a token in an address, a cookie or another header.
- A client MUST NOT write a token to a log, an error or an address, and MUST NOT send it to another host after a
  redirect. The server never sends a redirect.
- A token belongs to a user. An app has one token. A person has one for each computer, see [People](#people).
- The file of the users has only the SHA-256 of a token. The token of an app ends after 90 days, if you do not choose another
  time. A removed or old token gets 401 from the next request, also on an open connection.
- When a user loses a right while a request runs, the server stops the request within some seconds. A read gets `503 busy`, or an export
  its error in the last line. A write that was saved before gets its usual answer.
- The default role is `read`.

| Role | Routes |
| --- | --- |
| `read` | `GET /v1/info`, `/v1/describe`, `/v1/schema`, `/v1/rules`, `/v1/views`, `/v1/file`; `POST /v1/query`, `/v1/export`, `/v1/pattern`, `/mcp` |
| `write` | also `POST /v1/write`, `/v1/load`, `/v1/history`; `PUT /v1/file`; queries with `as of` |
| `backup` | only `POST /v1/backup`, `GET /metrics` and `GET /v1/info`. A backup has all data |
| `admin` | all routes, also changes of the history, `POST /v1/views` and `GET /v1/users`. Changes of users, roles, triggers and schedules need a [signature](#a-signature) too |

- A token with a **role of the database** sees and changes only some collections and records. It uses the
  routes of `write`, and the engine refuses what the role does not permit. It cannot read the history or
  change the schema.
- `honk user add DB NAME --role write --can read,insert,update` permits only these operations. The names are
  `read`, `insert`, `update`, `delete` and `schema`. Without `--can`, the role permits all of its operations.
  `PUT /v1/file` is an `update`. (Draft, and not built yet)
  - `schema` and `update` need `read`, because their answers and errors show data. The command refuses a token without it, and names what is missing.
  - `insert` and `delete` work without `read`. But each dry run needs `read`, and so does each `expected`.
  - `schema` is for collections, fields, indexes, rules, checks, computed fields, choices, numbers, currencies and the time zone. `set_choices` with `replace`
    and `add_fields` with `fill` change records, so they also need `update`. `rename_field` and `rename_collection` need `schema` and `read`.
  - When it is built, `/v1/info`, `/mcp` and the web app give the same rule.
  - `undo` and `run` can insert, change and delete records, so each of them needs all three: `insert`, `update` and `delete`.
  - `--can` is only for the role `write`. So `purge` and all other operations of `admin` are never possible with it.
  - The server refuses each operation that this list does not name, also a new one of a later version, with `403 not_allowed`.
- Without `admin`, a client cannot change what a role of the database shows: a computed field, a list of
  choices, a type or the time zone that a condition of a role uses. It gets `403 not_allowed`. An `admin` can do it, and the dry run then has
  `roles_changed`, the names of the roles that can show something else afterwards. (Draft)
- A role can stop working, for example in a damaged file. Each request with a token of this role then gets the same `403 not_allowed`, on each route
  and also for a repeated write. The server reads no name and no record for it. Its log, `honk check` and `/v1/describe` for an `admin` name the
  role and the reason. An `admin` corrects it with `set_roles`. The clients of the other roles work as before.
- While a role does not work, only an `admin` can add or rename a collection or a field, or change a type, a list of choices, a computed field or the time zone. Another
  token gets the same `403 owner_only` for each name, also in a dry run. It can still write records, and add an index or a check. A change by an `admin`
  can make the role work again. `roles_changed` in the dry run then names it. (Draft)
- `/v1/describe`, `/v1/rules` and the tool `describe` show the roles and their rules only to an `admin`.

## People

This part is a draft. A person never sends a password of their own to the server. The computer of the person makes two keys, and joins with
a **one-time password** from an admin:

1. Make a token: `hnk_` and 64 hexadecimal digits from 256 random bits. Make a new Ed25519 key too. The computer keeps both for itself.
2. Prove the server before you send the one-time password: with TLS and a certificate that you know, or with the user of the operating system
   behind a Unix socket. A client MUST NOT join over plain HTTP.
3. Send `POST /v1/join` with the one-time password, a name for the computer, the SHA-256 of the token and the public Ed25519 key.
4. Use the token for each request.

A one-time password works one time and for 24 hours. The same request again gets the same answer, so a client can repeat it after a lost
answer. Other keys get `409 already_used`. When the person did not use the one-time password, somebody else has the access. The client must say so.
A wrong or old one gets 401, and many of them 429. A computer that nobody uses for 30 days must join again.

A computer changes its keys with `POST /v1/renew`: the SHA-256 of a new token and a new public key, with a [signature](#a-signature) of the old key.
The old keys stop at once. When the answer gets lost, `GET /v1/info` with the new token says if the server has them.

### A signature

A change of users, roles, triggers or scheduled actions gives rights, or runs later without the client. So a token is not enough for it, also not
the one of an `admin`. An app cannot do it. The computer of a person signs the request:

1. Get a value: `POST /v1/sign`. It works one time, for two minutes and for this user.
2. Sign these lines with the Ed25519 key. Each line ends with one line feed, also the last one:

```text
honk-signature-1
INSTANCE
VALUE
POST /v1/users
SHA-256 of the bytes of the body, as 64 hexadecimal digits
```

3. Send the request with `Honk-Signature: VALUE.SIGNATURE`. The signature has 128 hexadecimal digits.

`INSTANCE` and `VALUE` come from the answer of `/v1/sign`. A client MUST refuse them when they have another character than a hexadecimal digit.
A signature for another request, an old value and a second use get `403 wrong_signature`. Without a signature, `/v1/write` answers
`403 not_allowed`, and `/v1/users` and `/v1/renew` `403 forbidden`. A dry run needs none.

`POST /v1/users` makes one change of one user. An answer with `token` or `password` is the only one that shows it. A change that takes away the last
person who is an `admin` without an end gets 400. A role of the database stays while a user has it: to remove it gets `409 role_in_use`.

## What a client cannot see

These rules are for tokens with a role of the database, on each route, in MCP and in errors:

- A record that the role hides and a record that does not exist give the same status, the same body and the same
  headers, apart from `Honk-Request-Id` and `Date`. The status is `404 record_not_found`.
- A collection or a field that the role hides gives the same answer as a name that does not exist:
  `400 unknown_name`. The hint names only what the role shows. This is also so for the type `link NAME` of a parameter.
- A `403` names only what the role shows, or nothing.
- A role that is gone and a role that does not work give the same `403 not_allowed`. The one difference is a repeated write whose key the server knows:
  after the role is gone, the answer is [`409 saved_answer_unavailable`](#the-key-for-a-safe-write).
- The answer to a query has no `plan`, no `scanned`, no `elapsed_us` and no `state`. They depend on hidden records and on the
  use of indexes. The members are missing, not empty. `rows` and `truncated` stay, because they
  describe the answer. This makes a measurement of time less exact. It does not prevent one, because a
  client can measure the time of a request itself.
- The answer to a write or an upload has no `change` and no `triggers`. The number of a change tells how much others write, and a trigger can
  touch hidden records. Both members are missing, also when the database keeps a history and has triggers. The answer does not say why.
- Gaps in `inserted_ids` can show how many records other clients added in between, also hidden ones. A value of
  a unique field can be taken by a hidden record (`409 not_unique`).
- A new record has no id for the client until the write is saved. A change, a comparison or a link in the same request that uses
  this id gives the same error as for a record that does not exist. An error calls it "a new record", without its id.
  [SECURITY.md](../../SECURITY.md#roles) lists what a role cannot hide.
- A cursor (not served yet) works only with the token that got it, and it has no information in it.
- The `version` of `/v1/schema` does not change when only hidden parts of the schema change. It changes when the rule of the role of this token
  changes, but it tells nothing about the rule.

## Errors

An error is JSON, also for a file:

```json
{"error": {"code": "unknown_name", "message": "unknown field 'totl' in orders", "hint": "did you mean 'total'?", "start": 15, "end": 19}}
```

| Member | |
| --- | --- |
| `code` | for programs. It does not change its meaning |
| `message`, `hint` | for people and agents. The text can change. `hint` can be missing |
| `start`, `end` | the place in the text of the query, in bytes of UTF-8. Only for errors in a query |
| `position` | the number of the change in `changes`, or of the line in a load, starting with 1. Only when one change is the reason |
| `detail` | the message with values. Only with the request header `Honk-Error-Values: yes` |

`message` and `hint` have no values of records. They can have names of collections, fields and choices, because
these are in the schema, and names from the request. `detail` can have values, but only those that the client
sent or can read. An SDK MUST NOT put `detail` into the text of its error or into a log. It can give it to the program as a separate member, when the
program asked for it.

| Status | Codes |
| --- | --- |
| 400 | `invalid_request`: the request is not JSON, has an unknown member or a wrong header. `invalid_query`: the text of the query is wrong. `invalid_input`: another problem of the content. `unknown_name`: a collection, a field, a function or a parameter. `invalid_value`: a value does not fit its field or its type. `same_name` (draft): the new name is the name of today |
| 401 | `unauthorized` |
| 403 | `forbidden`: the role of the token does not permit this route, or the request has an `Origin`. `not_allowed`: the engine refuses this operation for this client. `owner_only` (draft): only an `admin` can do this [rename](#rename-a-field-or-a-collection) or send `reuse_names`. `wrong_signature` (draft): see [A signature](#a-signature) |
| 404 | `not_found`: there is no such route. `no_content` (draft): there is no [website content](../website.md), or the client cannot see it. `record_not_found`: there is no such record or file, or the client cannot see it |
| 405 | `method_not_allowed` |
| 408 | `request_timeout`: the body did not arrive in time |
| 409 | `id_exists`, `not_unique`, `broken_link`; `backup_running`, `no_backup_dir`; `no_views` (draft); `already_used` and `role_in_use` (draft): see [People](#people); `cursor_expired` (not sent yet); `key_reused`; `record_changed` (draft); `note_exists` (draft); `roles_can_use` (draft); `name_retired` (draft); `content_exists` (draft): see [Website content](../website.md#errors); `saved_answer_unavailable` (draft): the write **is saved**, but the client gets no answer to it |
| 413 | `request_too_large` |
| 421 | `wrong_host` |
| 422 | `required`, `check_failed`; `query_too_large`, `query_timeout`, `result_too_large`; `write_too_large`; `too_many_renames` (draft) |
| 429 | `rate_limited`, with `Retry-After` |
| 500 | `internal`. The log of the server has the reason under the request ID. When a damaged file stops a `/v1/write` of an `admin`, `message` also has the reason, and starts with `nothing was changed or purged` |
| 503 | `busy`, with `Retry-After` |
| 507 | `disk_full`: reading and deleting still work |

When a value in `params` or in a record is wrong, `message` names its place, and only `detail` has the value.

A client MUST accept a code that it does not know. For a read, it uses the status. For a write, a code that it does not know, `internal` or no readable code
means that [the write may have been saved](#when-to-send-a-request-again), whatever the status. The server sends a `413` before it reads a
body whose `Content-Length` is too large, and takes the rest of the body for a short time, so that the client can read
the answer.

## Values

The same types and texts are in results, writes, defaults, dry runs, the history, a load and an export.

| Type | In an answer | In a request |
| --- | --- | --- |
| `bool` | `true` | the same |
| `int` | `"9007199254740993"`, a string | a string, or a JSON number without a fraction. `"01"`, `"+1"` and `"-0"` are `400 invalid_value`, also for a `link`. For an id, see [the id 0](#the-id-0) |
| `float` | `1.5`, a JSON number | a JSON number or a string. A 64-bit float comes back as exactly the same float, perhaps in another form: `1.50` as `1.5`. A number with more digits becomes the nearest float. An answer has all digits and no exponent, so the largest float has 309 digits. The negative zero is `-0.0`, because some JSON parsers read `-0` as the integer 0. It is equal to `0` in a search, a sort and `expected` |
| `decimal` | `"1234567890123.123456789"`, a string | **only a string**. A JSON number gets `400 invalid_value` |
| `money EUR` | `"24.50"`, a string. The currency is in the type | only a string |
| `string`, `choice` | `"text"` | a string |
| `date` | `"2026-12-24"` | the same |
| `timestamp` | `"2026-12-24T04:33:42.5Z"`, always UTC | with `Z` or an offset. Without them, it is a local time in the zone of the database, or in `zone` of the request |
| `appointment` | `"2027-05-03T09:00:00[Europe/Paris]"`, always with seconds | the same, also without the seconds. Without a zone, it gets the zone of the database |
| `link customers` | `"981"`, the id as a string | a string or a JSON number |
| `file` | `{"name": "a.pdf", "type": "application/pdf", "size": 1200, "sha256": "<64 characters>"}` | `{"name": "a.pdf", "content": "<base64>"}`, `{"name": "a.txt", "text": "..."}`, or [PUT /v1/file](#files). Never a `sha256` |
| `json` | any JSON | any JSON. The server keeps the text of each number and each string, and removes only the spaces between the parts: `1.50` comes back as `1.50`, and a whole number above 2^64 keeps all its digits. A number has at most 1,000 digits, with the ones of its exponent, and an exponent from -400 to 400. Others are `400 invalid_value`, because some programs cannot read them. A value has at most 64 lists and objects in each other, and the ones of the request around it count too. A number above the largest 64-bit float, such as `1e400`, is `400 invalid_request`. In a `default`, the server still rounds a number to a 64-bit float. Many languages round numbers when they read or write JSON. JavaScript already loses digits of a whole number above 2^53. A number that must keep all its digits in each language is a string, or a value in a `decimal` field |

- Each type can be `null`.
- `types` is next to the values in each answer, so a client does not need the schema to read them. In a result it is a list with one type
  for each column. In the history, a dry run and `defaults`, it is an object with the collections and the fields of this answer:
  `"types": {"orders": {"total": "money EUR", "customer": "link customers"}}`.
- The fields of a collection can change. Fields can be added, renamed and removed, and collections too. `types` is right for the values of the same
  answer, and a client MUST NOT use it for another answer. A client MUST accept a field that it does not know. Within the life of a field, its values
  never change from one kind to another, and amounts never get another currency. A `decimal` field can become `money`, and then its old values are
  shown as `money` too. Today a server can add fields and rename fields and collections: `schema_changes` in `/v1/info` names the operations that it has.
- An `id` of a record is a string in each answer: in `rows`, `inserted_ids`, `defaults` and the history. A request can
  use a string or a number.
- Counts and numbers of the server itself are JSON numbers: `change`, `rows`, `records`, `more`, `size`. They are
  always smaller than 2^53.
- `int` has 64 bits with a sign. `decimal` has at most 9 digits after the point and 29 before it, and a client MUST NOT read it as a float.

### The id 0

The id of a record is from 1 to 9223372036854775807. `0` is never the id of a record.

**In an answer**, `"0"` as an id means "no id". It is only in `inserted_ids` of a [repeated answer](#the-key-for-a-safe-write), in these cases:

- Somebody removed the record with `purge`. This is so for each token.
- A token with a role of the database cannot read the record now, or the record is gone.

**In each other place, `"0"` is a wrong answer**, and an SDK reports it as one with an unknown result:

- **`defaults`:** neither the `id` nor a link in `record` is ever `"0"`. A repeated answer has no `defaults`. When the client cannot read the new record, or a trigger deleted
  it, `defaults` does not have this record.
- **The `id` of a record in a query:** never `"0"`. A query can calculate another column and give it a name, and such a number can be 0.
- **A link of a record**, in a query, an export, `defaults`, a dry run or the history: `null` or the id of a record, and never `"0"`, also when the client cannot read the
  target. The server refuses to save a link with the value 0: `400 invalid_value`. It also refuses a `purge` when a link to the record stays. Only a query that returns
  its own parameter can show a 0 with the type of a link.
- **`refs` of a load:** the label is missing.
- **A dry run:** a new record has no `id` for a token with a role.
- **The history:** it has the id also after a `purge`, with `"purged"` in place of the values.

**In a request**, the server answers the id 0 like an id that no record has:

| Request | Answer |
| --- | --- |
| `update`, `delete` and `purge`, and `GET` and `PUT /v1/file` | `404 record_not_found` |
| `/v1/history` of a record | `200` without changes |
| a parameter of a query | `200`, and it finds nothing |

An `insert` with its own `id` is different, because it does not look for a record: 0 is `400 invalid_input`.

An id has only one text. `"01"` and `"+1"` are `400 invalid_request`, as each other text that is not an id. In the `record` of an `insert` they are values, so the
code there is `400 invalid_value`.

## Queries

```json
{"query": "orders | where status = $status and total > $least | take 20",
 "params": {"status": "paid", "least": {"type": "decimal", "value": "99.50"}},
 "max_rows": 100, "zone": "Europe/Berlin"}
```

- Only `query` is necessary. An unknown member gets `400`.
- A client MUST send values in `params` and MUST NOT put them into the text. The server puts each one in the place of its
  `$name` after it has read the text, so a value cannot become a name, an operator or a stage.
- In `params`, a string, a number without a fraction, `true`, `false` and `null` need no type. Others are
  `{"type": T, "value": "..."}`. `T` is a name as in `types` of an answer: `string`, `int`, `float`, `decimal`, `bool`, `date`, `timestamp`,
  `appointment`, `choice`, `money EUR` or `link customers`. So a client can send a value of an answer back with its type, unchanged.
- An amount with a currency cannot be compared with one of another currency, and a link to `customers` cannot be compared with a link to
  another collection. Both are `400 invalid_value`, and never an empty result. A link to a record that does not exist, or that the role hides, is not an error: it
  finds nothing. `file` and `json` are not types of a parameter, because no query can compare them.
- A list is for `in $name`. A name without a value and a value without a name are `400 unknown_name`.
- A query can use one name at most 100 times. All its uses of lists have together at most 10,000 values, and all uses of
  values at most 4 MiB. The server counts this before it does anything with the query: more is `400 invalid_input`.
- `max_rows` is 1000 without a value, and at most 100,000.
- **A name can be in a JSON object only once**, in each request and at each depth: `{"v": 1, "v": 2}` is `400 invalid_request`. Two programs could read
  such an object in two ways.

```json
{"columns": ["id", "total"], "types": ["int", "decimal"], "rows": [["981", "1874.35"]],
 "stats": {"plan": "index orders.total", "rows": 1, "truncated": false, "scanned": 1, "elapsed_us": 41}}
```

`truncated` is `true` when there are more rows than `max_rows`. [Tokens with a role of the
database](#what-a-client-cannot-see) do not get `plan`, `scanned` and `elapsed_us`. When the client closes the connection, the query
stops.

**The next two parts are only a plan. No server has pages, cursors or `state` yet**, and a request with `pages` or `cursor` gets
`400 invalid_request`. An SDK must not offer them.

**Pages (draft, not served).** With `"pages": true`, an answer that is not complete has `"next": "..."`. Send
`{"cursor": "..."}` alone to `/v1/query` for the next page. All pages show the database at the time of the first one.

- A cursor is 256 random bits. The server keeps the place in the result, so a client cannot read or change it. The cursor works only with the token that got it.
- The two newest cursors of a result work. So a client can ask for the last page again after a broken connection.
- A result ends after 60 s without a request, after 5 minutes in total, and at once when the token, its role or the schema changes. A token can have 2
  open results, and the server has at most 16, fewer with little memory. More of them get `503 busy`.
- A cursor that ended, a wrong one and one of another token all get the same `409 cursor_expired`.

**A sign of a change (draft, not served).** An answer of `/v1/query` can have `"state": "..."`. A program that shows a result can ask again and
compare the two texts: when they are different, a commit changed a collection that the query reads.

- Only a token that can read everything gets `state`. It is missing for a token with a [role of the database](#what-a-client-cannot-see), because it would
  show that somebody changed a hidden record. A token with `--can` does not get it either.
- It covers each collection that the query reads, also through links, computed fields and `has`. It can change without a difference in the rows. The same
  `state` means the same rows only for the same query, parameters, `zone` and `max_rows`, and when the query does not use the current time.
- It is a text without a meaning, at most 64 characters. It is made with a random secret that the server makes at each start and never saves. So each `state`
  changes after a new start, also after a restored backup. Nobody can calculate it or read a number of changes from it.
- It only tells that something changed. The server never accepts it in a request, and it is no proof that a record is the same. For a safe
  write, use [`expected`](#a-change-only-when-the-record-is-still-the-same).

## Files

A file is in a field of a record that exists.

```
PUT /v1/file?collection=bills&id=7&field=scan
Honk-File-Name: M%C3%A4rz%202026.pdf
Content-Type: application/pdf
```

- The address has `collection`, `id` and `field`, each exactly one time, and `expected` for a [comparison](#replace-only-the-file-that-you-read).
  Another part, also `name` or `type`, gets `400 invalid_request`: a proxy writes addresses to its log.
- **`Honk-File-Name`** is necessary, exactly one time. It has the name in UTF-8. Each byte that is not
  `A-Z a-z 0-9 - . _ ~` is written as `%` and two hexadecimal digits. The server also accepts the other visible ASCII
  characters except `%`. `+` is a plus and not a space.
- These names get `400 invalid_request`: a wrong or cut `%` code, bytes that are not UTF-8, an empty name, a name of only dots and spaces, a name with
  `/`, `\` or `:`, a control character (also as a code, such as `%0D%0A` and `%00`), a character that nobody sees or that
  changes the direction of the text, and more than 255 bytes. The server decodes one time, so `%252F` is the name `%2F`.
- **`Content-Type`** is the media type of the file. Without it, or with `application/octet-stream` or
  `application/x-www-form-urlencoded`, the ending of the name decides. The server does not check that the type fits the content.
- The body is the content, at most 25 MiB. The answer is `{"committed": true, "change": 12}`, with the
  rules for `change` of a [write](#writes).

A download never has a type or a name that a browser could use to show it:

```
GET /v1/file?collection=bills&id=7&field=scan

200 OK
Content-Type: application/octet-stream
Content-Disposition: attachment; filename*=UTF-8''M%C3%A4rz%202026.pdf
X-Content-Type-Options: nosniff
Content-Security-Policy: default-src 'none'; sandbox
Cache-Control: no-store
Honk-File-Sha256: 3fd30542fe3f61b14bd4a4b2dc0b6fb30fa6f63ebce52dd1778aaa8c4dc02cff
```

- `Content-Disposition` always has this form: only `filename*`, and all bytes except `A-Z a-z 0-9 - . _` are encoded. So the
  name cannot end the value or start another header.
- The stored media type is in the record: `{"name", "type", "size", "sha256"}`. A client MUST NOT show a file as a page because of
  this type, and MUST NOT use the name as a path without its own check.
- `Honk-File-Sha256` is the SHA-256 of the content, as 64 of the characters `0-9` and `a-f`. The record has the same value in `sha256`.
- There are no ranges. A field without a file gets `404 record_not_found`, like a hidden or missing record.

### Replace only the file that you read

**This part is a draft.** Two clients can read the same file, and then both send a new one. With `expected` in the address, the server saves the new
file only when the old one is still there:

```
PUT /v1/file?collection=bills&id=7&field=scan&expected=sha256
Honk-File-Name: scan.pdf
Honk-File-Expected: 3fd30542fe3f61b14bd4a4b2dc0b6fb30fa6f63ebce52dd1778aaa8c4dc02cff
```

| Address | Header `Honk-File-Expected` | The server saves the file |
| --- | --- | --- |
| without `expected` | none | always |
| `expected=sha256` | the hash, exactly one time | when the field has a file with this hash |
| `expected=null` | none | when the field has no file |

- Each other combination is `400 invalid_request`, before the server reads the body: a header without `expected=sha256`, a header that is there twice or
  empty, and a hash with capital letters. The error does not repeat the hash. A server that does not know this part refuses the address, and
  never replaces a file without the comparison.
- The hash is not in the address, because a proxy writes addresses to its log.
- When the file is different now, the answer is `409 record_changed`, and nothing is saved. It does not have the hash of the file that is there. Only the content counts, and
  not the name or the type.
- The comparison is in the transaction of the write and needs the right to read the record. A hidden record and a missing one get the same
  `404 record_not_found`, also when the hash is right.
- To remove a file with the same comparison, send an `update` with [`expected`](#a-change-only-when-the-record-is-still-the-same) to `/v1/write`:
  `{"op": "update", "collection": "bills", "id": "7", "expected": {"scan": "<hash>"}, "record": {"scan": null}}`.
- **A hash never gives anybody the content.** A file with a `sha256` in an `insert`, an `update`, a load or an import is `400 invalid_value`.
- **Keep a hash as private as the file.** Who has a hash and a copy of some file can find out that the two are the same. So an export with hashes, or a
  log with them, tells which files somebody has.

## Writes

`POST /v1/write` takes a list of changes. It is one transaction: the server saves all of them, or none.

```json
{"reason": "the bank confirmed it", "dry_run": false, "changes": [
  {"op": "insert", "collection": "products", "record": {"name": "Lamp", "price": "19.90"}},
  {"op": "update", "collection": "products", "id": "7", "record": {"price": "24.50"}},
  {"op": "delete", "collection": "products", "id": "9"}
]}
```

```json
{"committed": true, "inserted_ids": ["10"], "change": 41, "types": {"products": {"status": "choice"}},
 "defaults": [{"collection": "products", "id": "10", "record": {"status": "new"}}]}
```

- `inserted_ids` has one id for each `insert`, in their order. `defaults` has the values that the server added, up to
  1 MiB. After that, `"defaults_complete": false` tells that some are missing. `triggers` has what the triggers did, when there are any.
- `change` is the number in the history. It is missing when the database keeps no history, and always for a token with a
  [role of the database](#what-a-client-cannot-see). `triggers` is missing for it too.
- An answer with the status 200 comes after the data is on the disk.
- With `"dry_run": true`, the server checks everything and saves nothing. The answer is
  `{"committed": false, "dry_run": true, "types": {...}, "records": [{"collection", "id", "before", "after"}], "more": 0}`. It has at most 100 records.
  For a token with a [role of the database](#what-a-client-cannot-see), a new record has no `id` there, no
  automatic number, and no computed field that uses one of them.
- The field and schema docs describe all operations that change the schema, and [server.md](../server.md#requests) the others.

`POST /v1/pattern` is **a draft**. It explains a pattern and tries it on texts and on a field:
[server.md](../server.md#try-a-pattern) shows it. A client asks the server and does not use the regular expressions of its
own language, because these can give another result.

`POST /v1/history` takes `{}`, `{"limit", "before"}`, `{"collection", "id"}` or `{"change"}`. `limit` is 1 to
1000, and 50 without a value. The answer has `types`, and `before` and `after` with the same values as above. For an `admin`, a change with a
[rename](#rename-a-field-or-a-collection) also has `renamed`, a list of texts such as `"renamed customers.phone to customers.mobile"`. Another token
sees only that the schema changed. (Draft)

### A change only when the record is still the same

**This part is a draft.** It works in `/v1/write` and in the tool `write` of [the MCP server](../mcp.md#change-a-record-only-when-it-is-still-the-same).
The tool has the same checks in the same order. Its error has the same `code`, but no HTTP status and no `position`: the message starts with the
number of the change.

An `update` or a `delete` can have `expected`: the values that the client read before.

```json
{"op": "update", "collection": "bills", "id": "7", "expected": {"status": "sent", "total": "24.50"}, "record": {"status": "paid"}}
```

- The server compares inside the transaction of the write. When one value is different, it saves nothing of the request. The answer is
  `409 record_changed` with the `position` of the change.
- `expected` has at least one field, and only stored fields. An empty object is `400 invalid_input`, and `null` is `400 invalid_request`. In both cases
  the server saves nothing. Only a change without the member `expected` gets no comparison.
- **Before it compares anything**, the server checks each `expected` of the request, in this order:
  1. The client can **read** the record. A record that does not exist, or that the client can write but not see, is `404 record_not_found`. This is about
     the time before the request, so it is also `404` when an earlier change of the request would make the record visible.
  2. The client can read each field. A field that does not exist, and one that the client can write but not see, get the same `400 unknown_name`,
     whatever the type of the field and the value in the request.
  3. The fields and values are right. A computed field, a field with the type `json` and a value with a wrong format are `400 invalid_value`.
- The first change with a different value stops the request, and the changes after it do not run. An error that only a later change would find, such as
  a record that does not exist, is then not in the answer.
- The rights to write to the collections of all changes are more important. When the client has no right to one of them, the answer is that error and
  never `record_changed`.
- Just before it compares a change, the server checks again that the client can read the record, because an earlier change of the request
  can hide it. Then the answer is `404 record_not_found`.
- The answer never has a value, the name of a field that differs, or the record. `detail` does not have them either, and they never go to a log.
- A value must be exactly the same, in the format of [Values](#values):

  | Type | Rule |
  | --- | --- |
  | each type | `null` is the same as a field that never got a value. It is different from each value, also from `""` and `"0"`. An empty text is `400 invalid_value`, but not for a `string` |
  | `string`, `choice` | byte by byte, without a change of capital letters or of Unicode forms |
  | `int` | `"24.0"` is `400 invalid_value` |
  | `decimal` | an exact number, never a float: `"24"` and `"24.00"` are the same. A JSON number is `400 invalid_value` |
  | `money EUR` | like `decimal`. The amount has the currency of the field, and a text with a currency is `400 invalid_value` |
  | `timestamp` | a moment, so two offsets can name the same one |
  | `appointment` | the same local time and the same zone |
  | `float` | the same bits, but `-0` is the same as `0` |
  | `file` | the SHA-256 of the content, as the text in `sha256` of an answer. The name and the type do not count. The object of an answer is `400 invalid_value` |

- A field that is not in `expected` is not compared.
- The server compares each change with the state after the changes before it in the same request, and with what their triggers did.
- The values count for the [limits](#limits) of a request. A name can be in `expected` only once.
- A dry run compares too, and can answer `409 record_changed`. It needs the same rights as the write. It does not look up, store or use up a key.
- With an [`Idempotency-Key`](#the-key-for-a-safe-write), the server looks up the key before it compares. When the first try was saved, a repeated request gets the stored
  answer, also when the record changed since then. Before that, the server checks the token and its rights again. It does not look for the record
  again, because the write itself can have deleted or hidden it. When a right is missing now, the answer is `409 saved_answer_unavailable`.
- The server never stores a `409 record_changed`. The same request with the same key after a `409` is a new try, and it can succeed later.

An SDK MUST NOT send the write again on its own after `record_changed`. The program reads the record again and decides.

### New fields in a collection

**This part is a draft.** A server that has it says so with `"add_fields"` in the list `schema_changes` of `/v1/info`. The operation `add_fields` works in
`/v1/write` and in the tool `write` of the MCP server. `/v1/load` refuses it.

```json
{"dry_run": true, "changes": [
  {"op": "add_fields", "collection": "customers", "fill": {"country": "DE"}, "roles_can_use": true, "fields": [
    {"name": "phone", "type": "string"},
    {"name": "country", "type": "string", "required": true, "default": "DE"}
  ]}
]}
```

```json
{"committed": false, "dry_run": true, "added_fields": [
  {"collection": "customers", "field": "phone", "filled": 0, "visible_to_roles": ["sales"], "writable_by_roles": []},
  {"collection": "customers", "field": "country", "filled": 120, "visible_to_roles": ["sales"], "writable_by_roles": []}
], "types": {}, "records": [], "more": 0}
```

- `fields` has the same members as in `create_collection`. The new fields come after the ones that are there.
- Without `fill`, the records that are there have null in the new field, also when it has a `default`. `fill` gives all of them a value. It takes the
  same forms as a `default`, and `today()` and `now()` are the same moment for all records.
- The change is one transaction with the other changes of the request. A later change of the request can use the new fields.
- `filled` is the number of records that got the value of `fill`.
- These are errors, and nothing is saved: a `required` field without `fill` when there are records, `unique` with `fill` and more than one record, a
  `fill` with null, for a name that is not in `fields`, or for a field with the type `json` or `file` or with `auto`.
- A change that makes a saved rule wrong is an error, for example a second link that makes `has(orders)` unclear. Only an `admin` sees the name of
  the rule.
- A token with a [role of the database](#what-a-client-cannot-see) gets `403 not_allowed`, the same for a collection that does not exist.

**Roles.** Each role of the database that can use the collection can use the new field at once.

- In a dry run, `visible_to_roles` and `writable_by_roles` have the names of these roles for an `admin`. Another token gets `true` or `false`.
- When there is such a role at the end of the request, the request needs `"roles_can_use": true`. Without it, the answer is `409 roles_can_use`, and
  nothing is saved. A dry run works without it.
- A new field can also make a role work again that did not work before. An `admin` then gets `409 roles_can_use` too, and `message` names each of these roles and
  what it can read and write. `roles_changed` in the dry run has their names.
- An SDK MUST NOT add `roles_can_use` on its own, and an agent does not either. The owner of the database decides.

**A second link.** When a collection gets a second link to the same collection, the answer also has
`"second_links": [{"collection": "orders", "field": "billed_to", "target": "customers", "use": "has(orders.customer)"}]`. It is only a warning: a
query with `has(orders)` must now name the link, as in `use`.

**Undo.** An undo gives records their earlier values, and it never removes a field. When the change also did something to the schema, the dry run and the
answer have `"schema_kept": true`. When a state of a record is from before the new field, the undo is an error that says that the schema changed.
The answer to an undo has the number of the records that it took back in `undone_records`. A dry run does not, because it shows the records.
An undo can need more memory than the write did. Then it is `422 write_too_large`, and nothing is saved: see [Limits](../limits.md#a-large-undo).

**Purge.** The answer to a request with `purge` or `remove_history` has `note`, a text for the person who erases data. It names the next steps in
their order: run `honk upgrade`, make a new backup and check it with `honk check`, then delete all older copies, also `.before-upgrade`. But
keep a damaged file, also one that is now `.before-restore`, while newer data can be only in it. A repeated answer has `note` too, and a dry run does not. An
SDK MUST give it to the program, and MUST NOT compare its text.

A repeated answer to the same `Idempotency-Key` has none of `added_fields`, `second_links`, `schema_kept`, `undone_records` and `renamed`.

### Rename a field or a collection

**This part is a draft.** A server that has it says so with `"rename_field"` and `"rename_collection"` in the list `schema_changes` of `/v1/info`. Both
operations work in `/v1/write` and in the tool `write` of the MCP server. `/v1/load` refuses them.

```json
{"dry_run": true, "changes": [
  {"op": "rename_field", "collection": "customers", "field": "phone", "to": "mobile"},
  {"op": "rename_collection", "collection": "customers", "to": "clients"}
]}
```

```json
{"committed": false, "dry_run": true, "renamed": [
  {"collection": "customers", "field": "phone", "to": "mobile", "rules_changed": 1, "links_changed": 0, "rules": ["the role 'sales'"]},
  {"collection": "customers", "field": null, "to": "clients", "rules_changed": 1, "links_changed": 2, "rules": ["the role 'sales'"]}
], "outside": "names outside the database do not change: ...", "older_versions": "this is the first rename in the file. ...",
 "types": {}, "records": [], "more": 0}
```

- `field` can be a stored or a computed field. `to` follows the rules for a new name. The name of today is `400 same_name`.
- The renames run in the order of the request, and a later change uses the new name. They are one transaction with the other changes.
- No record changes. The server writes the new name into links, unique groups and saved rules. When a rule would then mean something else or be too
  long, the request is an error and nothing is saved.
- `rules_changed` counts the rules and unique groups with a new text, and `links_changed` the link fields. Only an `admin` gets `rules` with their names.
- A role that does not work keeps its text, because nobody knows what it means. The rename of an `admin` goes through, and `roles_not_changed` in its line
  has the names of these roles, in the dry run and in the answer. It is missing when there are none.
- A request can have at most 100 renames. More are `422 too_many_renames`.
- These texts are only in a dry run. `outside` says what keeps the old name. `older_versions` is there when this is the first rename in the file, or the
  first removal of a computed field: older versions of HonkDB cannot open the file afterwards. An `admin` who sends `reuse_names` also gets `reuse_risk`. An SDK MUST NOT compare the texts.
- The free `message` of a check keeps the old name.

**Rights.** It needs the role `write`. When the rename changes a role, a trigger or a scheduled action, a token without `admin` gets `403 owner_only`, and
the message says only "a saved rule". A token with a [role of the database](#what-a-client-cannot-see) gets `403 not_allowed`, the same for a name that
does not exist.

**Old names.** The file keeps each old name. Another field or collection that gets such a name is `409 name_retired`. This is also so in `add_fields`,
`create_collection`, `set_computed` and the `create` of a load. A field or a collection can always have its own old name again. A computed field that
`set_computed` leaves out is gone, and its names belong to no field any more. So a new field with the same name is `409 name_retired` too.

- All these operations take `"reuse_names": ["phone"]`, which permits these names. Only an `admin` can send it, and others get `403 owner_only`. A
  program that still uses the old name would read and write other data. So an SDK MUST NOT add it on its own.
- A collection keeps 100 old names of its fields, and a file 1,000 in total. The last 10 of a collection and the last 100 of the file are for an
  `admin`, so another token can fill 90 and 900. After that, a rename to another name and the removal of a computed field are `422 too_many_renames`.
- `set_computed` can give a name that is in use another expression. The name then has a new meaning, and the file keeps no old name for it.

**After a rename**, a request with the old name is `400 unknown_name`, also a query with `as of`. There is no undo of a rename: send a second one.

### Memory

**This part is a draft.** A server that has it says so with `"memory": true` in `/v1/info`. [Memory](../memory.md) describes the notes. `/v1/write` has three operations for them,
which can be in one list with others and in a dry run:

```json
{"changes": [
  {"op": "remember", "topic": "refund rule", "text": "We refund an order for 14 days after the delivery.", "about": "orders", "also": "money back"},
  {"op": "forget", "id": "7", "version": 2}
]}
```

```json
{"committed": true, "inserted_ids": [], "change": 42, "notes": [{"id": "12", "version": 1, "changed": true}]}
```

- `remember` needs `topic` and `text`. `also`, `about`, `space`, `source`, `pinned`, `until`, `links`, `record`, `cites`, `vector` and `replaces` are optional. `until` is a date or a timestamp.
  An empty or blank text in one of them is `400 invalid_value`. Leave it out, or send `null`.
- `vector` is `{"model": "NAME", "values": [0.12, -0.5, ...]}` with 1 to 4,096 numbers from a model of the client. The name of the model must not be `all-MiniLM-L6-v2`. Without it, [the small model of HonkDB](../memory.md#the-meaning-of-a-text) makes one. A request with more than 20 such notes is `422 write_too_large`. No answer has a vector.
- `links` is a list of at most 8 ids of other notes. A note that is gone, or that the client cannot get, is `404 record_not_found`.
- `record` is the id of a record of the collection in `about`. The note is then only about this record. `cites` is a list of at most 8 records, such as
  `"orders/17"`. A record that is gone, or that the client cannot read, is `404 record_not_found`.
- `notes` has one item for each `remember`, in their order, and is missing without one. `changed` is `false` when the same note was there. In a dry run, the `id` of a
  new note is `null`.
- `forget` needs `id` and `version`, the version that the client read. With another one now, the error is `409 record_changed`, so nobody deletes a newer text by accident.
- `version` and `replaces` are JSON numbers. A topic that has another text gives `409 note_exists` without `replaces`, and `409 record_changed` with another version than the one that is there.
  `replaces` for a topic without a note, and `forget` for a note that is gone or hidden, give `404 record_not_found`.
- `{"op": "create_memory"}` makes the memory, with `"collection": "notes"` for another name than `memories`. Only a token with the role `admin` can do it, and its first
  `remember` does the same. Without a memory, `remember` and `forget` of all others are `403 not_allowed`, as for a client with a role that does not permit the memory.
- A note of a client with more rights is `403 not_allowed` for `remember` with its topic and for `forget`. The three levels are `admin`, `write` and the roles of the database.
- `insert`, `update` and `delete` for this collection are `403 not_allowed`, and `400 unknown_name` for a client with a role, as for a name that nobody has. In `/v1/schema`, it has `"memory": true` and the access `read`. A query can read it, and there `about` is the number of a
  collection.
- `caller` in `/v1/schema` has `"can_remember": true` when this token can use `remember` and `forget`, and no such member when it cannot. A client with a role does not
  see the memory in `collections`, so a program that wants a token without write access must look at this member too.
- An answer that comes back for [a key](#the-key-for-a-safe-write) has no `notes`. The same `remember` a second time saves nothing and has `"changed": false`, also with
  the same `replaces`, so an SDK can send a request that has only
  `remember` again without a key. The rule about an error of the second try stays.

`POST /v1/recall` finds notes. All members are optional:

```json
{"text": "can a customer get the money back?", "about": "orders", "space": "user:42", "limit": 5, "max_bytes": 8000}
```

```json
{"notes": [{"id": "12", "topic": "refund rule", "text": "We refund an order for 14 days after the delivery.", "also": "money back", "about": "orders",
            "by": "website", "role": "write", "version": 1, "created": "2026-12-25T18:00:00Z", "updated": "2026-12-25T18:00:00Z"}],
 "more": 0, "from_others": 0}
```

- `text` is the question, up to 4,000 bytes. `topic` finds only the note with this topic, `about` only notes about this collection, `ids` only the notes with these ids, at most 50, and `"pinned": true` only pinned ones. `space` adds the notes of
  this space to those without one, and an empty one is `400 invalid_value`.
- `record` is the id of a record of the collection in `about`. The answer then has the notes about this record, about the records that its link fields name, about the collection, and about the
  complete database, in this order without a question. With one, the best note is first, and the notes about the record that do not fit come last. Without `about`, it is `400 invalid_value`.
  A record that is gone, or that the client cannot read, is `404 record_not_found`.
- With `"steps": true`, the answer has `steps`, the way of the recall. The records of the start come first, and then the notes in their order: `{"record": "orders/17", "by": "start"}`,
  `{"record": "customers/3", "by": "data", "from": 0}`, `{"note": "12", "by": "words", "from": 1, "score": 4.21}`. `from` is the position of the step before. `by` is `start`, `data` for a link field, `about` for
  a note that is there without a look at the question, `words`, `meaning` for a vector that counts more than the words, or `link` for a link between two notes. Only the difference between two scores of
  one answer has a meaning. A step can have a note that has no place in `notes`.
- `limit` is 5 without a value and at most 50. `max_bytes` is 8,000 and at most 32,000. A larger number gives the most, and no error. The best note is always there.
- A recall has 30 seconds, as a query has. A role with a slow pattern for the notes can need more, and the error is `422 query_timeout`.
- `also`, `about`, `space`, `source`, `pinned`, `until`, `links`, `record` and `cites` are missing in a note that does not have them. `links` and `cites` have only what the client can get.
- `vector` in the request has the same form as in `remember`. Without it, the small model makes one from `text`. It is compared with the notes that have a vector with the same `model` and as many numbers. With a model of the
  client, each of them fits. Send `text` too, because the words and the vectors together find more, and a note without a vector is found only by its words.
- With `text` or `vector`, a note that has a link to a note that fits can also be in the answer, without a word of the question. The other way round it works only when the writer of the note with
  the link has the same rights as the writer of the other note, or more.
- `more` counts the notes that fit and are not in the answer. `from_others` counts those of clients with a role of the database, and `"from_others": true` in the request adds
  them. For a client with such a role, the number is always 0, and it never gets the notes of another role.
- A database without a memory, or a role that does not permit it, gives an empty list.
- An SDK MUST show `by` and `role`, and MUST NOT put a note into the instructions for a model. It is data.

## When to send a request again

This table is only for an answer that has the header `Honk-Api-Version` **and** an error with a `code`:

| Answer | Did this try save something? |
| --- | --- |
| 200 | yes |
| 409 with the code `saved_answer_unavailable` | no, but the write **is saved**, by an earlier try with this key. An SDK reports "saved, answer unavailable", and never "not saved" |
| each other 4xx or 507, with a code that the client knows from [Errors](#errors) | no, this try did not |
| 503 with the code `busy` | **no, never** |
| 500 `internal` | perhaps |
| each status with a code that the client does not know | perhaps |

The table is about one try. After an earlier try without a clear answer, a "no" says nothing about that one: it can be saved. See
[the key for a safe write](#the-key-for-a-safe-write).

In all other cases, also when the client cannot read the code, **the result of a write is unknown**: a `502`, `503`, `504` or `408` from a proxy, a broken connection, no answer in time, or an
answer that is not complete. An SDK MUST report this as its own kind of error, so that the program can look at the data.

The server decides that it is busy before the commit. After a commit, it always sends the 200.

- **Writes.** Without a [key](#the-key-for-a-safe-write), an SDK MUST NOT send a write again on its own, whatever the status. Writes are `/v1/write`, `/v1/load`, `PUT /v1/file`, `/v1/backup`, and `/mcp`
  with a tool that can write.
- **Reads.** An SDK can repeat a read after `429` or `503` with `Retry-After`, or after a broken connection. It MUST have a small fixed number of tries, a
  maximum for `Retry-After`, and it MUST NOT go past the deadline of its caller. `x-read: true` in [openapi.yaml](openapi.yaml) marks the reads.

### The key for a safe write

A server that has this part gives a time in `/v1/info`: `"idempotency": {"seconds": 3600}`. With `null`, or without the member, an SDK MUST NOT repeat a
write. It is `null` for a database that has the first file format.

`Idempotency-Key: <random>` on `/v1/write` or `/v1/load` makes a second try safe. The SDK makes a random key of at least 128 bits for each call, as 22 to 64 of the characters
`A-Z a-z 0-9 - _`, and uses it only to repeat this call. A key with another form, two of them, or a key on another address is `400 invalid_request`.

- The database saves the key in the same commit as the write, so there is never one without the other. A key also survives a new start.
- A key belongs to a token, by the hash of the token and not by its name, and to the address and the bytes of the body. The second try MUST send the same
  bytes, and not write the JSON again. The same key with another request is `409 key_reused`. For another token, the key does not exist, and nothing tells
  that somebody uses it.
- Only a write that was saved uses its key. An error does not, and a dry run does not look for the key and does not store it.
- Of two requests with the same key at the same time, one writes. The other one waits for it and gets its answer.
- Before the server repeats an answer, it checks the token again, and its right to the operations and to write to the collections that the first try changed. It knows them
  by their numbers, so a [rename](#rename-a-field-or-a-collection) in between changes nothing. When one of these rights or the complete role of the database is gone, the answer is
  `409 saved_answer_unavailable`: the write is saved, and the client MUST NOT send it with a new key. When the role is there but does not work, the answer is
  `403 not_allowed` and says nothing about the key. After the role is gone, a new key, and a known key with another request, also get this `403` and not
  `key_reused`. A token with a role of the database gets `"0"` in place of the id of each new record that it cannot read now, because the
  role changed, or because the record is another one or gone. The write is saved in each of these cases. A repeated answer has the header `Honk-Replayed: yes`.
- `"0"` in `inserted_ids` means "no id": the answer does not tell it. An SDK MUST NOT give it to the program as an id. It gives "no id" at this position, for example
  `null`, and the other ids keep their positions. See [the id 0](#the-id-0).
- A stored answer has no values of records: only `inserted_ids`, `change` and the counts. In place of `defaults`, a repeated answer has `"defaults_complete": false`. It
  has no `triggers`. `purge` of a record also removes its id from the stored answers: a repeated answer has `"0"` in its place, so the other ids keep their order.
- `seconds` is the time that a key lives, from the first try. An SDK MUST stop well before its end. The server keeps it for 10 minutes more, and never removes it earlier to make place.
  The server must also have run for these 70 minutes since the write, or since its own start for an earlier write. A key from before the start also ends when it is
  older than 7 days by the clock of the computer. **Known limit:** when the server starts again after a write and the clock jumps forward by about 7 days or more, before or
  after that start, the key can end before `seconds`.
- When a token has 200,000 keys, its next write with a key gets `503 busy`, and nothing is saved. In 70 minutes, this is about 47 writes in a second. After a start of the
  server, only keys older than 7 days go away in the first 70 minutes, so the others from before the start count for longer.
- A database that somebody restored from a backup does not have the keys after that backup. So a repeated write can then be saved again.

**An error of a second try tells only about the second try.** The first one can be saved. For example, the token can end between the two, and then the second
try gets a `401`. When the first try had no clear answer and no later one is a 200 or a `409 saved_answer_unavailable`, the result is unknown, and an SDK MUST report that.

After `409 key_reused`, an SDK MUST NOT try again: two calls have the same key, which is a defect in the program.

## Schema, load and export

`GET /v1/schema` is fixed. `/v1/load`, `/v1/export`, `/v1/rules` and `/v1/views` work, and are drafts.

`GET /v1/schema` is the structure as JSON:

```json
{"version": "5f2c9a0e1b7d4c38", "zone": "Europe/Berlin", "history": {"days": 90},
 "caller": {"name": "website", "role": "write", "database_role": null},
 "collections": [
  {"name": "bills", "access": "write", "is_filtered": false, "count": 1200,
   "fields": [
    {"name": "status", "type": "choice", "choices": ["draft", "sent", "paid"], "indexed": true, "required": true, "unique": false, "default": "draft"},
    {"name": "total", "type": "money EUR", "indexed": false, "required": false, "unique": false},
    {"name": "customer", "type": "link customers", "indexed": true, "required": false, "unique": false}],
   "computed": [{"name": "overdue", "type": "bool", "expression": "status = \"sent\""}],
   "checks": [{"condition": "total >= 0", "message": "the total cannot be negative"}],
   "unique_together": [["customer", "month"]]}]}
```

- It has only the collections that the token can see. A field with a link has the name of its collection, also when the token cannot see that one. `is_filtered` is `true` when a role shows only some records. Then `count` is `null`.
- `version` is a text that changes when something in this answer changes, apart from `count`. The server makes it only from the parts that the token can see.
  For a token with a role of the database, it also changes when the rule of this role changes, because the token can then see other records, and after
  each start of the server.
- `history` is `null` when the database keeps none. `days` is `null` when it keeps it forever. A token with a role of the database does not get the member
  `history`.
- A field can also have `default`, `default_expression` and `auto`. `default` has the format of [Values](#values). For a date it can be
  `"today()"`, and for a timestamp `"now()"`.

`GET /v1/rules` is a draft. It lists the triggers, scheduled actions and roles:

```json
{"triggers": [{"collection": "bills", "name": "pay", "rule": "on update when …"}],
 "schedules": [{"name": "late", "rule": "every day at 09:00 do …", "next": "2026-08-01T07:00:00Z", "last": null, "error": null}],
 "roles": [{"name": "sales", "rule": "read bills", "error": null}]}
```

- The triggers of a collection are in the order of their runs. `error` tells why the last run failed, or why a role does not work.
- Only an `admin` gets the member `roles`. A token with a role of the database gets `403 not_allowed`.

`/v1/views` is a draft for the desktop app and the web app, and no SDK has it. `GET` lists the [live views](../live-views.md). `POST` has the member `act`:
`preview`, `publish`, `stop` or `remove`. It needs an `admin` token, or one that the owner permitted with `honk user publish`. A token with a role of the
database gets 403 for both. A server without `--views` gives an empty list, and `409 no_views` for a change.

`POST /v1/load` writes many records in one transaction. The body is NDJSON (`application/x-ndjson`): one JSON value in each line. The first line
is `{"dry_run": false, "reason": "..."}`, both optional. Each other line is one `insert`, `update` or `delete` as in `/v1/write`.

- The checks, roles and limits are those of `/v1/write`. A line has at most `request_bytes` of `/v1/info`, and the body at most `load_bytes`. With 256 MiB of memory for
  the server, a load can have 2 MiB. With 1 GiB it is 14 MiB, with 8 GiB 126 MiB, and never more than 256 MiB.
- The server takes the complete body and looks at all lines before it starts to write, so a slow client does not stop other writers. A token can send one load at a
  time, and the server writes one load at a time. Others wait for 10 s, and then get `503 busy`.
- Other writes wait while the server writes the load. On a laptop with an M-series processor, a small write waited at most 0.1 s for a load of 2 MiB, 0.4 s
  for 14 MiB and 3.4 s for 126 MiB. Send smaller loads when other writes must not wait.
- An error has the number of its line in `position`, and never `detail`. Some links are wrong only at the end of the load. Their error is `409 broken_link` with the line
  that wrote the link or deleted its record, and it has no id, for each token. When a trigger or a default made the link and no line deleted its record, there is no
  `position`. One line that the token may not write refuses the complete load.
- The body is **only in memory**, in a part that the server keeps for this, and never in a file. A file would be a copy of the data without the
  encryption of the database, and it could stay after a crash. This is why `load_bytes` depends on the memory of the server.
- The time for the body is 30 s, and 1 s more for each 512 KiB that arrived. After 10 s without a new byte it ends too, with `408`. The server checks each line when it
  arrives, and stops at the first line that is not correct.
- The answer is `{"committed": true, "change": 41, "inserted": 1000, "updated": 0, "deleted": 0}`. It has no ids. If you need them, send your own `id`
  in each record, or use [labels](#a-new-collection-and-labels-in-a-load).

### A new collection and labels in a load

**This part is a draft:** its shape can still change. A server that has it says so with `"load_create": true` and `"load_refs": true` in
`/v1/info`. Another server refuses these members with `400`, and saves nothing. In `limits`, `load_labels` is the most labels of a load, and
`load_head_bytes` is the most bytes of its first line.

**A new collection.** The first line can have `create`, with the members of the operation `create_collection`:

```
{"reason": "import of May", "create": {"collection": "customers", "fields": [{"name": "name", "type": "string"}, {"name": "referrer", "type": "link customers"}]}}
```

- The server makes the collection in the transaction of the load. When the load fails, or in a dry run, there is no new collection.
- It needs the same right as `create_collection` in `/v1/write`: the role `write` or `admin`. With `--can`, which is not
  built, it needs the operation `schema`, and the inserts need `insert` too.
- A token with a role of the database, and later one whose `--can` does not have `schema`, get `403 not_allowed`. The server looks at this right
  before it looks at the name or the definition, so the answer does not tell if a collection with this name exists.
- An unknown member of `create` is `400`. The check that a change of the schema shows a role nothing new is the same as in `/v1/write`.
- A load can create one collection. The first line has at most 1 MiB, and its bytes and values count for the limits of the load.
- The errors are those of `create_collection`, with the `position` 1. A name that is taken is an error, and the load does not change the old collection.

**Labels.** An `insert` can have `ref` with a label. A link to this new record is `{"ref": "LABEL"}` in place of an id:

```
{"op": "insert", "collection": "customers", "ref": "t1", "record": {"name": "Ada"}}
{"op": "insert", "collection": "customers", "ref": "t2", "record": {"name": "Bo", "referrer": {"ref": "t1"}}}
```

- The server chooses the id. An insert with `ref` and `id` is `400 invalid_input`.
- A label has 1 to 64 of the characters `A-Z`, `a-z`, `0-9`, `_` and `-`. It is valid only in this load. A load has at most 100,000 labels.
- The answer can have at most 16 MiB. Before the load waits for its turn to write, the server reserves the real size of the answer from the shared
  memory for answers: for each label, its length and 25 bytes, and the rest of the answer. It keeps this memory until the client has the answer, and
  reserves nothing after the commit. Without the memory, the answer is `413` or `503 busy`, and nothing is saved. So a `503` still means that nothing was saved.
- The table of the labels, and 16 bytes for each line of the load, count for the memory of the load that writes. A load with too many lines or labels beside a
  line with many values is `413 request_too_large`.
- A label can be only in a field with the type `link`, in an `insert` or an `update`. The record of the label must be in an **earlier** line. In a field with
  the type `json`, `{"ref": "t1"}` is a normal value.
- These are `400 invalid_input` with only the `position` of the line: a label that is there two times, one that no earlier line has, and one of
  another collection than the link. The error does not repeat the label, and no label goes to a log.
- The server checks a label as it checks an id. When a trigger hides or deletes the record in between, also when the server sees this only at the end
  of the change, the error has the same code and text as for a label that is not there, and only the `position` of the line. It never has the id, because
  the client did not send one.
- The answer to a saved load has `refs`, with the id of each label: `"refs": {"t1": "981", "t2": "982"}`. A label of a record that the token cannot
  read is not in it. **Known limit:** `refs` gives a token with a role of the database the ids of its own saved records, as `inserted_ids` does.
  Gaps between them can show how many records others add.
- A dry run has no `refs`, for each token. For a token with a role of the database, no error and no answer of a load has the id of a record that was
  not saved, and an id that the client guesses gives the same error as a record that does not exist.
- With an `Idempotency-Key`, the server does not store the labels or `refs`. A repeated answer has `"refs_complete": false` in place of `refs`, also when
  the load had only one label. The load was saved: the answer still has `committed: true` and the counts. After such an answer, a client can match its labels
  to ids only through a field that has a different value for each record. The documentation of an SDK MUST say this.

`POST /v1/export` takes `query`, `params` and `zone`, with the same rules and rights as `/v1/query`: `as of` needs the role `write`. It gives all rows as NDJSON from one snapshot:

```
{"columns":["id","total"],"types":["int","decimal"]}
["981","1874.35"]
["17","1820.10"]
{"end":true,"rows":2}
```

The status is sent before the last row, so a client MUST look for the last line. Without `{"end":true,…}`, the result is not
complete. After a failure, the last line is `{"error":{…}}` with the members of an [error](#errors). The server waits for
a slow client, but ends the export when the client takes nothing for 30 s, and always after 10 minutes. A token can have one export at a time, and the
server at most two, or one with little memory. More of them wait for 10 s and get `503 busy`. A row has at most 8 MiB. `max_rows` is not a member: use `take` in the query.

`GET /v1/info` tells about the server and the token. `instance` is another one after each start of the server:

```json
{"name": "honkdb", "version": "0.2.0", "commit": "3f0c1b7a9d5e2468ace013579bdf02468ace1357", "api": "1", "instance": "9f86d081884c7d659a2feaa0c55ad015",
 "token": {"name": "website", "role": "write", "database_role": null, "can": null, "last_day": "2027-03-24"},
 "idempotency": {"seconds": 3600}, "request_check": true, "load_create": true, "load_refs": true, "memory": true, "schema_changes": ["add_fields", "rename_field", "rename_collection"],
 "limits": {"request_bytes": 4194304, "mcp_request_bytes": 1048576, "response_bytes": 16777216, "write_work_bytes": 134217728, "file_bytes": 26214400, "load_bytes": 14680064,
            "load_labels": 100000, "load_head_bytes": 1048576,
            "rows": 100000, "requests_per_second": 1000}}
```

`commit` is the commit of the source. It ends with `, changed` when the source had other changes, and it is `unknown` for a build without a
git repository. It is only information: a client MUST NOT choose what it does by the commit.

`commit`, `request_check`, `schema_changes`, `load_bytes`, `mcp_request_bytes` and `write_work_bytes` are missing in a version that does not have them. A client MUST NOT guess them.

`request_bytes` and `load_bytes` depend on the memory of the server. `request_bytes` is 4194304, or 1048576 with less than 512 MiB. A client that
divides its writes MUST read them here, and not use a fixed number.

`can` is for [`--can`](#tokens), which is not built. Until then, it is always `null`.

## Agents: `/mcp`

`POST /mcp` speaks the Model Context Protocol. The tools have the same rights and checks as `/v1`.
These parts differ, because the reader of an answer is a model:

| | `/mcp` | `/v1` |
| --- | --- | --- |
| Bytes of a message | 1 MiB. Files and large writes go to `/v1/file` and `/v1/write`. A line for `honk mcp` has at most 16 MiB | see [the limits](#limits) |
| Values in the JSON of a message | 50,000, also for `honk mcp` | see [the limits](#limits) |
| Rows of a query | 100, and at most 1,000 with `max_rows` | see [the limits](#limits) |
| Bytes of an answer | at most 40,000 | see [the limits](#limits) |
| Calls of one token. For `honk mcp`, which has no token, it is one running program | 10 in a second, and 60 at once | see [the limits](#limits) |

A call over this limit gets an answer with `isError`, and nothing runs. [The MCP server](../mcp.md) describes the tools.
The [formats of values](#values) are the same.

## Limits

| Limit | Value | Error |
| --- | --- | --- |
| A body | `request_bytes` of `/v1/info`: 4 MiB, or 1 MiB when the server has less than 512 MiB of memory; a message to `/mcp` 1 MiB (draft); a file 25 MiB; a load `load_bytes` of `/v1/info` | 413 |
| The time for a body | 30 s; 120 s for a file; more for a [load](#schema-load-and-export). In each 10 s, 32 KiB or the end of the body must arrive | 408 |
| An answer | 16 MiB. Ask for fewer rows or fields, or use [`/v1/export`](#schema-load-and-export) | 422 `result_too_large` |
| The work of one write | `write_work_bytes` of `/v1/info`: 128 MiB of records that its changes read and write. A record counts each time, also for `expected`, a trigger, a role and the history. No new change starts after 30 s. One change of a very large record is still possible. A load can have 64 bytes more for each byte of its body, and has no limit for the time | 422 `write_too_large`. Nothing is saved. Send fewer changes in one request |
| The time of a query | 30 s | 422 `query_timeout` |
| The memory of a query | depends on `--memory` | 422 `query_too_large` |
| Requests of one token | 1000 in a second, and 2000 at once. `--rate N` changes it | 429 |
| Wrong tokens from one network | 20 at once and 1 in a second. A valid token always works. After that, a wait that doubles up to 60 s | 429 |
| An export | 10 minutes, and 30 s without progress | the last line is not there |
| The depth of JSON in a request | 64 lists or objects inside each other | 400 |
| The depth of JSON in an answer | at most 131 levels, because a record of an earlier version can have a deep `json` value. The JSON reader of a client must accept them | |
| The values in one list of JSON | 100,000 | 413 |
| The names in one object of JSON | 2,000 | 413 |
| The values in the JSON of one request | 200,000, or 120,000 when the server has less than 512 MiB of memory. Each list, object and simple value counts. A message to `/mcp` can have 50,000 | 413 |
| The levels of an expression in a query or a rule | 100. A chain of `and`, or one of `or`, needs only a few | 400 |
| The stages of a query | 100 | 400 |

- One token can take only a part of the places for requests, bodies, queries, files and answers, and some places are only for
  `admin`. A request without a free place waits for 10 s and then gets `503 busy`.
- A correct token always works, also when others behind the same proxy sent many wrong ones.

## Versions

- `/v1` stays. These are not new versions: a new route, a new optional member in a request, a new member in an answer, a
  new header and a new error code. A client MUST ignore members that it does not know in an answer.
- The server refuses unknown members in a request. So a client learns at once that a server is too old for them.
- Another meaning, or a removed part, needs `/v2`. After the first release, `/v1` then stays for at least 6 months, and its answers have
  the headers `Deprecation` (RFC 9745) and `Sunset` (RFC 8594).
- `/v1/describe` and the texts in it are for agents and people. Their form can change, so a program uses `/v1/schema`.
