# Tasks

Short instructions for usual work. Each one uses the shop of the demo, so you can try it without your own data:

```bash
honk demo shop.honk
```

The words *collection*, *record*, *field* and *link* are explained in [Start](start.md).

Close the app and stop the server first, because one program at a time can have the file open.

## Make a report

The number of orders and their sum for each status, in the last 30 days:

```bash
honk query shop.honk 'orders | where placed >= today() - 30 | group status | agg count(), sum(total)'
```

The sales of the last three months:

```bash
honk query shop.honk 'orders | group month = month(placed) | agg revenue = sum(total) | sort -month | take 3'
```

The three products that sold most:

```bash
honk query shop.honk 'items | group product.name | agg sold = sum(quantity) | sort -sold | take 3'
```

These queries are in [HonkQuery](honkquery.md), the query language of HonkDB.

## Find records without a partner

Customers who never ordered:

```bash
honk query shop.honk 'customers | where not has(orders) | select name, email'
```

## Give a table to someone

The recipient needs only a spreadsheet. The end of the file name selects the format:

```bash
honk export shop.honk 'orders | where status = "paid" | select id, customer.name, total' --output paid.xlsx
```

Select only the fields that the recipient needs. The file is not encrypted. When `paid.xlsx` exists already, the command
stops, so choose a new name.

## Change many records in a spreadsheet

1. Write the records to a file:

   ```bash
   honk export shop.honk customers --output customers.xlsx
   ```

2. Change the cells, and keep the column `id`. You can remove columns and rows that stay the same.
3. Make a backup, then import the file. `--update-by id` changes the records with these ids:

   ```bash
   honk backup shop.honk before-change.honk
   ```

   ```bash
   honk import shop.honk customers.xlsx --into customers --update-by id
   ```

A row with an `id` that does not exist becomes a new record. A row that you removed from the file deletes nothing.

## See who changed a record

```bash
honk history shop.honk customers 1
```

Each change has its number, its time, who made it, and the fields before and after it. To see a record as it was
after change 2:

```bash
honk query shop.honk 'customers as of change 2 | where id = 1'
```

## Take a change back

Look for the number of the change, and look at its records before you take it back:

```bash
honk history shop.honk --limit 5
```

```bash
honk history shop.honk --change 3
```

```bash
honk undo shop.honk 3
```

The undo is a new change, so you can take it back too. In the demo, change 3 exists only after you changed something.

## Move to another computer

1. Make a copy, which the command also checks:

   ```bash
   honk backup shop.honk shop-copy.honk
   ```

2. Move `shop-copy.honk` to the other computer. The copy has all data and the history, so use a way that nobody
   else can read.
3. On the other computer, make the database from it:

   ```bash
   honk restore shop-copy.honk shop.honk
   ```

The tokens of the server are not in the copy: make new ones. An encrypted database needs the same key there.

## Look after the file

Read the complete file and look for damage, for example once a month:

```bash
honk check shop.honk
```

Deleted records stay in the [history](configuration.md#settings-in-the-database), so the file does not get smaller at
once. When the history has ended for them, this writes the file again without the free space. The old file stays as
`shop.honk.before-upgrade`, so the disk needs space for both:

```bash
honk upgrade shop.honk
```

When something does not work, see [Problems](problems.md).
