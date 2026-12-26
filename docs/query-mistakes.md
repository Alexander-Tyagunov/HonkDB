# Mistakes in queries

The first part has queries that give an error, with the text of the error and the correct query. The second part has
queries that give no error and a wrong answer, so read that one too. The data is
[the example shop](query-guide.md#the-example-shop). A test runs each query and compares each error and each result.

## How to read an error

An error names the wrong word, and often has a hint with the correct one. The web app shows both below the editor. When
the hint is a name, the button **Use** puts it into the query. `lobster query` and an agent get the place in the text too:
`start` and `end` count the bytes.

## Queries with an error

### SQL instead of LobsterQuery

```wrong
SELECT * FROM orders WHERE total > 100
```

```text
this is SQL, not LobsterQuery
start with a collection: orders | where total > 100 | take 10
```

```
orders | where total > 100 | select id, total
```

| id | total |
| --- | --- |
| 2 | 120 |
| 4 | 280 |

`limit`, `order by` and `having` are `take`, `sort` and `where` here. The error for each of them names the correct word.

### A join

```wrong
orders | join customers
```

```text
there is no join stage
follow a link with a dot: orders | select customer.name
```

```
orders | take 2 | select id, customer.name
```

| id | customer.name |
| --- | --- |
| 1 | Ada Berg |
| 2 | Bo Costa |

### Text without quotes

```wrong
orders | where status = paid
```

```text
unknown field 'paid'
put text in quotes: "paid"
```

```
orders | where status = "paid" | agg count()
```

| count |
| --- |
| 3 |

### A number or an id in quotes

```wrong
orders | where id = "1"
```

```text
cannot compare int with string
use quotes for text, and no quotes for numbers, true and false; in params, give the type: {"type": "int", "value": "7"}
```

```
orders | where id = 1 | select id, total
```

| id | total |
| --- | --- |
| 1 | 89.5 |

### A link compared with a name

A link holds the `id` of a record. Compare a field of the record behind it.

```wrong
orders | where customer = "Ada Berg"
```

```text
cannot compare link customers with string
a link is an id; compare a field of it: customer.name = "Ada"
```

```
orders | where customer.name = "Ada Berg" | agg count()
```

| count |
| --- |
| 3 |

### A date without quotes, or in another form

```wrong
orders | where placed = 2026-01-05
```

```text
cannot compare date with int
```

```wrong
orders | where placed = "05.01.2026"
```

```text
'05.01.2026' is not a valid date
write a date as 2025-01-31
```

```
orders | where placed = "2026-01-05" | select id
```

| id |
| --- |
| 1 |

### Words that do not exist: between, like, is

`between` is two comparisons. `like` is `starts_with`, `contains` or `matches`. `is null` is `= null`.

```wrong
orders | where total between 50 and 100
```

```text
expected '|' and the next stage, found 'between'
```

```
orders | where total >= 50 and total <= 100 | select id, total
```

| id | total |
| --- | --- |
| 1 | 89.5 |
| 6 | 57 |

```wrong
customers | where name like "A%"
```

```text
expected '|' and the next stage, found 'like'
```

```
customers | where name starts_with "A" | select name
```

| name |
| --- |
| Ada Berg |

```wrong
orders | where note is null
```

```text
expected '|' and the next stage, found 'is'
```

```
orders | where note = null | select id
```

| id |
| --- |
| 2 |
| 4 |

### A calculation without a name

```wrong
orders | select id, total * 1.19
```

```text
this column needs a name
write name = expression, for example: cost = price * quantity
```

```
orders | take 1 | select id, gross = round(total * 1.19, 2)
```

| id | gross |
| --- | --- |
| 1 | 106.51 |

### A group without agg

```wrong
orders | group status
```

```text
expected '| agg' after group, found the end of the query
for example: group status | agg count(), sum(total)
```

```
orders | group status | agg count()
```

| status | count |
| --- | --- |
| open | 1 |
| paid | 3 |
| refunded | 1 |
| shipped | 1 |

### A field that a stage removed

After `select` and `agg`, only the new columns exist. Filter before them, or select the field too.

```wrong
orders | select customer.name | where total > 100
```

```text
unknown field 'total'
available: customer.name
```

```
orders | where total > 100 | select customer.name
```

| customer.name |
| --- |
| Bo Costa |
| Carla Diaz |

### The orders of a customer

A customer has no field `orders`. Start from `orders`, which has the link.

```wrong
customers | select name, orders.total
```

```text
unknown field 'orders'
available: id, name, email, country, since
```

```
orders | group customer.name | agg sum(total)
```

| customer.name | sum_total |
| --- | --- |
| Ada Berg | 165.5 |
| Bo Costa | 160 |
| Carla Diaz | 280 |

### Different values

```wrong
orders | distinct status
```

```text
unknown stage 'distinct'
available: where, select, sort, group, agg, take, skip
```

```
orders | group status | agg count() | select status
```

| status |
| --- |
| open |
| paid |
| refunded |
| shipped |

### A capital letter in a name

```wrong
Orders | take 1
```

```text
unknown collection 'Orders'
did you mean 'orders'?
```

```
orders | take 1 | select id
```

| id |
| --- |
| 1 |

### No bar between the stages

```wrong
orders where total > 100
```

```text
expected '|' and the next stage, found 'where'
```

```
orders | where total > 100 | agg count()
```

| count |
| --- |
| 2 |

## Queries with a wrong answer and no error

### take before sort

`take` keeps the first rows that arrive, so this does not find the two largest orders:

```
orders | take 2 | sort -total | select id, total
```

| id | total |
| --- | --- |
| 2 | 120 |
| 1 | 89.5 |

Sort first:

```
orders | sort -total | take 2 | select id, total
```

| id | total |
| --- | --- |
| 4 | 280 |
| 2 | 120 |

### Capital letters

The text `Paid` is not the text `paid`, so this counts nothing. A field with the type `choice` gives an error here.

```
orders | where status = "Paid" | agg count()
```

| count |
| --- |
| 0 |

Look at the values that exist, or compare `lower(status)`:

```
orders | group status | agg count()
```

| status | count |
| --- | --- |
| open | 1 |
| paid | 3 |
| refunded | 1 |
| shipped | 1 |

### Records without a value

`!=` also gives the records in which the field is null. The orders 2 and 4 have no note:

```
orders | where note != "gift wrap" | select id, note
```

| id | note |
| --- | --- |
| 2 | |
| 3 | call first |
| 4 | |
| 5 | Gift wrap |

```
orders | where note != null and note != "gift wrap" | select id, note
```

| id | note |
| --- | --- |
| 3 | call first |
| 5 | Gift wrap |

### A sum over the wrong collection

Each item links to its order. Order 4 has two items, so its total counts two times here. This is not the revenue:

```
items | agg wrong = sum(order.total)
```

| wrong |
| --- |
| 975 |

Add up a field in the collection where it is stored, or an amount of the items:

```
orders | agg revenue = sum(total)
```

| revenue |
| --- |
| 605.5 |

```
items | agg revenue = sum(price * quantity)
```

| revenue |
| --- |
| 605.5 |

### A pattern for a part of a text

`matches` compares the complete text, so this counts nothing:

```
orders | where note matches "gift" | agg count()
```

| count |
| --- |
| 0 |

```
orders | where note contains "gift" | agg count()
```

| count |
| --- |
| 2 |

### A page of rows that is not all rows

The web app shows at most 10,000 rows of a query, and then it says "The first 10,000 rows". An agent gets fewer rows and
the member `truncated`. Do not count or add up the rows that you see. Let `agg` do it, because it reads all of them.

## When a query is slow

The line below the editor says how many records the query read, and which index it used. `lobster query` and the MCP
server have the same in `stats`. [Speed](lobsterquery.md#speed) says which conditions use an index, and
[Fields and rules](fields.md) how to make one.
