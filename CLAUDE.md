# LobsterDB

A small embedded database in Rust for people, small businesses and agents.
Read and obey [CONVENTIONS.md](CONVENTIONS.md) before you change code.

## Map

- `crates/lobster-store`: pages, B+tree, commits, snapshots. Uses only `std`.
- `crates/lobster-core`: collections, records, links, indexes, LobsterQuery.
- `crates/lobster-cli`: the `lobster` command and the MCP server.
- `docs/format.md`: the file format. `docs/lobsterquery.md`: the query language.

## Commands

- Check: `cargo clippy --workspace --all-targets -- -D warnings`
- Test: `cargo test --workspace`
- Run: `cargo run --release -p lobster-cli -- demo demo.lobster`

## Do not

- Do not add a dependency to `lobster-store`.
- Do not change the commit order or the page reuse rule without a crash test.
- Do not push, publish or change the file format version without approval from the owner.
