# Start

HonkDB keeps data in *collections*, such as customers and orders. A collection is like a sheet of a spreadsheet: a
*record* is one row, and a *field* is one column. A *link* in an order points to its customer.

This takes about ten minutes. You make a small shop with customers and orders, ask questions, and connect
an agent. All data is in one file, `my.honk`.

## Install

[honkdb.com/download](https://honkdb.com/download) has the app and the command for a Mac, Windows and Linux.
[Install](install.md) has the steps for each file. The commands below are for a Mac and Linux. On Windows, use the app, or read
[where the command is](install.md#windows).

You can also build HonkDB yourself. For that, you need [Rust](https://rustup.rs):

```bash
git clone https://github.com/Alexander-Tyagunov/HonkDB.git && cd HonkDB
```

```bash
cargo install --locked --path crates/honk-cli
```

`cargo run --release -p honk-app` starts the app from the source code. Each step below also works in the app.
**Help** in the app has these documents, also without the internet.
Close the app before you use a command, because one program at a time can have the file open.

## Bring your data

First go to a folder of your own, so that your data is not between the files of the program.
A spreadsheet can save a table as CSV. For the example, make two small files:

```bash
printf 'id,name,country\n1,Ada,UK\n2,Grace,US\n3,Linus,FI\n' > customers.csv
```

```bash
printf 'customer,status,total,placed\n1,paid,120.50,2026-12-01\n1,open,30,2026-12-05\n2,paid,75.25,2026-12-06\n' > orders.csv
```

Make a database and import them. HonkDB finds the type of each column. A column with the `id` of another
collection becomes a link, and `--choice` allows only the texts that are in the file:

```bash
honk new my.honk
```

```bash
honk import my.honk customers.csv --into customers
```

```bash
honk import my.honk orders.csv --into orders --link customer=customers --choice status
```

`honk describe my.honk` shows the result:

```text
customers (3 records)
  id: int
  name: string
  country: string
orders (3 records)
  id: int
  customer: link customers
  status: choice [paid, open]
  total: decimal
  placed: date
```

For an Excel file with several tabs, `honk import my.honk shop.xlsx` suggests what to do with each tab.
See [Import and export](import.md).

## Ask

A query reads from left to right, and a dot follows a link:

```bash
honk query my.honk 'orders | where status = "paid" | select customer.name, total | sort -total'
```

```bash
honk query my.honk 'customers | where not has(orders) | select name'
```

The first one gives Ada with 120.5 and Grace with 75.25. The second one gives Linus, who has no orders. The answer is
one line of JSON. `columns` has the names, and `rows` the values in the same order:

```json
{"columns":["customer.name","total"],"types":["string","decimal"],"rows":[["Ada","120.5"],["Grace","75.25"]],"stats":{"plan":"scan orders, then filter","rows":2,"truncated":false,"scanned":3,"elapsed_us":198}}
```

`honk shell my.honk` is the place to try more of [HonkQuery](honkquery.md). It also
[makes collections and changes records](commands.md#use-the-shell).

## Take a mistake back

A new database keeps its history for 90 days. This shows each change with its number:

```bash
honk history my.honk
```

Here, change 3 is the import of the orders. This takes it back:

```bash
honk undo my.honk 3
```

An undo is a change too, so `honk undo my.honk 4` brings the orders back. The history is not a backup:
[make one](backup.md).

## Connect an agent

For Claude Code, with the complete path of your file:

```bash
claude mcp add shop -- honk mcp /home/me/my.honk
```

The agent can read the complete database, and what it reads goes to the service that runs its model. So do not connect
it to data that must stay on your computer. It can change data only after you add `--allow-writes` before the path. For
other agents, use the command `honk mcp` with the path as a local MCP server. [The MCP server](mcp.md) has the tools,
the rights and the limits.

## Go on

- [Share the database](server.md) with other people and programs, and [install it in a cloud](deploy.md).
- Open a database in a cloud: [log in via your cloud provider](server.md#log-in-via-cloud-provider), or use SSH. The app, the browser and the command share
  [the saved connections](server.md#save-a-connection).
- Use it from your own program: [honkdb.com/sdk](https://honkdb.com/sdk) has the packages for Python, JavaScript and TypeScript, Go, Java and Rust.
- [Parallel use and crashes](parallel-use.md): several people at the same time, and when a write is safe.
- [Back it up](backup.md).
- [Encrypt it](encryption.md), which is experimental.
- [The limits](limits.md).
