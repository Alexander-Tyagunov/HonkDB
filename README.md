<p align="center">
  <a href="https://honkdb.com"><img src="assets/banner.webp" width="880" alt="The HonkDB goose runs over a field of dots. Beside it: a database in one file, for people, small businesses and agents"></a>
</p>

# HonkDB

<p align="center">
  <a href="https://honkdb.com"><b>Website</b></a> ·
  <a href="https://honkdb.com/download"><b>Download</b></a> ·
  <a href="https://honkdb.com/docs/start"><b>Start</b></a> ·
  <a href="https://honkdb.com/docs"><b>Documents</b></a> ·
  <a href="https://honkdb.com/sdk"><b>SDKs</b></a> ·
  <a href="https://honkdb.com/docs/mcp"><b>Agents</b></a> ·
  <a href="https://honkdb.com/docs/security"><b>Security</b></a>
</p>

<p align="center">
  <a href="https://github.com/Alexander-Tyagunov/HonkDB/releases/latest"><img src="https://img.shields.io/github/v/release/Alexander-Tyagunov/HonkDB?label=release&color=2f8f5b" alt="The newest release"></a>
  <a href="#state-of-the-project"><img src="https://img.shields.io/badge/state-before%201.0-d98a1f" alt="State: before version 1.0"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-Apache%202.0-3f70f2" alt="Licence: Apache 2.0"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Rust-1.95%20or%20later-9c6b43" alt="Rust 1.95 or later"></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/unsafe-one%20small%20file-262b42" alt="Unsafe code is forbidden, except in the memory limit for Windows"></a>
</p>

HonkDB keeps your customers, orders and bills together in one file, and answers questions about them. You can use it
as a desktop app, from the command line, from your own program, or through an AI agent. For one computer, there is no
server to install and nothing to configure.

![The records of a shop in the desktop app, with one order open](docs/screenshots/records.png)

