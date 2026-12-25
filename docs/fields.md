# Fields and rules

A collection has fields, and a field can have rules. The database checks the rules for each write, whichever program
sends it: the app, the command `lobster`, an agent or a client of the server.

This page shows the operations of `POST /v1/write`. A client needs the role `write`, and for some operations the role
`admin`. [The server](server.md#writes) shows how to send them. In the app, the same settings are under Rules.

## Make a collection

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

`create_collection` also takes `checks`, `computed` and `unique_together` from the sections below. A schema change can
use `dry_run`, but its effect on existing records is not in the answer.

## Required, unique and default values

- `required` refuses null. `unique` refuses a value that another record has, and it makes an index. Records without a
  value do not conflict.
- The server checks `unique` after the last change in the list, so two records can exchange a value.
- A new record without a field gets its `default`, and the answer shows these values. A null that you write stays null.
- `set_rules` replaces all rules of the field. If records break the new rule, nothing changes, and the error gives
  their number and the first ids.
- `default_expression` calculates a default from the other fields of a new record. It can use `today()`, and stored
  fields that are not calculated themselves. A later change of `issued` does not change `due`:

```json
{"op": "set_rules", "collection": "bills", "field": "due", "default_expression": "issued + 14"}
```

`unique_together` are groups of fields. Two records cannot have the same values in all fields of a group. A record with
an empty field in the group does not conflict. This replaces all groups of the collection:

```json
{"op": "set_unique_together", "collection": "budgets", "unique_together": [["customer", "month"]]}
```

## Choices

`"type": "choice [draft, sent, paid]"` accepts only these texts. A sort uses the order of the list.

`set_choices` changes the list, or gives a list to a text field. `choices` is the complete new list. `replace` gives a
new choice, or null, for each old one that is not in the list:

```json
{"op": "set_choices", "collection": "bills", "field": "status", "choices": ["open", "paid"], "replace": {"draft": "open"}}
```

If a record has a value without a place in the list, nothing changes, and the error names the value.

## Automatic numbers

`"auto": "INV-{year}-{0000}"` gives each new record of a string field the next number, and the answer shows it. The
numbers start again each year, or each month with `{month}`. A write that fails leaves no gap. Nobody can write or
change a number, and a record that has one cannot be deleted.

`set_numbers` starts this for an existing field, after the highest number in its records:

```json
{"op": "set_numbers", "collection": "bills", "field": "number", "auto": "INV-{year}-{0000}"}
```

Without `auto`, it stops the numbers. Then a client with a `write` token can change and delete the records.

## Money

`"type": "money EUR"` is an exact amount. An amount with more digits than the currency has is an error. This changes a
decimal field to this type:

```json
{"op": "set_currency", "collection": "bills", "field": "total", "currency": "EUR"}
```

## Files in a record

`"type": "file"` stores a file such as a PDF or a photo. A small one can be in the record:
`{"name": "a.pdf", "content": "<base64>"}` or `{"name": "a.txt", "text": "..."}`. For a large one, see
[files](server.md#files). An update without the field keeps its file, and null removes it.

## Checks

`checks` are conditions for each record, written as after `where`. `set_checks` replaces all of them:

```json
{"op": "set_checks", "collection": "bills", "checks": [{"condition": "total >= 0", "message": "the total cannot be negative"}]}
```

A check uses only the fields of its record, and not `today()`. It must be true, so `total >= 0` also refuses a null:
write `total = null or total >= 0` to accept it. If records break a new check, nothing changes.

To refuse a word anywhere in a text, use `contains`. In a [pattern](lobsterquery.md#patterns), write `[\s\S]*` and not
`.*`, which stops at the end of a line: a line break in the text would get past the check.
`contains` looks at upper and lower case. To ignore it, use `lower(note) contains "secret"`, or `(?i)` at the start
of a pattern.

## Computed fields

`computed` are fields that a query computes, and nobody can write them. The expression uses only stored fields of its
record. `set_computed` replaces all of them:

```json
{"op": "set_computed", "collection": "bills", "computed": [{"name": "overdue", "expression": "status = \"sent\" and due < today()"}]}
```

## Time zone

The time zone of the database decides when a day starts, for `today()`, for the months of a report and for the year in
automatic numbers. Saved times do not change. The rules of all zones are in the program: it never reads those of the
computer.

```json
{"op": "set_time_zone", "zone": "Europe/Berlin"}
```

## Triggers, schedules and roles

Only a token with the role `admin` can save these three. Each operation replaces all that are there now.

[Triggers](lobsterquery.md#triggers) are writes that follow a write. The answer has `triggers` with what they did:

```json
{"op": "set_triggers", "collection": "orders", "triggers": [{"name": "pay", "rule": "on update when …"}]}
```

[Schedules](lobsterquery.md#scheduled-actions) are writes at planned times. The log has a line for each run, and
`/metrics` has `lobster_schedule_runs_total`:

```json
{"op": "set_schedules", "schedules": [{"name": "late", "rule": "every day at 09:00 do …"}]}
```

[Roles](server.md#tokens) limit clients to some records:

```json
{"op": "set_roles", "roles": [{"name": "sales", "rule": "write orders where owner = me()"}]}
```
