# Import and export

LobsterDB reads Excel files (`.xlsx`, `.xlsm` and `.xls`), `.csv`, `.tsv`, `.json` and `.jsonl`. It writes
Excel, CSV, JSON and JSON lines. The app and the `lobster` command do the same.

## Import a file

Look at the file first. This changes nothing:

```text
lobster import my.lobster shop.xlsx
```

The answer is a recipe. It says for each tab of the file how to clean it, what it links to, and to which
collection it goes:

```text
tab "Customers"
into customers

tab "Orders 2026"
header 3
trim
number total
cast status to choice
link customer to customers by email
into orders_2026
```

LobsterDB finds this by itself:

- the tabs with data. Hidden sheets are left out;
- the row with the names, when a title is above the table;
- the separator and the encoding of a CSV file;
- the type of each column, also in texts such as `$1,234.50`, `(12.00)` or `24 Dec 2026`;
- links between tabs, when each value of a column is a key in another tab;
- an existing collection with the same name or the same columns.

When a date such as `1/2/2026` can have two meanings, the recipe has a remark. Check these first.

Import with the recipe as it is:

```text
lobster import my.lobster shop.xlsx --yes
```

Or save it, change it, and use it again for the file of the next month:

```text
lobster import my.lobster shop.xlsx > shop.recipe
lobster import my.lobster shop.xlsx --recipe shop.recipe
```

A program that adds many records through the server uses
[`/v1/load`](api/README.md#a-new-collection-and-labels-in-a-load). It can create a collection and link the new records
to each other. This part of the API is a draft.

An import is one transaction. After an error, the database is as before, and the error names the tab, the
step and the row.

In the app, drop the file on the window. Each tab of the file has a list of its columns, its first rows and
its steps. **Save the recipe** and **Use a recipe** work with the same files as the command.

![The import of a workbook with three tabs](screenshots/import.png)

## The lines of a recipe

A name can be the title in the file, such as `"Order No"`, or the name of the field, `order_no`. A line that
starts with `#` is a remark.

| Line | What it does |
|---|---|
| `tab "Orders"` | Starts the part for a tab. A file with one table needs no such line |
| `header 3` | The names are in row 3 |
| `into orders` | The collection. It is created when it does not exist |
| `link customer to customers by email` | The column has emails, and becomes a link to the customer with this email |
| `link customer to customers` | The column has record ids |
| `index status` | Makes filters and sorts on this field fast |
| `new fields phone, country` | Adds these fields when the collection exists without them |
| `update by email` | Changes the record with the same email, and adds the others. `update by id` works too |

A collection that exists gets no new field without a yes. For each column without a field, the command shows the name, the type and an example, and asks. It
also says which roles can use the new field. A script can use `--add-fields` and `--roles-can-use`. The records that were there have null in a new field.

The line `new fields` keeps the names for the next file. It never permits another column: the command asks again for a column that the line does not
have. When a role can use the collection, the command also asks about the roles each time. In the app, write the line in the recipe. The app then shows
the fields and the roles that can read and write them, and the import starts only after you select **Add these fields**.

A recipe that you saved keeps its names when somebody [renames a field](fields.md#rename-a-field-or-a-collection) in the database. The import then stops, and
the error names the column. The command also says the new name and the step to add, such as `rename phone to mobile`.

### A column with files

With `update by`, an empty cell makes the field of the record empty. But it never removes a file: when the record has a file and its cell
in this column is empty, the command and the app refuse the whole import and save nothing. The message has the column, the row and the
record. Leave the column out with `drop scan`, and all files stay as they are. Or put the file into the cell, and it replaces
the earlier one. Only a JSON file can have files in its cells: `"scan": {"name": "a.pdf", "content": "<base64>"}`.
After the import, the command and the app say how many files they replaced.

The [web app](web.md#files-and-pictures) is more strict: there, an import that changes records cannot have such a column.

### The steps

The steps run in their order:

| Step | What it does |
|---|---|
| `trim` | Removes spaces around all texts |
| `rename "Order No" to number` | Gives a column another name |
| `drop notes, internal_code` | Removes columns |
| `keep name, email` | Removes all other columns |
| `split name by " " into first, last` | Makes columns from the parts of a text |
| `join street, city by ", " into address` | Makes one column from several |
| `date placed as day.month.year` | Reads dates. Also `month/day/year` and `year-month-day` |
| `number total with comma` | Reads money and numbers. `with comma` is for `1.234,50` |
| `cast quantity to int` | Sets the type. `cast status to choice` makes a list of choices |
| `replace status "Pd" with "paid"` | Changes one value. `""` stands for an empty cell |
| `where total > 0` | Keeps only these rows |
| `set net = round(total / 1.19, 2)` | Calculates a column |
| `dedupe by email` | Keeps the first of the rows with the same email |

`where` and `set` use the expressions of [LobsterQuery](lobsterquery.md). `date`, `number`, `cast` and
`link` stop at a value that they cannot read. With `or empty` at the end, the value becomes empty.

A column with two currencies is an error, because $5 and €5 are not the same. Import each one alone.

## Export

```text
lobster export my.lobster customers --output customers.xlsx
lobster export my.lobster 'orders | where status = "paid" | select id, customer.name, total' --output paid.csv
lobster export my.lobster orders --output orders.xlsx --step 'drop notes' --step 'set year = year(placed)'
```

In the app, **Export** is next to the filter of a collection and next to the result of a query.

![The export of the paid orders](screenshots/export.png)

The end of the file name selects the kind of file. The steps are the same as in an import, and they do not
change the database. The file must not exist, and only you can read it.

The column `customer.name` of a query has the name `customer_name` in the file.

An exported file has the ids of the records. So you can change it in Excel, and import it with
`update by id`.

A JSON file has whole numbers, decimals, amounts of money, links and ids as texts, such as `"19.90"`, because many
programs round a JSON number. When you import it into a new collection, such a field becomes a text. Give its type in
the recipe, one line for each field: `cast due to decimal`. The id is still read as an id.

In a CSV file, a text that starts with `=`, `+`, `-` or `@` gets a `'` before it, because Excel would run it as
a formula. Spaces before the sign, and signs of full width such as `=` with the number U+FF1D, make no difference. Phone numbers such as
`+46 70 123` stay as they are. An Excel file keeps all texts as they are, because it knows that they are text.

**For data from other people, use an Excel file.** Some spreadsheets split a CSV file at semicolons or tabs, and not at commas. The
text `a;=1+1` then gives a cell with the formula `=1+1`. A text with a semicolon or a tab has quotes around it in the
file, but they prevent this only in the first column. When you open a CSV file, select the comma as the separator.

A sheet of Excel holds 1,048,575 records, and 15 digits of a number. A longer whole number or decimal becomes a text. A
`float` stays a number, and Excel shows at most 15 digits of it. CSV and JSON have all digits of a `float`, so a field
with the type `float` gets the same number back.

## Limits

| What | Limit |
|---|---|
| A file | 256 MiB. An `.xls` file: 32 MiB |
| Cells | 50 million. An `.xls` file: 10 million |
| Columns | 1000 |
| Empty rows between two rows of an Excel sheet | 100,000 |
| An Excel file, unpacked | 2 GiB, and 256 MiB for the list of texts |

Formulas are not calculated: the import takes the last result that Excel saved. A cell with an error such as
`#N/A` becomes empty, and the recipe has a remark. For `.ods`, `.xlsb` and Numbers, save the file as `.xlsx`
first. A workbook with a password must be saved without it.
