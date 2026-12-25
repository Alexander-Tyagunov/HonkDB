# Business features

What a small business needs from a database, what LobsterDB has now, and what comes next. The sources
are the official documents of PostgreSQL, SQLite, Gel, Airtable, Baserow, Notion, Stripe and the
standards. Each link was read in December 2026. A line that no source confirms says **our choice**.

Status: `now`, `planned`. Milestones: **F** (stored types, before the first release), **S** (server),
**M3** (safe writes and history), **M4** (search and reports).

## Rules for all features

1. **One text form.** The text that `describe` prints is also the text that creates the schema. A
   person and an agent learn it one time.
2. **Nothing hidden.** A default, a trigger or a computed field that changed a record is in the result
   of the write.
3. **An error tells the correction**: the field, the value, the rule and the accepted values.
4. **A program that does not know a feature must refuse the file.** Without this, an older program would
   write a record that breaks a `unique` rule. The file has a list of its features for this, see
   [File format](#file-format).

```
collection invoices
  number:   auto "INV-{year}-{0000}"
  customer: link customers, required
  status:   choice [draft, sent, paid, void] = draft
  total:    money EUR, required
  issued:   date = today()
  due:      date = issued + 14
  overdue:  bool := status = "sent" and due < today()
  check total >= 0 "the total cannot be negative"
```

`=` gives a default, which a person can change. `:=` gives a computed field, which nobody can write.

## Summary

| Feature | Now | Next | Milestone |
|---|---|---|---|
| Dates | plus and minus days, `add_months`, `workdays`, `year` `quarter` `month` `week` `weekday` | `workdays` with holidays | F |
| Timestamps and time zones | a zone for the database, or for one query; `date(t, zone)`; `appointment` | | F |
| Choices (enums) | `choice [...]` with stable numbers and an order | | F |
| Money | `money EUR`, exact | `money` with a currency for each value | F |
| Required, unique, checks | `required`, `unique`, `unique (a, b)`, `check`; links must exist | | F |
| Defaults and computed fields | `= value`, `= today()`, `= now()`, `= expression`, `:= expression` | an index on a computed field, and its use over a link | F |
| Automatic numbers | `auto "INV-{year}-{0000}"`, no gaps, the year in the zone of the database | | F |
| New fields in a collection that has records | `add_fields`, `lobster field add`, or a yes at an import; with a value for the earlier records | | |
| Another name for a field or a collection | `lobster field rename`, `lobster collection rename`; links and saved rules keep their meaning. Older versions cannot open the file afterwards | | |
| Two people change one record | a write with `expected` saves nothing when the record changed | | |
| A web page for people | `lobster web` with accounts, for browsers on the same computer | | |
| Files | `file`, stored in the database, at most 25 MB each; a preview of pictures in the web app | search in the content; a preview in the desktop app | F |
| Trash and restore | an undo of the delete, for 90 days | | |
| History and audit | who, when, why, before and after; undo; `purge`; `as of` | - | M3 |
| Triggers | `on insert`, `on update`, `on delete` in the same transaction | | S |
| Scheduled actions | `every day at 09:00` with a time zone, run by `lobster serve` | | S |
| Webhooks | no | signed, repeated, safe against SSRF | S |
| Roles and row rules | read, write, admin, and roles of the database with a `where` | | S |
| Repeating dates | no | `repeat` rules, a part of RFC 5545 | S |
| Full-text search | `contains`, `starts_with` | `search` with an index | M4 |
| Reports and exports | charts; Excel, CSV and JSON; a CSV text that starts like a formula gets a `'` before it | saved queries | M4 |

## Dates and time zones (F)

A design needs three kinds of time, and must not mix them:

| Kind | Type | Example |
|---|---|---|
| A thing that happened | `timestamp`, UTC | an order was paid |
| A calendar day | `date`, no zone | a birthday, a due date |
| A future local time | `appointment`: local time and zone name | the dentist on 3 May at 09:00 in Paris |

A future local time must keep the zone **name**. An offset alone is not sufficient, because
governments change the rules ([RFC 9557](https://www.rfc-editor.org/rfc/rfc9557.html)). PostgreSQL
keeps only the UTC instant and not the zone
([documentation](https://www.postgresql.org/docs/current/datatype-datetime.html)). Gel keeps the
instant and the local types strictly apart ([documentation](https://docs.geldata.com/reference/stdlib/datetime)).

```
orders | where date(paid, "Europe/Berlin") = today()
invoices | where due < today() and status = "sent" | select number, late = today() - due
invoices | select number, reminder = workdays(due, 3)
subscriptions | select id, next = add_months(started, 1)
```

- **The database has a zone.** `today()`, `date(t)` and `month(t)` use it. The default is UTC, so
  existing queries keep their result.
- **Month steps** go to the last day of a short month: 31 January plus one month is 28 February.
  PostgreSQL and Gel do the same.
- **Clock changes.** A local time that occurs two times means the first one. A local time that does not
  exist uses the offset from before the gap ([RFC 5545, 3.3.5](https://www.rfc-editor.org/rfc/rfc5545)).
- **Holidays** are data: a normal collection with a date field. The time zone database has none, and we
  found no official list. The plan is `workdays(d, n, holidays)`, as `WORKDAY` in
  [Airtable](https://support.airtable.com/docs/formula-field-reference). Now, `workdays(d, n)` leaves out
  only Saturday and Sunday.
- **Time zone data changes** a few times each year, sometimes with little notice
  ([IANA](https://data.iana.org/time-zones/tz-link.html)). The program contains the data, and shows its
  version in `describe` and in the metrics. An `appointment` stores the local time and the zone, and
  its instant is computed on read. Thus new rules correct it without a change to the file. Such a field
  has no index, because the order of its values can change with the rules (**our choice**).

## Choices (F)

```
status: choice [draft, sent, paid, void] = draft

orders | group status | agg count()      # in the order of the list
```

- A record stores the number of the choice. A new name changes the schema and no record.
- `sort`, `<` and `>` use the order of the list. PostgreSQL has the same rule, but cannot remove or
  reorder a value ([documentation](https://www.postgresql.org/docs/current/datatype-enum.html)). Here
  the position is separate from the number, so both are possible. A new order builds the index again.
- A write with an unknown name fails, and the error gives the nearest name. Airtable has the same rule
  and creates the choice only with an extra flag
  ([documentation](https://airtable.com/developers/web/api/field-model)). An agent that writes `payed`
  must not make a new choice.
- At an import, `--choice status` or the type "Choice" in the app makes the list from the texts in the
  file. The program never does this alone, because later records could not have a new text.
- To remove a choice that records use, you name its replacement. Baserow makes these cells empty
  ([documentation](https://baserow.io/user-docs/single-select-field)), which loses data without a word.

## Money (F)

```
total: money EUR          # one currency for the field
```

- The value is an exact decimal, never a float.
- The number of digits comes from ISO 4217: 2 for EUR, 0 for JPY. A fixed factor of 100 is wrong
  ([Stripe](https://docs.stripe.com/currencies)). A write with too many digits fails.
- **No automatic exchange rates.** Store the rate in the record on the day of the sale (**our choice**).

**Planned: a currency for each value.** A field with only `money` would keep values such as `12.50 USD`:

```
paid: money

payments | group currency(paid) | agg sum(paid)
```

`sum` over two currencies would be an error with the hint to group by currency. A silent sum is the worst
answer that a money column can give.

## Required, unique, checks, defaults, computed fields (F)

- `required`: null is not permitted. `unique`: an index refuses a second equal value.
- **Two nulls do not conflict** in a `unique` field. This is also the default of
  [PostgreSQL](https://www.postgresql.org/docs/current/ddl-constraints.html).
- **A check must be true.** In PostgreSQL a check also passes when its result is null. LobsterQuery has
  no third truth value, so `total >= 0` is false for null and the write fails.
- `unique (customer, month)` for more than one field.
- A new rule on existing data first reads all records. If some break the rule, nothing changes, and the
  error gives the number and the first ten ids.
- A computed field uses only its own record. It is computed on read and takes no space. The plan is an
  index for one that does not use `today()` or `now()`. PostgreSQL has the same limits
  ([documentation](https://www.postgresql.org/docs/current/ddl-generated-columns.html)).

## Automatic numbers (F)

```
number: auto "INV-{year}-{0000}"      # INV-2026-0001, starts again each year
```

The EU asks for a sequential number, in one or more series, that identifies the invoice
([Directive 2006/112/EC, article 226](https://eur-lex.europa.eu/legal-content/EN/TXT/?uri=CELEX:32006L0112)).
A PostgreSQL sequence cannot give numbers without gaps
([documentation](https://www.postgresql.org/docs/current/functions-sequence.html)), because it does not
go back after a failure. LobsterDB has one writer, so the counter is a part of the same commit as the
record. A failed write leaves no gap.

A record with an automatic number cannot be deleted. It stays with the status `void`. This is
**our choice**; the law of your country can ask for more, so ask your accountant.

## Files (F)

`photo: file` stores the bytes, the name, the media type and the SHA-256. One file has a maximum of
25 MB (**our choice**). The content is in the database file, so a backup has everything.

- A record has only the name, the type, the size and the SHA-256. The content is in a separate tree, so
  a query, a sort and a change of another field never read it.
- The same content in two records takes its space one time. The history keeps an earlier file, so an
  undo gives it back. The content goes away with the last record and the last state that use it.
- A query returns the name, the type, the size and the SHA-256, and never the bytes. An export too: only a backup has
  the content.
- The database does not look in a file. The server sends it as a download and never shows it as a page,
  so an HTML file cannot run in the browser. The desktop app saves a copy and never opens it. The
  [web app](web.md#files-and-pictures) also shows PNG, JPEG, GIF and WebP pictures.

## Trash, history and audit (M3)

```
lobster undo shop.lobster 1841
lobster history shop.lobster orders 42
orders as of "2026-12-01" | agg sum(total)
```

- There is no separate trash: the history has a deleted record for 90 days, and an undo gives it back.
  The time is 30 days in [Notion](https://www.notion.com/help/duplicate-delete-and-restore-content),
  7 in [Airtable](https://support.airtable.com/docs/managing-trash-in-airtable) and 3 in
  [Baserow](https://baserow.io/user-docs/data-recovery-and-deletion).
- A deleted record does not hold its `unique` value. An undo that conflicts gives an error.
- `purge` removes a record and its earlier values from the history. The law can require you to erase personal data, and
  a purge alone is not enough for this. [After a purge or a deleted history](after-purge.md) has the next steps.
- The history has the token or the user, the time, the fields before and after, and the reason that an
  agent gave. No command changes a line of the history.
- Only the owner can purge or shorten the history. An agent with write access cannot hide what it did.

## Triggers (S), done

The language is in [lobsterquery.md](lobsterquery.md#triggers).

```
on update when status = "paid" and old.status != "paid"
do insert payments { order: id, amount: total, at: now() }
```

- A trigger is LobsterQuery with a write, and not a script. It cannot use the network, files or a
  loop.
- It runs **in the same transaction**. An error stops the complete write.
- Triggers of one event run in the order of the schema. PostgreSQL uses the alphabet
  ([documentation](https://www.postgresql.org/docs/current/trigger-definition.html)).
- A trigger does not start itself again, which is also the default of
  [SQLite](https://www.sqlite.org/pragma.html). A chain has a maximum of 8 steps, 10,000 changed
  records and 1 second. After a limit, the complete write fails.
- The result of the write lists each trigger that ran and what it changed. A dry run shows it before.

## Scheduled actions (S), done

The language is in [lobsterquery.md](lobsterquery.md#scheduled-actions).

```
every day at 09:00 "Europe/Berlin"
do update invoices where status = "sent" and due < today() set reminder = today()
```

- The server runs them. The app and the command line do not, and `describe` says so.
- The planned time of the newest run is saved in the commit of the run, so a restart cannot run it two
  times.
- **After a stop, a missed action runs one time**, not one time for each missed day. systemd does this
  with `Persistent=`
  ([documentation](https://www.freedesktop.org/software/systemd/man/latest/systemd.timer.html)).
  `skip missed` turns it off.
- A clock change follows the rules above: never two times, never zero times.
- Each run is in the log with its time, its result and the number of changed records.

## Webhooks (S)

Planned. The program does not have them.

- A trigger or a schedule puts a message into an outbox in the same commit. The server sends it after
  the commit. A failed write thus sends nothing, and a crash loses nothing.
- The format is [Standard Webhooks](https://github.com/standard-webhooks/standard-webhooks/blob/main/spec/standard-webhooks.md):
  `webhook-id`, `webhook-timestamp` and `webhook-signature` with HMAC-SHA256 over all three parts.
- A message can arrive two times or in another order. The receiver uses `webhook-id` to find a repeat.
- Repeats become slower, and stop after three days. Only a `2xx` answer is a success.
- **SSRF.** Only `https`, only hosts that the admin listed, no redirects. The server resolves the name,
  refuses private, loopback, link-local and metadata addresses, and connects to the address that it
  checked ([OWASP](https://cheatsheetseries.owasp.org/cheatsheets/Server_Side_Request_Forgery_Prevention_Cheat_Sheet.html)).

## Roles and row rules (S)

Done, see [server.md](server.md#tokens): `read customers, orders; write orders where owner = me()`.

- A role without a line for a collection cannot see it. The same query gives an "unknown collection"
  error, so the name does not leak.
- A rule filters what a role reads and also what it writes. PostgreSQL has the same model
  ([documentation](https://www.postgresql.org/docs/current/ddl-rowsecurity.html)).
- **A known leak:** a `unique` error can tell that a hidden record exists. PostgreSQL documents the same
  leak. The error text gives no value and no id. `SECURITY.md` lists it.

## Repeating dates (S)

Planned. The program does not have them.

`repeat: "every month on 31"` uses the rules of RFC 5545. A month without this day is skipped, and
"last day" is a separate word. We support day, week, month and year, a step, weekdays, an end date and
a count. We do not support the complete RRULE language.

## Search, reports and exports (M4)

- An export writes Excel, CSV or JSON. In CSV, it puts `'` before a text that starts like a formula, because a
  spreadsheet could run it ([OWASP](https://community.owasp.org/attacks/CSV_Injection)). A number and a phone
  number stay as they are.
- **Planned:** `notes | search "late delivery" | take 10` uses an index and sorts the best result first, with BM25
  as in [SQLite FTS5](https://www.sqlite.org/fts5.html). Punctuation in the text is never an operator.
- **Planned:** a saved query has a name, and an agent can run it as a tool.

## File format

[The file format](format.md) describes what the file has now. **The owner must approve each planned change
before any code.**

| Change | For | State |
|---|---|---|
| A list of features in the meta page: a program that does not know one refuses to write, or to open | each later change | now |
| Record tag 10, money with a currency: 3 letters and a decimal | `money` with a currency for each value | planned |
| Record tag 11, local time and zone | `appointment` | now |
| Record tag 12, reference to file content | `file` | now |
| Words in the schema JSON: choices, rules, defaults, computed fields, triggers | F, S | now |
| A tree for the outbox | webhooks | planned |

A choice is an `int` in the record and `money EUR` is a `decimal`, so they need no new tag. A new program
opens a version 1 file and changes it only when you use a new feature. Before that it makes a copy.

## Order

1. The feature list in the meta page, then choices, rules, defaults and automatic numbers: done.
2. Time zones and date functions, money, computed fields, files: done. Holidays and a currency for each
   value are planned.
3. With the server: roles, triggers and schedules are done. Webhooks and repeating dates are planned.
4. History, undo, dry run and export: done. Search and saved queries are planned.

## Not verified

- How Airtable limits the time of one automation, and in which order automations run.
- Whether the tax law of each EU country permits a gap in invoice numbers.
