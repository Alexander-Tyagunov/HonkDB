# LobsterDB

A small embedded database in Rust for people, small businesses and agents.
Read and obey [CONVENTIONS.md](CONVENTIONS.md) before you change code.

## Map

- `crates/lobster-store`: pages, B+tree, commits, snapshots. Uses only `std`.
- `crates/lobster-core`: collections, records, links, indexes, LobsterQuery.
- `crates/lobster-meaning`: the small language model that turns a text into numbers, without dependencies.
- `crates/lobster-import`: CSV and JSON import, and the demo data.
- `crates/lobster-docs`: the documents inside the two programs, with their addresses, a search and citations.
- `crates/lobster-app`: the desktop app (egui).
- `crates/lobster-cli`: the `lobster` command and the MCP server.
- `fuzz`: fuzz targets for files, queries, imports, notes and pictures. `SECURITY.md`: the threat model.
- `docs/format.md`: the file format. `docs/lobsterquery.md`: LobsterQuery, the query language.
- `docs/writing-guide.md`: the rules for documents, web pages and examples.
- `scripts/docs.py`: makes the documents for agents from `docs/`, see `docs/agent-docs.md`.

## Commands

- Check: `cargo clippy --workspace --all-targets -- -D warnings`
- Test: `cargo test --workspace`
- Dependencies: `cargo deny check`
- Run: `cargo run --release -p lobster-app`
- New screenshots: `cargo test -p lobster-app take_screenshots -- --ignored`

## Do not

- Do not add a dependency to `lobster-store`.
- Do not change the commit order or the page reuse rule without a crash test.
- Do not push, publish or change the file format version without approval from the owner.