| You want to | Use | Read |
| --- | --- | --- |
| look at data, change it, import a spreadsheet and see charts | the desktop app | [Start](https://honkdb.com/docs/start) |
| work in a terminal or a script | the command `honk` | [Commands](https://honkdb.com/docs/commands) |
| let an agent read your data | `honk mcp` | [The MCP server](https://honkdb.com/docs/mcp) |
| share the data with programs and other computers | `honk serve` | [The server](https://honkdb.com/docs/server) |
| let people work in a browser | `honk web` | [The web app](https://honkdb.com/docs/web) |
| open a database in a cloud with one click | the desktop app or `honk web-view` | [Saved connections](https://honkdb.com/docs/server#in-the-desktop-app) |
| use it from your program | an [SDK](#sdks) | [SDKs](https://honkdb.com/sdk) |

## Try it

[honkdb.com/download](https://honkdb.com/download) has the desktop app and the command `honk`
for macOS on Apple silicon, Linux and Windows, with their checksums. For a server on your own computer, there is also a
[Docker image](#share-it).

To build HonkDB from the source code, you need [Rust](https://rustup.rs). The first build takes some minutes:

```bash
git clone https://github.com/Alexander-Tyagunov/HonkDB.git && cd HonkDB
```

Start the app, and select **Create a demo shop**:

```bash
cargo run --release -p honk-app
```

Or install the command and make the same shop, with about 100,000 records:

```bash
cargo install --locked --path crates/honk-cli
```

```bash
honk demo shop.honk
```

[Start](docs/start.md) takes about ten minutes, from two small tables to a connected agent.

## Ask a question

A query reads from left to right. Each `|` gives the rows to the next step. The dot in `customer.country` goes from an
order to its customer, so you write no join:

```text
orders | where status = "paid" | group customer.country | agg revenue = sum(total) | sort -revenue | take 3
```

| customer.country | revenue |
| --- | ---: |
| US | 474289.73 |
| UK | 308034.44 |
| DE | 296076.36 |

This is the answer from the demo shop. HonkDB took the paid orders from an index and read 7,825 of the 31,500 orders.
The app shows the number of rows after each step, and a click on a step shows its rows.

![A query and its steps in the desktop app](docs/screenshots/query.png)

The language is HonkQuery. [Learn HonkQuery](https://honkdb.com/docs/query-guide) starts with the first query, and
[the reference](https://honkdb.com/docs/query-reference) has each step, operator and function.

## Import and see charts

Drop an Excel, CSV or JSON file on the window. HonkDB finds the tabs, the names and the types, and suggests which tab
goes to which collection. It cleans dates, money and names on the way, and keeps the steps as a recipe for the next
file. All of the file is saved, or nothing. See [Import and export](https://honkdb.com/docs/import).

![The import of a workbook with three tabs](docs/screenshots/import.png)

**Charts** draws the charts of a collection without any setup, flat or as blocks in 3D:

| Flat | Blocks |
| --- | --- |
| ![Charts of the orders](docs/screenshots/charts.png) | ![The same chart as blocks in 3D](docs/screenshots/blocks.png) |

## Connect an agent

For Claude Code, with the complete path of your file:

```bash
claude mcp add shop -- honk mcp /path/to/shop.honk
```

The agent can only read until you add `--allow-writes`. A wrong name in a query comes back with a hint that the agent
can use:

```json
{"error":{"code":"unknown_name","message":"unknown field 'statsu'","hint":"did you mean 'status'?","start":15,"end":21}}
```

**What the agent reads goes to the service that runs its model.** [The MCP server](https://honkdb.com/docs/mcp) has the
tools, the rights and the limits.

**Memory.** A person or an agent saves a rule beside the records that it explains, and the next agent finds it. The form
of this part can still change:

```bash
honk memory remember shop.honk 'refund rule' 'We refund an order for 14 days after the delivery.' --about orders --also 'money back, return' --pinned
```

```bash
honk memory recall shop.honk 'can a customer get the money back?'
```

[Memory](https://honkdb.com/docs/memory) explains the notes, and [the mathematics of a recall](docs/memory-search.md)
says what is proven about the search and what we only measured.

## Share it

`honk serve shop.honk` gives one file to many programs and agents over HTTP and MCP. It listens only on
`127.0.0.1:7600` until you choose another address, which needs TLS.

- **People** sign in with one password for all their databases, and **apps** get a token. A role can limit each of them
  to some collections or records. See [People and apps](https://honkdb.com/docs/users).
- **Live views** show charts that update themselves to people without an account, at a port of their own. See
  [Live views](https://honkdb.com/docs/live-views).
- **Website content** keeps the pages, pictures and versions of a website, and writes the site to a folder. Its
  operations can still change, but later versions keep the saved content. See
  [Website content](https://honkdb.com/docs/website).
- **With Docker**, one container serves a database while you develop on your computer. The image is on
  [Docker Hub](https://hub.docker.com/r/alextyagunov/honkdb), and the same image is on GitHub as
  [`ghcr.io/alexander-tyagunov/honkdb`](https://ghcr.io/alexander-tyagunov/honkdb). There is no default password, and
  the guide shows how to make a token. For real use, install the Linux package as a service. See
  [Docker for local development](https://honkdb.com/docs/docker).

  ```bash
  docker run -d --name honk -p 127.0.0.1:7600:7600 -v honk:/data alextyagunov/honkdb
  ```

- **In a cloud**, there are guides for [Google Cloud](https://honkdb.com/docs/deploy-gcp),
  [AWS](https://honkdb.com/docs/deploy-aws) and [Azure](https://honkdb.com/docs/deploy-azure).
  [The table below](#state-of-the-project) says what ran where.

## SDKs

Each SDK is a client for `honk serve`. It sends a value apart from the text of the query, and checks the certificate of
the server.

| Language | Install | Needs | Links |
| --- | --- | --- | --- |
| Python | `pip install honkdb` | Python 3.11 or later | [PyPI](https://pypi.org/project/honkdb/), [code](https://github.com/Alexander-Tyagunov/honkdb-python), [page](https://honkdb.com/sdk/python) |
| JavaScript and TypeScript | `npm install honkdb` | Node.js 22.24, 24.24 or 26.15.1, or a later patch of these. Not for a browser | [npm](https://www.npmjs.com/package/honkdb), [code](https://github.com/Alexander-Tyagunov/honkdb-js), [page](https://honkdb.com/sdk/javascript) |
| Go | `go get github.com/Alexander-Tyagunov/honkdb-go` | Go 1.26.12 or a later 1.26, or 1.27.5 or later | [pkg.go.dev](https://pkg.go.dev/github.com/Alexander-Tyagunov/honkdb-go), [code](https://github.com/Alexander-Tyagunov/honkdb-go), [page](https://honkdb.com/sdk/go) |
| Java | `com.honkdb:honkdb:0.1.0` for Maven and Gradle | Java 17 or later | [Maven Central](https://central.sonatype.com/artifact/com.honkdb/honkdb), [code](https://github.com/Alexander-Tyagunov/honkdb-java), [page](https://honkdb.com/sdk/java) |
| Rust | `cargo add honkdb` | Rust 1.85 or later, and a C compiler | [crates.io](https://crates.io/crates/honkdb), [code](https://github.com/Alexander-Tyagunov/honkdb-rust), [page](https://honkdb.com/sdk/rust) |

For another language, use [the HTTP API](https://honkdb.com/docs/api). Its description for programs is
[openapi.yaml](docs/api/openapi.yaml).

## Keep your data safe

| Task | Command |
| --- | --- |
| Copy the database and check all of the copy | `honk backup shop.honk copy.honk` |
| Go back to a copy, after a check of it | `honk restore copy.honk shop.honk --replace` |
| Look for damage in the complete file | `honk check shop.honk` |
| See who changed what | `honk history shop.honk` |
| Take change 12 back | `honk undo shop.honk 12` |

One program at a time can open a file, so close the app before you use a command. The history is not a backup:
[Back up and restore](https://honkdb.com/docs/backup) has the steps.

## How it works

```mermaid
flowchart LR
    app["Desktop app"] --> core
    cli["honk"] --> core
    mcp["honk mcp"] --> core
    sdk["SDKs, agents, web app"] --> serve["honk serve"] --> core
    core["Collections, links, indexes, HonkQuery"] --> store["B+tree, commits, snapshots"] --> file[("shop.honk")]
```

- **A commit.** The writer never changes a page that a reader can reach. It writes new pages, syncs, writes one of two
  meta pages, and syncs again. After a crash, the file has the last complete commit or the one before it.
- **The test of this.** A simulation cuts the power at each step, with lost, torn and reordered writes, and opens the
  file again.
- **Readers** work on one snapshot and do not wait for the writer. There is one writer at a time.
- **The storage** uses only the standard library of Rust. The crates of this repository forbid `unsafe` code. The one exception is a small file that limits memory on Windows.

[File format](docs/format.md) has each byte of the file, and
[Parallel use and crashes](https://honkdb.com/docs/parallel-use) says when a write is safe.

### Speed

| Task | Time | Conditions |
| --- | ---: | --- |
| Read a record by its id | 0.3 µs | in the process, demo shop, Mac with Apple silicon |
| Add up 31,500 orders | 2 ms | the same |
| Read a record by its id through the server | 0.14&nbsp;ms | median, same machine, in a Linux container |
| Open a file of 10 GB | 0.6 ms | with 1 GB of memory, in a container, the file was in use just before |

These are measurements on one computer, and not a guarantee for yours. `scripts/check-all.sh speed` repeats the first
two, `scripts/check-all.sh large` the last one, and `crates/honk-cli/tests/load.rs` the third one.
[Release-ready](docs/release-ready.md#6-speed) has all numbers with their limits.

## State of the project

HonkDB is before version 1.0, so the API, the commands and the file format can still change. [Changes](CHANGELOG.md)
says what to do then. Try it with a copy of your data first.

| Part | State |
| --- | --- |
| macOS on Apple silicon | the automatic tests of 0.4.0 passed on a real Mac, those of the web app in Chrome |
| Linux on x86-64 | the automatic tests of 0.4.0 passed in a cloud, in containers and a virtual machine |
| Linux on ARM | the programs of 0.3.0 work in containers with Ubuntu 22.04 and Debian 12 |
| Windows | the installer and the app of 0.4.1 run on a real Windows computer, but most of their tests ran in Wine. The command of 0.4.0 passed its 1,115 tests on a real one |
| Google Cloud | 0.2.0 and the update to 0.3.0 tried in December 2026, with sample data on one ARM machine with Debian 12. The server was open only through SSH |
| AWS and Azure | the commands of the guides were compared with the official documents. Start with sample data |
| Encryption of the file | **experimental**. Also use the encryption of the disk, and do not trust this alone with data that must stay secret |
| Files of earlier versions | each version from 0.4.0 on opens the files of 0.4.0 and later, with all their data. Tests check this with files that the released programs wrote |
| Memory and website content | their commands and requests are drafts and can change. The saved data stays readable, as above |
| Replication and automatic failover | not there. One machine holds the data, so keep [backups](https://honkdb.com/docs/backup) on another one |

[Release-ready](docs/release-ready.md) lists each requirement with its proof and its state.
[Limits](https://honkdb.com/docs/limits) has the largest file, record and query, each with its test.

## Security

Write to security@honkdb.com, and do not open a public issue. [SECURITY.md](SECURITY.md) says what HonkDB protects,
against what, and what stays your task.

## Work on HonkDB

| Folder | What is in it |
| --- | --- |
| [`crates/honk-store`](crates/honk-store) | pages, B+tree, commits and snapshots |
| [`crates/honk-core`](crates/honk-core) | collections, records, links, indexes, HonkQuery and the memory |
| [`crates/honk-import`](crates/honk-import) | the import of Excel, CSV and JSON, and the demo shop |
| [`crates/honk-app`](crates/honk-app) | the desktop app |
| [`crates/honk-cli`](crates/honk-cli) | the command `honk`, the server, the web app and the MCP server |
| [`docs`](docs/README.md) | all documents. An agent reads them through [llms.txt](https://honkdb.com/llms.txt) |
| [`fuzz`](fuzz) | fuzz targets for files, queries, imports, notes, patterns and pictures |

[CONVENTIONS.md](CONVENTIONS.md) has the rules for the code. The tests run on your own computer or on a machine in a cloud, and nothing
runs them on GitHub. This runs the format, the linter and all tests:

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

## Licence

[Apache 2.0](LICENSE). The desktop app also has a [user agreement](AGREEMENT.txt): you use HonkDB at your own risk. The installer for Windows and the first start of the
app show it.
