# LobsterQuery v0

LobsterQuery is the query language of LobsterDB. The same query means the same in the command, in the web app and the desktop
app, on the server, over `ssh://`, for an agent and in each SDK. [Only the limits are different](#where-you-can-use-it).

A query starts with a collection. Each `|` sends the rows to the next stage. You read it
from left to right, and that is also the order in which it runs. [The reference](query-reference.md) has each stage,
operator, function, type and limit.

```
orders | where total > 100 | sort -total | take 10
```

## Why a new language

- **One order.** SQL starts to run at `FROM`, in the middle of the text. A pipe has the same
  order for reading, writing and running. A person or an agent can add one stage and look
  at the result. Google added a pipe syntax to SQL for this reason
  ([Shute et al., VLDB 2024](https://www.vldb.org/pvldb/vol17/p4051-shute.pdf)).
- **No joins to get wrong.** The schema knows the links, so `customer.country` is sufficient.
  A link goes to one record, so it cannot multiply the rows of a sum.
- **SQL habits work.** Agents know SQL best. In
  [Elastic's test of agents with a pipe language](https://www.elastic.co/search-labs/blog/text-to-esql-benchmark),
  the usual errors were wrong join keys, SQL syntax that the parser rejected, and
  incorrect counts after joins. A one-page syntax card in the prompt was their correction.
  Thus LobsterQuery accepts `=`, `<>`, `AND`, `desc` and `( )` lists, its errors give the
  correct word, and the MCP server includes the card below.
- **Nothing hidden.** Each result tells which index it used and how many rows it read.

## Card

```
collection | stage | stage ...

where CONDITION                 keep rows
select a, b.c, name = EXPR      choose columns; a dot follows a link
sort a, -b                      minus sorts from high to low
take N        skip N            limit rows
group a, b.c | agg AGG, ...     one row for each group
agg AGG, ...                    one row for all rows

FIRST       orders as of "2025-01-31"   as of today() - 7   as of change 12   earlier data
AGG         count()  sum(x)  avg(x)  min(x)  max(x)      name = sum(x) gives a name
CONDITION   = != < <= > >=   and or not   in [1, 2]   contains   starts_with   = null
            code matches "[A-Z]{2}-\d+"        the complete text has this form
            has(orders)   not has(orders)      a record of orders links to this one
EXPR        + - * /   lower upper round(x, 2)   today() now()   d + 14
            date year quarter month week weekday   add_months(d, 1)   workdays(d, 3)
VALUES      "text"  12.5  true  false  null  dates as text: "2025-01-31"
            $name takes a value from outside the query
```

## Examples

```
orders | where id = 42
orders | where status = "paid" and total > 100 | select id, customer.name, total
orders | where placed >= today() - 30 | agg count(), revenue = sum(total)
orders | group customer.country | agg n = count(), revenue = sum(total) | sort -revenue
orders | group month = month(placed) | agg sum(total) | where sum_total > 1000
items  | group product.category | agg sold = sum(quantity) | sort -sold | take 5
items  | where order.customer.country = "DE" | agg sum(quantity)
customers | where not has(orders) | select name, email
orders as of "2025-01-31" | group status | agg count(), sum(total)
customers | where email starts_with "ada" or name contains "Ada"
customers | where email matches "[^@ ]+@[^@ ]+" and not name matches "A.*"
```

## Rules

### Columns

- Each record has an `id`. Without `select` or `agg`, the result has all fields.
- A path keeps its text as its name: `select customer.name` gives the column `customer.name`.
- An aggregate without a name gets one: `sum(total)` is `sum_total` and `count()` is `count`. After `agg count()`, the
  name `count` is the number of records, and not a field with this name.
- Later stages use these names. After `select` or `agg`, only the new columns exist.
- `where` after `agg` filters the groups. SQL needs `HAVING` for this.

### Values

- `null` is equal only to `null`. The comparisons `<`, `<=`, `>` and `>=` with null are false,
  and `x != 5` is true when `x` is null. There is no third truth value.
- A calculation with null gives null. A division by zero gives null.
- `int / int` gives a decimal. A calculation with a float gives a float.
- A decimal is exact and has nine digits after the point. Division rounds the last digit.
- Write a float with a point or an exponent: `0.5` or `1.5e-7`. A number without them is an int, and above 2^63 - 1 it is an error. A
  parameter with the type `float` takes each float.
- A date plus or minus an int moves by days. A date minus a date gives days.
- Text comparison uses upper and lower case. Use `lower(name)` to ignore them.
- `money EUR` is an exact amount. Amounts of one currency have a sum, a difference and a ratio. Two
  currencies together are an error. A calculation with another number, such as `total * 1.19`, gives a
  decimal: use `round(total * 1.19, 2)`.
- A choice compares with a text: `status = "paid"`. A name that is not in the list is an error. `<`,
  `>`, `sort`, `min` and `max` use the order of the list; `lower(status)` gives text.
- Aggregates ignore null. The sum of no values is 0; the other results are null.
- A sum or an average whose sum is too large for its type is an error. The sum must fit after each record: the sum of the
  floats `1e308`, `1e308` and `-1e308` is an error.
- `month(d)`, `quarter(d)` and `week(d)` give text such as `"2025-03"`, `"2025-Q1"` and `"2025-W09"`,
  which sorts correctly. A week starts on Monday, and its number is that of ISO 8601. `weekday(d)` is
  1 for Monday and 7 for Sunday.
- `add_months(d, n)` uses the last day of a short month: 31 January plus one month is 28 February.
- `workdays(d, n)` moves by days from Monday to Friday. It does not know holidays. A negative `n` moves
  back in both functions. A timestamp keeps its time.
- Keywords ignore upper and lower case. Names do not. A comment starts with `#`.

### Patterns

`code matches "[A-Z]{2}-\d+"` is true when the complete text has this form. The pattern is a regular
expression.

- To find a part of a text, use `contains`: `note contains "urgent"`. For a part that needs a pattern, write
  `[\s\S]*` on both sides: `note matches "[\s\S]*INV-\d+[\s\S]*"`.
- **`.*` stops at the end of a line.** `not note matches ".*secret.*"` is true for a note with a line break before
  `secret`. In a role or a check, such a condition lets the record through, so use `contains` or `[\s\S]*` there.
- **`contains` looks at upper and lower case.** To ignore it in a role or a check, use
  `lower(note) contains "secret"`, or `(?i)` at the start of a pattern.
- `\d` is 0 to 9, `\w` is A to Z, a to z, 0 to 9 and `_`, and `\s` is a space, a tab or the end of a line.
  `.` is any character except the end of a line. `(?i)` at the start ignores upper and lower case.
- A backslash is a part of the pattern: write `\d`, and not `\\d`. In front of the quote that ends the
  text, it goes away: `"\""` is one quote.
- Null has no form, so `phone matches ".*"` is false for it. A choice uses the text of its name.
- Look-ahead, look-behind, back-references and `\p{...}` do not exist. Without them, the time for a value
  grows only with its length and with the size of the pattern.
- A pattern has at most 1000 bytes. It is a text in quotes or a parameter, directly after `matches` and
  without brackets. A query can use 20 patterns, and each one counts as 1 to 2 MiB of its memory.
  A text of more than 64 KiB gives an error, because `not` would make a "no" true.
- `lobster pattern '[A-Z]{2}-\d+' DE-1` explains a pattern and tries it, also on all values of a field.
- A pattern uses no index. Put a filter with an index before it.

### Parameters

Never put text from a person or another program into the text of a query. Write a name with a `$`, and
send the value apart from the query:

```
lobster query shop.lobster 'orders | where total > $least' --params '{"least": {"type": "decimal", "value": "99.50"}}'
```

The engine puts the value in its place after it has read the text. So a value cannot change what the
query does, whatever it contains.

- A text, a whole number, `true`, `false` and `null` need no type. For the others, send
  `{"type": T, "value": "..."}`. `T` is `string`, `int`, `float`, `decimal`, `bool`, `date`, `timestamp`,
  `appointment`, `choice`, `money EUR` with your currency, or `link customers` with your collection.
- `in $list` takes a list, which can be empty.
- A query can use one name at most 100 times. All its uses of lists have together at most 10,000 values, and
  all uses of values at most 4 MiB.
- `take`, `skip` and `as of change` also take a whole number: `take $n`.
- A parameter cannot be the name of a collection, a field or a function, and not a stage.
- A name without a value is an error, and also a value that the query does not use.

### Time zones

A database has one time zone, which `describe` shows. It is UTC until you set it. A query can use
another one: `lobster query --zone Asia/Tokyo`, or `zone` in a request.

- The zone decides when a day starts. `today()`, `date(t)`, `year(t)`, `quarter(t)`, `month(t)`,
  `week(t)` and `weekday(t)` of a timestamp use it.
- `date(t, "Asia/Tokyo")` is the day of a timestamp in that zone. Today in Tokyo is
  `date(now(), "Asia/Tokyo")`.
- A date compared with a timestamp is the start of that day: `start >= "2026-03-29"`.
- A time without an offset is a local time: `"2026-03-29T10:30"`. With an offset or `Z`, it is exact.
- An `appointment` is a local time with its own zone: `"2027-05-03T09:00[Europe/Paris]"`. Without a
  zone, it gets the zone of the database. `date(start)` is its day in that place, and `date(start, "UTC")`
  the day in another one. It compares by its moment, also with a timestamp: `start > now()`. It cannot have
  an index, because the moment changes when a government changes its clocks.
- `t + 1` for a timestamp or an appointment is the same local time on the next day, also when the clocks change between.
- A local time that occurs two times means the first one. A local time that the clocks skip uses the
  offset from before the change, so 02:30 becomes 03:30.
- A result has its timestamps in UTC, with a `Z`. The app shows them as local times with the offset.

### Links back

- `has(orders)` is true when one or more orders link to the record. It works before `select` and
  `agg`. It is also a value: `customers | group buyer = has(orders) | agg count()`.
- When orders have more than one link to customers, name the link: `has(orders.payer)`.

### Earlier data

- `orders as of "2025-01-31"` reads the records as they were at the end of that day in the time zone of
  the database. It needs a database that keeps a history, and a time after the start of that history.
- The time is a date, a timestamp, or a calculation such as `today() - 7`. It cannot use a field.
  `as of change 12` is the state directly after a change, with the number from `lobster history`.
- It applies to the complete query, so `customer.name` and `has(orders)` also use that time.
- The fields, their types and the computed fields are those of today. A field that did not exist is null.
- Records that somebody removed for ever are missing. The plan gives their number.
- Such a query scans the collection, because the indexes have only the values of today. It also reads all
  changes after that time, so a time long ago needs more work and memory.
- With a server, it needs a token with the role `write`, because it shows deleted values.

### Order

- Null sorts first, or last with `-`.
- Groups come in the order of their keys.
- Rows with equal sort values have no fixed order. Add `id` when the order is important:
  `sort -total, id`.

### Speed

The planner looks at the `where` stages at the start of the query. It uses an index, or the
id, for `=`, `!=`, `<`, `<=`, `>`, `>=`, `in` and `starts_with` between one field and a value.
It reads the B+tree to estimate the number of rows, and scans the collection when that is less
work. `sort` on one indexed field with `take` reads only the first rows of the index.

Each link has an index. Three things use it:

- A filter over a link, such as `customer.country = "DE"`. The planner finds the customers first
  and then their orders, when that is less work. The plan then says
  `index orders.customer from (index customers.country)`. If not, it reads the customer of each order.
  A calculation (`customer.age + 1 = 30`) always uses the second way.
- `has(orders)`, with one search in the index for each record.
- `group customer | agg count()`.

`agg count()` and `group status | agg count()` count the keys of an index and read no records, when
one index is sufficient for all filters. The plan then starts with `count`.

## Result

```json
{"columns":["id","total"],
 "types":["int","decimal"],
 "rows":[["981","1874.35"],["17","1820.10"]],
 "stats":{"plan":"index orders.total in reverse","rows":2,"scanned":2,"truncated":false,"elapsed_us":41}}
```

The column names occur once. This keeps large results short for an agent. `truncated` is true
when the caller's row limit removed rows. Ids, whole numbers, decimals and money are strings, so that no program rounds them, see
[Values](api/README.md#values). `lobster query` prints the same JSON for a file, for `ssh://HOST` and as the answer of the
[HTTP API](api/README.md). An agent gets [a shorter form](mcp.md#the-answer-of-a-query) with the same strings.

An error gives a code for programs, a message, often a hint, and the position:

```json
{"error":{"code":"unknown_name","message":"unknown field 'totl'","hint":"did you mean 'total'?","start":15,"end":19}}
```

## Where you can use it

A test runs the same queries on each of these paths. They give the same rows, and an error with the same code, hint and place.

| Path | Rows without a limit of your own | The most rows |
| --- | --- | --- |
| `lobster query` with a file, `lobster export` | all | all |
| `lobster query ssh://HOST` | 100,000 | 100,000 |
| `lobster shell` | 100 | 100 |
| `POST /v1/query` of the server, and each SDK | 1,000 | 100,000 |
| the tool `query` of an agent | 100 | 1,000 |
| **Ask a query** in the web app | 10,000 | 10,000 |
| **Ask a query** in the desktop app | 100,000 | 100,000 |

`truncated` in the result, or a line below the table, says that there are more rows. For all rows, use `lobster export`.

- Only the message of an error can be different. The server does not repeat a value of the query, because programs write errors to a log. With
  a file and for an agent, the message names the value: `'2026-02-30' is not a valid date`.
- The web app has a field for [parameters](#parameters) and one for the time zone, under **Values and time zone**. An export uses both. A plot
  uses neither. The desktop app has none, and uses the time zone of the database.

## Computed fields

A collection can have fields such as `overdue: bool := status = "sent" and due < today()`. In a query,
the name means the expression, so `bills | where overdue` uses an index of `status`. A result of
complete records has these fields after the stored ones. They work only in queries of their own
collection: `customer.overdue` is an error.

## Not in v0

- Filters inside `json` fields and in the content of files. You can select these fields and compare them
  with null. A file shows its name, type, size and `sha256`.
- The orders of a customer as a column, or a condition in `has()`. Start from `orders` and group by
  `customer`: `orders | where status = "paid" | group customer | agg count()`.
- Writes in a query. [Change records by hand](#change-records-by-hand) with `lobster write`, use `import`, the Rust API, or the `write` tool of the MCP server.

## Grammar

```
query      = name [ "as" "of" ( "change" count | expr ) ] { "|" stage } [ ";" ]
stage      = "where" expr | "select" items | "sort" keys | "take" count | "skip" count
           | [ "group" items "|" ] "agg" items
items      = item { "," item }          item = [ name "=" ] expr
keys       = key { "," key }            key  = [ "-" ] expr [ "asc" | "desc" ]
expr       = or-level, then: and < not < comparison < + - < * / < negative < value
comparison = sum ( "=" | "==" | "!=" | "<>" | "<" | "<=" | ">" | ">="
           | "contains" | "starts_with" ) sum | sum "matches" ( text | param ) | sum [ "not" ] "in" ( "[" expr { "," expr } "]" | param )
value      = text | number | "true" | "false" | "null" | path | call | param | "(" expr ")"
count      = int | param                 param = "$" name
path       = name { "." name }          call = name "(" [ expr { "," expr } ] ")"
```

## Triggers

A trigger belongs to a collection. After each write to it, the database makes more writes itself, in
the same change:

```text
on update when status = "paid" and old.status != "paid" do insert payments { order: id, amount: total, at: now() }
on insert do update products where id = new.product set stock = stock - new.quantity
on delete do delete notes where order = old.id; insert log { text: old.name }
```

- `on` has one or more of `insert`, `update` and `delete`, with commas between them. `when` is optional.
- There are three actions: `insert`, `update … where … set …` and `delete … where …`. A `;` is between two
  of them. To change all records, write `where true`.
- `new.total` is a field of the record that starts the trigger, after the write, and `old.total` is the
  field before it. In `when` and in the values of an `insert`, `total` is the same as `new.total`, or
  as `old.total` after a delete. After `update products` and `delete notes`, a name without a word
  before it is a field of these records.
- An event without an old or a new record gives null: `on insert, update when old.total != total` is
  true for an insert.
- A trigger uses the fields of its own record and of the records that it changes. A `where` can also
  follow the links of these records, and it uses indexes as a query does.
- A field without a value gets its default. All rules of the collection apply.
- An error in a trigger stops the complete change. The error has the name of the trigger.
- Triggers run in their order in the list. Each one sees the record as the first write left it.
- An update that changes nothing starts no trigger. `undo` and `purge` start none too, and an undo takes
  back what the triggers did.
- A trigger does not start itself, also not over another one. One write can start a chain of at most
  8 triggers, which change at most 10,000 records in at most 1 second. All triggers of one request to
  a server have 5 seconds. Over a limit, nothing is saved.

Set them in the app under Rules, or with `lobster trigger shop.lobster orders pay 'on update …'`. Over the
server, `set_trigger` needs a token with the role admin. Other clients can try a trigger with `dry_run`.
The answer of a write lists the triggers that ran.

## Change records by hand

`lobster write` and `lobster shell` run the actions of a trigger directly:

```text
insert customers { name: "Bo", country: "DE" }
update orders where id = 7 set status = "paid"
delete orders where status = "draft" and created_at < today() - 30
```

- A `;` is between two actions. All of them are one change, so all are saved, or none.
- To change all records, write `where true`. The commands ask before that.
- The limits are those of [a scheduled action](#scheduled-actions): 100,000 records and 5 seconds. The text has at most 4000 bytes.
- `old` and `new` do not exist here, because there is no event.
- `lobster query` and the tools for agents refuse them.

## Scheduled actions

A scheduled action belongs to the database. It has a time and the same actions as a trigger:

```text
every day at 09:00 "Europe/Berlin" do update invoices where status = "sent" and due < today() set status = "late"
every month on last at 23:30 do insert reports { day: today(), kind: "month" }
every 15 minutes skip missed do delete sessions where ends < now()
```

- The times are `every 15 minutes`, `every hour`, `every 2 hours`, `every day at 09:00`,
  `every weekday at 09:00` (Monday to Friday), `every monday, friday at 09:00`,
  `every month on 1 at 09:00` and `every month on last at 09:00`. A month without a day 31 has no run for
  `on 31`.
- The zone after the time is for the clock and for `today()`. Without it, it is the zone of the database.
- A day has one run, also when the clock changes. A time that is there two times means the first one,
  and a time that does not exist moves by the change, for example from 02:30 to 03:30.
- **Only `lobster serve` runs them.** The app and the commands do not.
- A run and the note that it is done are one commit, so an action does not run two times for one
  planned time. After a stop of the server, a missed action runs one time, and not one time for each
  day. With `skip missed`, a run that is more than 10 minutes late does not happen.
- A new or changed action runs the first time at its next planned time.
- A run changes at most 100,000 records in at most 5 seconds, with its triggers. The checks and
  computed fields of these records have 5 seconds too. Other writers wait for this time.
- When a run fails, it saves nothing. `lobster describe` shows the error, and the next try is at the
  next planned time.
- The history shows each run with the name `schedule` and the name of the action.

Set them in the app under Rules, or with `lobster schedule shop.lobster late 'every day at …'`. Add `--run` in
place of the rule to run one now. Over the server, `set_schedule` needs a token with the role admin.
Other clients can try it: with `dry_run`, the action runs one time and nothing is saved.
