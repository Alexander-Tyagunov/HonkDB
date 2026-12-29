# Documents

HonkDB is a small database in one file, for people, small businesses and agents. The command `honk` and the
desktop app use the file directly, and `honk serve` gives it to other programs over HTTP and MCP.

An agent reads the same pages through [llms.txt](llms.txt).

## Start

- [Start](start.md): install, import two tables, ask the first questions and connect an agent.
- [Install](install.md): the app and the command on a Mac, Windows and Linux, and the server as a service on Ubuntu and Debian.
- [Docker for local development](docker.md): start the server on your own computer with one command, and connect your program.
- [First steps in the web app](web-start.md): look at records, change them, import a file and ask a question in the browser.

## Use

- [Tasks](tasks.md): make a report, change many records, look back, undo, and move to another computer.
- [Learn HonkQuery](query-guide.md): from the first query to sums over linked records, with the result of each query.
- [Mistakes in queries](query-mistakes.md): the errors with their corrections, and queries that give a wrong answer without an error.
- [HonkQuery](honkquery.md): the query language with its rules, triggers and scheduled actions.
- [HonkQuery reference](query-reference.md): each stage, operator, function, type, error and limit of HonkQuery.
- [Fields and rules](fields.md): required, unique and default values, choices, numbers, checks and computed fields.
- [Memory](memory.md): notes that people and agents keep for the next one, who can read them, and how a recall finds them.
- [The mathematics of a recall](memory-search.md): how it finds the best notes, what is proven, and what we only measured.
- [Give an app and its agents a memory](memory-guide.md): the steps from an empty memory to an app that remembers what each user wants.
- [Website content](website.md): the pages, blocks, pictures and versions of a website, and a command that writes the site to a folder.
- [Commands](commands.md): each command of `honk` with its options and exit codes.
- [Import and export](import.md): Excel, CSV and JSON files, and the steps that clean them.
- [Configuration](configuration.md): the settings in the database, the options of the server and the files beside it.
- [Parallel use and crashes](parallel-use.md): what readers and writers see at the same time, and when a write is safe.
- [Limits](limits.md): the largest file, record, query and import, each with its test.

## Serve

- [The server](server.md): requests, tokens, roles, files, history and limits of `honk serve`, and saved connections to a server.
- [People and apps](users.md): the first admin, one password for all databases, rights for all or some collections, and how to remove somebody.
- [The web app](web.md): start `honk web`, add people, and look at and change records in a browser on the same computer.
- [Live views](live-views.md): show charts that update themselves to other people, at a port that has no way to the data.
- [Live frames](frames.md): show a plot with its newest numbers in a website on the same computer.
- [The MCP server](mcp.md): connect an agent, the tools, the rights and the limits for agents.
- [Install in a cloud](deploy.md): the steps that are the same for AWS, Google Cloud and Azure.
- [AWS](deploy-aws.md): the machine, disk, firewall and bucket on AWS.
- [Google Cloud](deploy-gcp.md): the machine, disk, firewall and bucket on Google Cloud.
- [Azure](deploy-azure.md): the machine, disk, firewall and storage on Azure.

## Keep data safe

- [Back up and restore](backup.md): make a copy, check it, and use it again.
- [After a purge or a deleted history](after-purge.md): write the file again, make and check a new backup, and delete the older copies.
- [Erase a record from a damaged file](erase.md): save the newer data, purge the record in a new database, and delete the old files last.
- [Problems](problems.md): the messages of the program, their reasons and what to do.
- [Encryption](encryption.md): encrypt the file, which is experimental, and what this does not protect.
- [Security](../SECURITY.md): what the program protects, against what, and what stays your task.
- [Releases](releases.md): check a download.

## For contributors

- [Writing guide](writing-guide.md): the rules for documents, web pages and examples.
- [Documents for agents](agent-docs.md): the format of `llms.txt` and `agent/docs.json`.
- [API contract](api/README.md): what `honk serve` must do, for the authors of SDKs. The server does not do all of it yet.
- [Pages for the SDKs](sdk/README.md): what the documents of each SDK must cover.
- [Go](sdk/go.md): what the client for Go does, its Go versions, and how to keep the token safe.
- [Java](sdk/java.md): what the client for Java does, its Java versions, and how to keep the token safe.
- [Python](sdk/python.md): what the client for Python does, its Python versions, and how to keep the token safe.
- [JavaScript and TypeScript](sdk/javascript.md): what the client for Node.js does, its Node.js versions, and how to keep the token safe.
- [Rust](sdk/rust.md): what the client for Rust does, its Rust versions, and how to keep the token safe.
- [File format](format.md): each byte of the file.
- [Release-ready](release-ready.md): the definition of a release, with proofs.
- [Business features](business-features.md): the plan of the features, with sources. Some do not exist yet.
- [Design of the app](design.md): colors, type and charts.
- [Security design of the web app](web-design.md): the published design behind each part of `honk web`, for a review.
- [A version for the browser](web-version.md): a test build and its result.
- [Review of the server](reviews/server.md): what an independent reader found.
- [Review of the roles](reviews/roles.md): what an independent reader found.
- [Review of the encryption](reviews/encryption.md): what an independent reader found.
