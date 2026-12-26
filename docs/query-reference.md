# LobsterQuery reference

Each stage, operator, function, type and limit of the language. For the first steps, read
[LobsterQuery](lobsterquery.md). The examples use the shop that `lobster demo shop.lobster` makes. A test runs
each query that has its own block. We checked the short examples in the tables by hand.

## Stages

A query starts with the name of a collection. Each `|` gives the rows to the next stage.

| Stage | Effect |
| --- | --- |
| `where CONDITION` | keeps the rows for which the condition is true. Null counts as false |
| `select ITEM, ...` | makes new columns, and removes all others |
| `sort KEY, ...` | sorts by the first key, then by the next one. `-key` or `key desc` sorts from high to low |
| `take N` | keeps the first N rows |
| `skip N` | removes the first N rows |
| `group ITEM, ... \| agg AGG, ...` | one row for each different value of the items |
| `agg AGG, ...` | one row for all rows |

- An item is an expression, or `name = expression`. A calculation needs a name: `select net = total / 1.2`.
- `group` always has `agg` after it.
- Two columns cannot have the same name.
- The stages run in the order of the text. `take 10 | sort total` sorts only the ten rows that `take` kept.

```
orders | where status = "paid" | sort -total | skip 10 | take 5 | select id, customer.name, total
orders | group status, year = year(placed) | agg n = count(), largest = max(total) | sort -n
```

## Aggregates

They work only in `agg`, and they ignore null.

| Aggregate | Argument | Result |
| --- | --- | --- |
| `count()` | none | the number of rows, an `int` |
| `count(x)` | any type | the number of rows in which `x` is not null |
| `sum(x)` | `int`, `float`, `decimal`, `money` | the type of `x`. It is 0 without values |
| `avg(x)` | `int`, `float`, `decimal`, `money` | `float` for a `float`, and `decimal` for the others. It is null without values |
| `min(x)`, `max(x)` | each type that has an order | the type of `x`. It is null without values |

Without a name, `sum(total)` is the column `sum_total`, `sum(order.total)` is `sum_order_total`, and `count()` is
`count`. An aggregate of a calculation needs a name:

```
items | agg revenue = sum(price * quantity)
```

## Operators

From the weakest to the strongest. Operators in one row have the same strength, and brackets come first.

| Operator | Values | Result |
| --- | --- | --- |
| `or`, `\|\|` | conditions | `bool` |
| `and`, `&&` | conditions | `bool` |
| `not`, `!` | a condition | `bool` |
| `=` or `==`, `!=` or `<>`, `<`, `<=`, `>`, `>=` | two values that can be compared, see below | `bool` |
| `in [a, b]`, `not in [a, b]` | a value and a list of constant values | `bool` |
| `contains`, `starts_with` | text or a choice, and text | `bool` |
| `matches` | text or a choice, and a pattern: a text or a parameter | `bool` |
| `+`, `-` | numbers, or a time and a number of days | see below |
| `*`, `/` | numbers | see below |
| `-x` | a number | the type of `x` |

### Comparisons

