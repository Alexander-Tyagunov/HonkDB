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

## Change a collection

`add_fields` adds fields to a collection that exists. `fields` has the same form as in `create_collection`:

```json
{"changes": [
  {"op": "add_fields", "collection": "customers", "fill": {"country": "DE"}, "fields": [
    {"name": "phone", "type": "string"},
    {"name": "country", "type": "string", "required": true, "default": "DE"}
  ]}
]}
```

- The records that are there have null in a new field. A `default` is only for new records. `fill` gives all of them a value, such as `"DE"`, `0` or
  `"today()"`. It cannot fill a `json` field, a file or an automatic number.
- A new `required` field needs `fill` when the collection has records.
- When the fill is too large for one request, add the field without `required`, update the records in parts, and then use `set_rules` with `required`.
- The new fields are the last ones. Nobody can choose another place, and there is no operation that removes a field. A field can get
  [another name](#rename-a-field-or-a-collection).
- An automatic number starts at its first number. The records that are there stay without one.
- A fill starts no triggers, but it must pass the checks. The history has the records from before.
- If a saved rule does not work with the new fields, nothing changes. A trigger that inserts records into this collection must also give a value for a
  new `required` field without a `default`.

**Roles can use the field at once.** A [role](server.md#tokens) permits a collection with all its fields. So a dry run shows which roles can read and
write the new field. The owner of the database decides if they can, and the real request then needs `"roles_can_use": true`. Put values that a role must
not see in their own collection.

In the desktop app, open the collection, and select **New field** in the menu with three dots. The app shows the same facts first, and saves nothing before you select **Add field**.

A new field can also have the name that a role needs whose rule [does not work](#rename-a-field-or-a-collection). The role then works again, and its clients
have their rights back. The owner gets the names of these roles and what they can read and write, and the request also needs `"roles_can_use": true`. `lobster field add`,
`lobster import`, and **New field** and the import in the app ask the same question.

An `as of` time before the change shows null in the new field. An undo never removes a field:

- An undo of the change itself is refused when it has only the new fields and their fill. The error says that the schema changed.
- A request can also add a field and change records. An undo then gives the records their earlier values. The field stays, and the dry run and the
  answer say so with `"schema_kept": true`.
- An undo of an older delete brings the record back with null in the new field. It fails when the field is `required`.
- A record that comes back has no [automatic number](#automatic-numbers) when the field is newer than its delete. An undo never gives a number a second
  time.

A field, a computed field or a collection cannot have the name `true`, `false`, `null` or `not`, with capital letters or without. A link cannot have
the name `old` or `new`. A database that has such a name already still opens.

## Rename a field or a collection

```json
{"dry_run": true, "changes": [
  {"op": "rename_field", "collection": "customers", "field": "name", "to": "full_name"},
  {"op": "rename_collection", "collection": "customers", "to": "clients"}
]}
```

**Make a backup first.** After the first rename in a file, older versions of LobsterDB cannot open this file any more. The dry run says so.

`rename_field` works for stored and computed fields. A later change in the same request uses the new name. No record changes. The new name goes into
the links, the groups of `unique_together` and all saved rules: defaults, checks, computed fields, triggers, scheduled actions and roles. If a rule
would then mean something else, or be too long, nothing changes.

In the desktop app and in the web app, open the collection and select **Rename** in the menu with three dots. The app shows the links and the rules that change, and saves nothing
before you select **Save the new name**. It cannot permit an old name again: use the command or the API for that. The web app shows only how many rules
change, because their text is for the owner.

These keep the old name, so correct them yourself:

- programs, import recipes, published frames and the code of an SDK
- the `message` of a check.

A query with the old name gets the error `unknown_name`. This is also so for a query with `as of`, which uses the names of today.

**Rights.** A client needs the role `write`. When the rename changes a role, a trigger or a scheduled action, only the owner can do it, with the command
or a token with the role `admin`. Others get `owner_only`. A client with a role of the database cannot rename.

**A role that does not work** keeps its text in a rename, and `roles_not_changed` names it for the owner. While there is such a role, only the owner can
add or rename fields and collections, or change types, choices, computed fields and the time zone. Others get `owner_only`, and the error names neither the
role nor its rule. [Correct the role](problems.md#the-server-refuses-a-request) first.

**Undo.** There is no undo of a rename. Rename it back, which always works for its own old name. An undo of an older change of a record still works.

### Names that were used before

A program that still uses an old name must get an error, and not the data of another field. So the file keeps each old name, and a new or renamed field
cannot have it: the error is `name_retired`. This is the same for collections, and for a [computed field](#computed-fields) that somebody removed.

The owner can permit an old name with `reuse_names`, for example when no program uses it any more:

```json
{"op": "add_fields", "collection": "customers", "fields": [{"name": "phone", "type": "string"}], "reuse_names": ["phone"]}
```

- `create_collection`, `add_fields`, `set_computed` and both renames take `reuse_names`.
- To exchange two names in one request, use a third name for a moment. The renames then need `reuse_names` for both names.
- A collection keeps at most 100 old names of its fields, and a file 1,000 in total. Only the owner can add the last 10 of a collection and the last 100
  of the file. After that, a rename to another name and the removal of a computed field get `too_many_renames`. One request can have at most 100 renames.
- Old names stay in the file and in its history for good. So do not use the name of a person as the name of a field.
- Only the owner sees the renames in the history. Others see that the schema changed.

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
change a number, and a record that has one cannot be deleted. A record without a number can be, and an undo of that delete
brings it back without one. If its text in this field is from before the numbers, the undo is refused.

`set_numbers` starts this for an existing field, after the highest number in its records. The texts that are in the field then stay fixed too:
nobody can change them, and a record that has one cannot be deleted.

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

A computed field that is not in the new list is gone, and the file keeps [its name](#names-that-were-used-before). **Make a backup before the first removal**:
older versions of LobsterDB cannot open the file afterwards. The dry run says so. To give the field another name, use `rename_field`.

**A new expression can give a name another meaning.** When the new list has the same name with another expression, the name stays in use, so the file keeps no old
name and nothing refuses it. Programs that use the name get the new values without an error. When the meaning changes, use a new name.

## Time zone

The time zone of the database decides when a day starts, for `today()`, for the months of a report and for the year in
automatic numbers. Saved times do not change. The rules of all zones are in the program: it never reads those of the
computer. In the desktop app, select the name of the database at the top left, and then **Time zone**.

```json
{"op": "set_time_zone", "zone": "Europe/Berlin"}
```

## Triggers, schedules and roles

Only a token with the role `admin` can save these three. Each operation replaces all that are there now. To change
[one of them](#one-trigger-schedule-or-role), there are other operations.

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

A role can use a computed field, a list of choices or the time zone in its condition. When one of them changes, the role can show other records. Only the
owner can make such a change, and the dry run lists these roles in `roles_changed`. It also lists a role that did not work before and works after the change.

### One trigger, schedule or role

These operations are a draft. They keep the other entries, so two people can change different ones at the same time:

```json
{"op": "set_trigger", "collection": "orders", "name": "pay", "rule": "on update when …"}
{"op": "set_schedule", "name": "late", "rule": "every day at 09:00 do …"}
{"op": "set_role", "name": "sales", "rule": "write orders where owner = me()", "expected": null}
```

- They add an entry, or change the one with this name. `"rule": null` removes it. Without `rule`, the request is an error.
- `set_role` needs `expected`: the rule that you read, or `null` for a new role. When the role has another rule now, the answer is
  `409 record_changed`, and nothing is saved.
- `run_schedule` with the `name` runs a scheduled action now, and its planned times stay the same. It must be the only change of its request.
- Only a token with the role `admin` can save them. A token with the role `write` can try a trigger or a schedule with `dry_run`.
- `GET /v1/rules` has [the lists](api/README.md#schema-load-and-export). Agents use the three operations above.
