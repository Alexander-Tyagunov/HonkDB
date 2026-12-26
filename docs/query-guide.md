# Learn LobsterQuery

This page goes from the first query to sums over linked records. Each query has its real result below it, and a test
runs all of them again. [Mistakes in queries](query-mistakes.md) is a page of its own, and
[the reference](query-reference.md) has each function, type and limit.

You can type a query in the web app under **Ask a query**, in the desktop app, in `lobster shell`, or after
`lobster query`. A query never changes your data.

## The example shop

A shop has four collections. The customer in an order is a *link*: it holds the `id` of a record in `customers`.

`customers`:

| id | name | email | country | since |
| --- | --- | --- | --- | --- |
| 1 | Ada Berg | ada@example.com | UK | 2024-03-10 |
| 2 | Bo Costa | bo@example.com | DE | 2025-01-15 |
| 3 | Carla Diaz | carla@example.com | DE | 2025-06-01 |
| 4 | Dan Evans | | US | 2026-02-20 |

`products`:

| id | name | category | price |
| --- | --- | --- | --- |
| 1 | Red Lamp | office | 40 |
| 2 | Blue Mug | kitchen | 9.5 |
| 3 | Green Chair | office | 120 |
| 4 | Black Kite | toys | 15 |

`orders`:

| id | customer | status | placed | total | note |
| --- | --- | --- | --- | --- | --- |
| 1 | 1 | paid | 2026-01-05 | 89.5 | gift wrap |
| 2 | 2 | paid | 2026-01-20 | 120 | |
| 3 | 1 | open | 2026-02-03 | 19 | call first |
| 4 | 3 | shipped | 2026-02-14 | 280 | |
| 5 | 2 | refunded | 2026-03-01 | 40 | Gift wrap |
| 6 | 1 | paid | 2026-03-28 | 57 | gift wrap |

An order has one or more items. `order` and `product` are links too.

`items`:

| id | order | product | quantity | price |
| --- | --- | --- | --- | --- |
| 1 | 1 | 1 | 2 | 40 |
| 2 | 1 | 2 | 1 | 9.5 |
| 3 | 2 | 3 | 1 | 120 |
| 4 | 3 | 2 | 2 | 9.5 |
| 5 | 4 | 3 | 2 | 120 |
| 6 | 4 | 1 | 1 | 40 |
| 7 | 5 | 1 | 1 | 40 |
| 8 | 6 | 2 | 6 | 9.5 |

`lobster demo shop.lobster` makes a larger shop with the same names. The queries work there too, with other numbers.

## Read a query from left to right

A query starts with a collection. Each `|` gives the rows to the next *stage*. Add one stage, run the query, look at the
result, and add the next one.

```
orders | where total > 50 | sort -total | take 3 | select id, status, total
```

| id | status | total |
| --- | --- | --- |
| 4 | shipped | 280 |
| 2 | paid | 120 |
| 1 | paid | 89.5 |

1. `orders` gives all six orders.
2. `where total > 50` keeps five of them.
3. `sort -total` puts the largest total first. The minus sorts from high to low.
4. `take 3` keeps the first three rows.
5. `select` makes the columns of the result.

The stages run in this order, so another order gives another result.

## Find records

### Compare a field with a value

Text is in quotes. Numbers, `true` and `false` have no quotes.

```
orders | where status = "paid" and total >= 80 | select id, status, total
```

| id | status | total |
| --- | --- | --- |
| 1 | paid | 89.5 |
| 2 | paid | 120 |

The comparisons are `=`, `!=`, `<`, `<=`, `>` and `>=`. Join conditions with `and` and `or`, turn one around with `not`,
and use brackets when you mix `and` with `or`:

```
orders | where (status = "open" or status = "paid") and not total > 60 | select id, status, total
```

| id | status | total |
| --- | --- | --- |
| 3 | open | 19 |
| 6 | paid | 57 |

`in` compares with each value of a list, and `not in` keeps the others:

```
orders | where status not in ["paid", "shipped"] | select id, status
```

| id | status |
| --- | --- |
| 3 | open |
| 5 | refunded |

### Find a part of a text

`starts_with` looks at the start of a text, and `contains` at each place in it. Capital letters count:

```
orders | where note contains "gift" | select id, note
```

| id | note |
| --- | --- |
| 1 | gift wrap |
| 6 | gift wrap |

Order 5 has the note `Gift wrap` and is missing. `lower()` makes all letters small before the comparison:

```
orders | where lower(note) contains "gift" | select id, note
```

| id | note |
| --- | --- |
| 1 | gift wrap |
| 5 | Gift wrap |
| 6 | gift wrap |

### Find a form of a text

`matches` compares the **complete** text with a pattern, which is a regular expression. This one finds the addresses
with two or three letters before the `@`:

```
customers | where email matches "[a-z]{2,3}@.*" | select name, email
```