- Numbers of all types compare with each other, also with the id in a link. Two amounts of money need the same currency.
- A `date`, a `timestamp` and an `appointment` compare with each other. A date then means the start of its day.
- A text in quotes takes the type of the other side: `placed >= "2026-12-01"`, `status = "paid"`.
- Text compares with text only. Capital letters count, so use `lower(name)` to ignore them.
- `json` and `file` compare only with null.
- `x = null` and `x != null` test for a missing value.
- `matches` is true when the complete text fits the pattern, a regular expression. Null fits no pattern, so the result is
  false. [Patterns](lobsterquery.md#patterns) has the details.
- `.*` stops at the end of a line. To find a part of a text, use `contains`, or `[\s\S]*` in place of `.*`.

```
customers | where email matches "[^@ ]+@[^@ ]+" and not name matches "A.*"
```

### Calculations

| Calculation | Result |
| --- | --- |
| `int` with `int` | `int`, but `/` gives a `decimal` |
| `decimal` with `int` or `decimal` | `decimal`, with nine digits after the point |
| `float` with another number | `float` |
| `money` `+` or `-` `money` of the same currency | `money` |
| `money` `/` `money` of the same currency | `decimal` |
| `money` with another number | `decimal` |
| `date` `+` or `-` `int` | a `date`, moved by days |
| `date` `-` `date` | the number of days, an `int` |
| `timestamp` or `appointment` `+` or `-` `int` | the same local time on another day |

A calculation with null gives null, and so does a division by zero. A result that is too large is an error.

## Functions

A *time* is a `date`, a `timestamp` or an `appointment`. Null gives null.

| Function | Result | Example |
| --- | --- | --- |
| `lower(x)`, `upper(x)` | text. `x` is text or a choice | `lower("Ada")` is `"ada"` |
| `round(x)`, `round(x, n)` | a number of the same type, with 0 to 9 digits after the point | `round(2.345, 2)` is `2.35` |
| `today()` | the `date` of today | |
| `now()` | the `timestamp` of the query | |
| `date(t)` | the `date` of a time | |
| `date(t, "ZONE")` | the `date` of a timestamp or an appointment in that zone | `date(now(), "Asia/Tokyo")` |
| `year(t)` | an `int` | `year("2025-03-31")` is `2025` |
| `quarter(t)` | text | `quarter("2025-03-31")` is `"2025-Q1"` |
| `month(t)` | text | `month("2025-03-31")` is `"2025-03"` |
| `week(t)` | text, with the week of ISO 8601 | `week("2025-03-31")` is `"2025-W14"` |
| `weekday(t)` | an `int` from 1 for Monday to 7 for Sunday | `weekday("2025-03-31")` is `1` |
| `add_months(t, n)` | a time of the same type | `add_months("2025-01-31", 1)` is `2025-02-28` |
| `workdays(t, n)` | a time of the same type, moved from Monday to Friday | `workdays("2025-03-28", 1)` is `2025-03-31` |
| `has(COLLECTION)`, `has(COLLECTION.LINK)` | `bool`: true when a record there links to this one | `has(orders)` |

- `has()` works only before `select` and `agg`.
- `me()` works only in the rule of a role, see [Tokens](server.md#tokens).

```
orders | where weekday(placed) >= 6 | group month = month(placed) | agg weekend = count()
customers | where has(orders) and year(since) >= 2020 | agg count()
```

## Values in the text

| Value | How to write it |
| --- | --- |
| text | `"Ada"` or `'Ada'`. `\"`, `\\`, `\n` and `\t` have their usual meaning |
| pattern after `matches` | `"[A-Z]{2}-\d+"`. A backslash is a part of the pattern, but in front of the quote that ends the text it goes away |
| number | `12`, `12.5`, `1_000_000` or `1.5e-7`. A number with an exponent is a float |
| `bool` and null | `true`, `false`, `null` |
| `date` | `"2025-01-31"` |
| `timestamp` | `"2025-01-31T10:30"` as a local time, or with `Z` or an offset |
| `appointment` | `"2027-05-03T09:00[Europe/Paris]"` |
| parameter | `$name`, see [Parameters](lobsterquery.md#parameters) |

A `#` starts a comment, which ends with the line.

## Types of fields

| Type | Values |
| --- | --- |
| `string` | text in UTF-8 |
| `int` | a whole number of 64 bits |
| `float` | a number of 64 bits. LobsterDB keeps it exactly, but no such number is exactly 0.1. For money and other exact values, use `money` or `decimal` |
| `decimal` | an exact number with nine digits after the point |
| `money EUR` | an exact amount of one currency |
| `bool` | `true` or `false` |
| `date`, `timestamp`, `appointment` | a day, a moment, and a local time with its own zone |
| `choice [draft, sent, paid]` | one text of the list |
| `link customers` | the `id` of a record in another collection |
| `file` | a file with a name and a media type |
| `json` | any JSON |

## Errors

An error stops the query. It has a `code` for programs, a `message` and often a `hint`. `start` and `end` are the
place in the text, in bytes:

```json
{"error":{"code":"unknown_name","message":"unknown field 'totl'","hint":"did you mean 'total'?","start":15,"end":19}}
```

| Code | Reason |
| --- | --- |
| `invalid_query` | the text of the query is wrong |
| `invalid_input` | the text is right, and the query cannot run, for example because a sum is too large |
| `unknown_name` | a collection, field, function or parameter does not exist, or the client cannot see it |
| `invalid_value` | a parameter does not fit its type, or it has another currency or another collection than the field |
| `query_too_large` | the query needs more memory than it can have |
| `query_timeout` | the query needs more than its time |

Words from SQL get a hint: `limit` says to use `take`, and `join` shows how to follow a link.

## Limits of a query

| Limit | Value |
| --- | --- |
| Text | 64 KiB |
| Expressions inside of each other | 64 levels |
| Operators | 1,000 |
| Parameters | 1,000 |
| Uses of one parameter | 100 |
| Values in all lists together | 10,000 |
| Patterns | 20, each with at most 1,000 bytes |
| Text that a pattern tests | 64 KiB. A longer one gives an error |
| Bytes of all parameter values | 4 MiB |

[The server](server.md#limits) has more limits for the time, the memory and the rows.
