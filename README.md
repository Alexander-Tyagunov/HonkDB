# LobsterDB

<img src="assets/mascot/night-rider.svg" width="180" alt="The LobsterDB lobster, with a hat and a scarf">

A small, fast database for people, small businesses and agents. One file holds your data. You need
no server and no configuration.

![The records of a shop](docs/screenshots/records.png)

## Try it

[Start](docs/start.md) takes ten minutes, from a spreadsheet to an agent.

You need [Rust](https://rustup.rs). Start the app, and select **Create a demo shop**:

```bash
cargo run --release -p lobster-app
```

Or use the command line:

```bash
cargo run --release -p lobster-cli -- demo demo.lobster
```

```bash
cargo run --release -p lobster-cli -- query demo.lobster 'orders | where total > 100 | sort -total | take 10'
```

## Ask a query

A query reads from left to right. Each `|` sends the rows to the next stage, and a link needs no
join:

```text
orders | where status = "paid" | group customer.country | agg revenue = sum(total) | sort -revenue
```

The app shows the number of rows after each stage. Click a stage to see its rows.

![A query and its stages](docs/screenshots/query.png)

The language is LobsterQuery. All of it is in [docs/lobsterquery.md](docs/lobsterquery.md).

## Import and analyze

Drop an Excel, CSV or JSON file on the window. LobsterDB finds the tabs, the names and the types, and suggests
which tab goes to which collection. It cleans dates, money and names on the way, and keeps the steps as a
recipe for the next file. See [docs/import.md](docs/import.md).

**Export** writes a collection or the result of a query to Excel, CSV or JSON, with the same steps.

![The import of a workbook with three tabs](docs/screenshots/import.png)

**Charts** draws the charts of a collection without any setup. The same page can show the first chart
as blocks in 3D, and each record as a point. `Cmd+K` (`Ctrl+K`) goes to any place.

![Charts of the orders](docs/screenshots/charts.png)

![The same chart as blocks in 3D](docs/screenshots/blocks.png)

## Connect an agent

`lobster mcp <file>` serves a database over MCP on the standard input and output. It is read-only
until you add `--allow-writes`. See [docs/mcp.md](docs/mcp.md) for the tools, rights and limits.

## Use it from other programs

`lobster serve shop.lobster` gives the database to many programs and agents over HTTP and MCP, with
tokens, roles and TLS. See [docs/server.md](docs/server.md).

`lobster web` lets people use the database in Google Chrome on the same computer. They sign in, look at records and
change them, ask queries, see charts flat and in 3D, add and preview files, import and export, make collections, and
take changes back. See [docs/web.md](docs/web.md).

`lobster frames` shows a live chart in the page of a website on the same computer. See [docs/frames.md](docs/frames.md).

`lobster charts` keeps a chart up to date as a finished web page in a folder. You copy it to your website or a cloud and decide
there who can open it, and the database stays in its private network. See [docs/charts.md](docs/charts.md).

## Keep your data safe

`lobster backup shop.lobster copy.lobster` copies the database and checks all of the copy. `lobster
restore copy.lobster shop.lobster --replace` checks the backup first, and keeps the earlier database as
`shop.lobster.before-restore`. `lobster upgrade shop.lobster` writes the file again in the newest format
and as small as possible, and keeps the earlier one as `shop.lobster.before-upgrade`. `lobster check
shop.lobster` looks for damage. `lobster zone shop.lobster Europe/Berlin` sets the time zone. `lobster
history shop.lobster` shows who changed what, and `lobster undo shop.lobster 12` takes a change back.
`lobster file put` and `lobster file get` move a PDF or a photo in and out of a record.
While the app has the file open, these commands cannot use it.

More: [back up and restore](docs/backup.md), [limits](docs/limits.md), [releases](docs/releases.md).

## Security

Read [SECURITY.md](SECURITY.md) for the protections and their limits.
