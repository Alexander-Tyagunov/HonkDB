# First steps in the web app

This takes about fifteen minutes with an example shop, and needs no knowledge of databases. [The web app](web.md) has the
details of each screen, the accounts and the limits.

## Four words

- A *collection* is like one sheet of a spreadsheet, for example `customers`.
- A *record* is one row in it: one customer. Each record has a number, its `id`.
- A *field* is one column, such as `name` or `country`. Each field has a type, for example text, number or date.
- A *link* is a field that points to a record in another collection. The field `customer` of an order points to one customer.

## Open the example shop

```bash
lobster demo shop.lobster
```

```bash
lobster web-view shop.lobster
```

The second command opens the web app in your browser and signs you in. Your collections are at the left, with the number
of records in each one. Press Ctrl-C in the terminal to stop.

For your own data, open your own file, or start with an empty one from `lobster new my.lobster`. An empty database shows
the buttons **Import a file** and **New collection**.

## Look at your records

1. Select `orders` at the left. Each row is one order.
2. Select the title of a column to sort by it. Select it again to turn the order around.
3. Select a row. The complete record opens at the right. The name in `customer` is a link: select it to open the customer.
4. In a customer, **Linked from** counts the orders that point to this customer.
5. Write a condition into the field above the table and press Enter:

   ```
   status = "open" and total > 100
   ```

The cross beside the number of records shows all of them again. Cmd K, or Ctrl K, finds a collection by its name.

## Add and change a record

1. **Add a record** opens a form with one input for each field. An account that can only read does not see this button.
2. For a change, open a record and select **Edit**.
3. **Save** writes it. When a value does not fit the type or a rule, the page says which one, and saves nothing.

When somebody else saved the same record before you, you see both values and select one for each field.

## Take a change back

**History** shows each saved change, with who made it and when. **Show** lists its records with the values before and
after it. **Take back** gives these records their old values. This is a change too, so you can also take it back.

## Bring your own file

1. Select **Import a file**, and select or drop an Excel, CSV or JSON file.
2. The page suggests a collection, a type for each column, and links to records that exist. Change what is wrong.
3. **Check the import** tries it and saves nothing. Read what it says.
4. Save it.

An import is one change in the history, so **Take back** removes it completely. [The import](web.md#import-a-file) has more.

## Ask a question

The filter shows records of one collection. **Ask a query** can also count, add up and combine collections. Type this, and press
Cmd Enter, or Ctrl Enter:

```
orders | group status | agg n = count(), revenue = sum(total) | sort -revenue
```

Read it from left to right: take the orders, put those with the same status together, count them and add up their
totals, and show the largest sum first. A query never changes your data, so you can try everything.

- While you type, the editor suggests names and words. Tab takes the one with the hint.
- An error is below the editor, and often names the correct word.
- The button **Edit as query** beside the filter opens it as a query, which is a good start.
- **Export** writes all rows to a file, and **Plot** makes a plot of them.

[Learn LobsterQuery](query-guide.md) goes on from here, with a result for each query.

## See the numbers as charts

Open a collection and select **Charts** at the top. The page draws the numbers that it finds, such as the sum for each month.
**Plot** beside it makes one plot from the fields that you select. The button at each chart opens the query behind it, so you can
check the numbers or change them.

## Open what an agent cited

An agent can end a sentence about your data with a citation such as `[orders 17](#record/orders/17?...)`. Copy it, select **Go to** and paste it. The record
opens with the cited fields marked. When your account can read the history, the page also says if they changed since the answer of the agent.
See [Cite a record or a query](mcp.md#cite-a-record-or-a-query).

## Find help

**Help** at the left has all documents of this version, also without the internet. It opens at the part for the screen on which you
are. In an example, the button with the triangle runs the query on your data.

Each section has an address, such as `query-guide#follow-a-link`. An agent that is connected to LobsterDB names this address when
it answers a question about LobsterDB. To check the answer, paste the address into the search of **Help**, and the section opens. In a
terminal, `lobster docs query-guide#follow-a-link` prints the same text. The button beside a heading copies its citation for
somebody else.