| name | email |
| --- | --- |
| Ada Berg | ada@example.com |
| Bo Costa | bo@example.com |

[Patterns](lobsterquery.md#patterns) has the rules.

### Find missing values

A field without a value is `null`. Compare it with `=` or `!=`:

```
customers | where email = null | select id, name
```

| id | name |
| --- | --- |
| 4 | Dan Evans |

A comparison such as `total > 100` is false for null. But `!=` is true for null, because null is not the same as the
text. So a condition with `!=` also gives the records without a value:

```
orders | where note != "gift wrap" | select id, note
```

| id | note |
| --- | --- |
| 2 | |
| 3 | call first |
| 4 | |
| 5 | Gift wrap |

Add `and note != null` when you do not want them.

### Find records by date

Write a date as year, month and day in quotes:

```
orders | where placed >= "2026-02-01" and placed < "2026-03-01" | select id, placed
```

| id | placed |
| --- | --- |
| 3 | 2026-02-03 |
| 4 | 2026-02-14 |

With `<` the next month, the end of the month is correct for each month. `today()` is the date of today, and a date
minus a number goes back by days. This finds the orders of the last 30 days:

```
orders | where placed >= today() - 30
```

## Follow a link

There are no joins. A dot goes from the link to a field of the record behind it:

```
orders | where customer.country = "DE" | select id, customer.name, total
```

| id | customer.name | total |
| --- | --- | --- |
| 2 | Bo Costa | 120 |
| 4 | Carla Diaz | 280 |
| 5 | Bo Costa | 40 |

Two dots follow two links, here from an item to its order and then to the customer:

```
items | where order.customer.name = "Ada Berg" | select id, product.name, quantity
```

| id | product.name | quantity |
| --- | --- | --- |
| 1 | Red Lamp | 2 |
| 2 | Blue Mug | 1 |
| 4 | Blue Mug | 2 |
| 8 | Blue Mug | 6 |

**Start from the collection that has the link.** `orders` has the field `customer`, so a query for orders can use
`customer.name`. A query for customers cannot use `orders.total`, because a customer can have many orders. Use `has()` for
a yes or no, and a group for a sum.

### Find records with or without a partner

`has(orders)` is true when at least one order links to the record:

```
customers | where not has(orders) | select id, name
```

| id | name |
| --- | --- |
| 4 | Dan Evans |

## Make columns

`select` can calculate. Give each calculation a name with `=`:

```
items | take 3 | select product.name, quantity, amount = price * quantity
```

| product.name | quantity | amount |
| --- | --- | --- |
| Red Lamp | 2 | 80 |
| Blue Mug | 1 | 9.5 |
| Green Chair | 1 | 120 |

After `select`, only its columns exist. So filter by another field before you select.

Money and other decimals are exact. `round` has the number of digits after the point:

```
orders | take 2 | select id, total, net = round(total / 1.19, 2)
```

| id | total | net |
| --- | --- | --- |
| 1 | 89.5 | 75.21 |
| 2 | 120 | 100.84 |

## Sort

The first key counts first, and the next one only for equal values. Null comes first, or last with a minus:

```
orders | sort status, -total | select id, status, total
```

| id | status | total |
| --- | --- | --- |
| 3 | open | 19 |
| 2 | paid | 120 |
| 1 | paid | 89.5 |
| 6 | paid | 57 |
| 5 | refunded | 40 |
| 4 | shipped | 280 |

Rows with equal keys have no fixed order. Add `id` at the end when the order must always be the same.

`skip` and `take` give one page of a long list, here the second page with two rows:

```
orders | sort id | skip 2 | take 2 | select id, placed
```

| id | placed |
| --- | --- |
| 3 | 2026-02-03 |
| 4 | 2026-02-14 |

## Count and add up

### One number for all rows

`agg` makes one row from all rows. It has `count()`, `sum(x)`, `avg(x)`, `min(x)` and `max(x)`:

```
orders | agg count(), sum(total), largest = max(total)
```

| count | sum_total | largest |
| --- | --- | --- |
| 6 | 605.5 | 280 |

`count(x)` counts only the rows with a value in `x`:

```
orders | agg orders = count(), notes = count(note)
```

| orders | notes |
| --- | --- |
| 6 | 4 |

### One row for each group

`group` comes before `agg` and says what belongs together:

```
orders | group status | agg n = count(), revenue = sum(total) | sort -revenue
```

| status | n | revenue |
| --- | --- | --- |
| shipped | 1 | 280 |
| paid | 3 | 266.5 |
| refunded | 1 | 40 |
| open | 1 | 19 |

You can group by a field behind a link, and by more than one value:

```
orders | group customer.country, status | agg n = count()
```

| customer.country | status | n |
| --- | --- | --- |
| DE | paid | 1 |
| DE | refunded | 1 |
| DE | shipped | 1 |
| UK | open | 1 |
| UK | paid | 2 |

### Filter the groups

A `where` before `group` chooses the records, and a `where` after `agg` chooses the groups:

```
orders | where status != "refunded" | group customer.name | agg revenue = sum(total) | where revenue > 150
```

| customer.name | revenue |
| --- | --- |
| Ada Berg | 165.5 |
| Carla Diaz | 280 |

### Count different values

There is no `distinct`. Group by the value to get each one only one time:

```
orders | group status | agg count() | select status
```

| status |
| --- |
| open |
| paid |
| refunded |
| shipped |

A second `agg` counts the groups. This is the number of customers who ordered something:

```
orders | group customer | agg count() | agg buyers = count()
```

| buyers |
| --- |
| 3 |

## Work with dates

`month`, `quarter` and `week` give a text that sorts correctly:

```
orders | group month = month(placed) | agg n = count(), revenue = sum(total)
```

| month | n | revenue |
| --- | --- | --- |
| 2026-01 | 2 | 209.5 |
| 2026-02 | 2 | 299 |
| 2026-03 | 2 | 97 |

`year` and `weekday` give a number. Monday is 1 and Sunday is 7:

```
orders | where weekday(placed) >= 6 | select id, placed, day = weekday(placed)
```

| id | placed | day |
| --- | --- | --- |
| 4 | 2026-02-14 | 6 |
| 5 | 2026-03-01 | 7 |
| 6 | 2026-03-28 | 6 |

A date plus a number moves by days. `workdays` leaves out Saturday and Sunday, and `add_months` moves by months:

```
orders | where id = 6 | select placed, due = placed + 14, sent = workdays(placed, 2), renewal = add_months(placed, 1)
```

| placed | due | sent | renewal |
| --- | --- | --- | --- |
| 2026-03-28 | 2026-04-11 | 2026-03-31 | 2026-04-28 |

A date minus a date gives the number of days between them.

## Look at earlier data

`as of` after the collection reads the records as they were at an earlier time. It works for as long as the database keeps
its history, which is 90 days for a new one:

```
orders as of today() - 7 | group status | agg count()
orders as of "2026-12-01" | where id = 1
```

[Earlier data](lobsterquery.md#earlier-data) has the details.

## Use a value from outside

When a person or a program gives the value, never put it into the text of the query. Write a name with `$`, and send
the value next to the query:

```bash
lobster query shop.lobster 'customers | where name = $name' --params '{"name": "Ada Berg"}'
```

Then the value stays a value, whatever is in it. [Parameters](lobsterquery.md#parameters) has the types.

## Questions and their queries

### Who are the best customers?

```
orders | where status != "refunded" | group customer.name | agg orders = count(), revenue = sum(total) | sort -revenue | take 3
```

| customer.name | orders | revenue |
| --- | --- | --- |
| Carla Diaz | 1 | 280 |
| Ada Berg | 3 | 165.5 |
| Bo Costa | 1 | 120 |

### What sold most?

```
items | group product.name | agg sold = sum(quantity), revenue = sum(price * quantity) | sort -sold | take 3
```

| product.name | sold | revenue |
| --- | --- | --- |
| Blue Mug | 9 | 85.5 |
| Red Lamp | 4 | 160 |
| Green Chair | 3 | 360 |

### Which products did nobody buy?

```
products | where not has(items) | select id, name
```

| id | name |
| --- | --- |
| 4 | Black Kite |

### How large is an average order in each country?

```
orders | group customer.country | agg n = count(), average = avg(total) | sort -average
```

| customer.country | n | average |
| --- | --- | --- |
| DE | 3 | 146.666666667 |
| UK | 3 | 55.166666667 |

### Which records are there two times?

```
orders | group customer, status | agg n = count() | where n > 1
```

| customer | status | n |
| --- | --- | --- |
| 1 | paid | 2 |

### How is the revenue of each month in each category?

```
items | group month = month(order.placed), product.category | agg revenue = sum(price * quantity)
```

| month | product.category | revenue |
| --- | --- | --- |
| 2026-01 | kitchen | 9.5 |
| 2026-01 | office | 200 |
| 2026-02 | kitchen | 19 |
| 2026-02 | office | 280 |
| 2026-03 | kitchen | 57 |
| 2026-03 | office | 40 |

### When was the last order of each customer?

```
orders | group customer.name | agg last = max(placed) | sort last
```

| customer.name | last |
| --- | --- |
| Carla Diaz | 2026-02-14 |
| Bo Costa | 2026-03-01 |
| Ada Berg | 2026-03-28 |

### Which orders are still open, the oldest first?

```
orders | where status = "open" | sort placed | select id, customer.name, placed, total
```

| id | customer.name | placed | total |
| --- | --- | --- | --- |
| 3 | Ada Berg | 2026-02-03 | 19 |
