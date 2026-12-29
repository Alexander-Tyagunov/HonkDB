# HonkDB

A small embedded database in Rust for people, small businesses and agents.
Read and obey [CONVENTIONS.md](CONVENTIONS.md) before you change code.

## Map

- `crates/honk-store`: pages, B+tree, commits, snapshots. Uses only `std`.
- `crates/honk-core`: collections, records, links, indexes, HonkQuery.
- `crates/honk-meaning`: the small language model that turns a text into numbers, without dependencies.
- `crates/honk-content`: the content of a website: types, blocks, versions and the pages. The rules are in `docs/website.md`.
- `crates/honk-import`: CSV and JSON import, and the demo data.
- `crates/honk-docs`: the documents inside the two programs, with their addresses, a search and citations.
- `crates/honk-limit`: a memory limit for one process, for Windows. The only crate with `unsafe`.
- `crates/honk-app`: the desktop app (egui).
- `crates/honk-cli`: the `honk` command and the MCP server.
- `fuzz`: fuzz targets for files, queries, imports, notes and pictures. `SECURITY.md`: the threat model.
- `docs/format.md`: the file format. `docs/honkquery.md`: HonkQuery, the query language.
- `docs/writing-guide.md`: the rules for documents, web pages and examples.
- `scripts/docs.py`: makes the documents for agents from `docs/`, see `docs/agent-docs.md`.

## Commands

- Check: `cargo clippy --workspace --all-targets -- -D warnings`
- Test: `cargo test --workspace`
- Dependencies: `cargo deny check`
- Run: `cargo run --release -p honk-app`
- New screenshots: `cargo test -p honk-app take_screenshots -- --ignored`

## Do not

- Do not add a dependency to `honk-store`.
- Do not change the commit order or the page reuse rule without a crash test.
- Do not push, publish or change the file format version without approval from the owner.
- Do not make a change that cannot open the files of 0.4.0 or a later release with all their data, see
  [CONVENTIONS.md](CONVENTIONS.md#files-of-released-versions).
