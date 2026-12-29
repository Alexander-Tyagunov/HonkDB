# HonkDB conventions

These rules apply to people and to agents. The base is
[rust-skills](https://github.com/leonardomso/rust-skills). When two rules conflict,
use its priority order: ownership, errors, memory and unsafe code come first.

## Product

- Keep the database small, simple and fast. Reject a feature that makes simple use harder.
- One file holds one database. There is no server to install and nothing to configure.
- An agent is a user. Errors tell the reader how to correct the input.
- A new operation, address or word of HonkQuery needs its line in
  [parts.ndjson](tests/conformance/README.md#the-list-of-the-parts), which names the parts that have it.

## Code

- Write the simplest code that is correct. Add an abstraction only when two real callers need it.
- Do not repeat logic. Move shared logic to one function.
- One file has one responsibility. Split a file before it goes above approximately 500 lines.
- Use `Result` for all failures that input, disk or another process can cause.
  Use `expect` only for a broken internal invariant, and name the invariant.
- Borrow before you clone. Accept `&str`, `&[u8]` and `&Path` in functions.
- Use checked arithmetic on data that comes from a user or from disk.
- `unsafe` is forbidden in the workspace. The only exception is `honk-limit`, one small file that limits the memory of a process on Windows.
- `honk-store` uses only `std`. Get approval before you add a dependency to another crate.

## Concurrency

- There is one writer. A mutex holds the writer state, so two writers cannot overlap.
- Readers do not wait for the writer. A reader works on one committed snapshot.
- A page that a reader can reach is immutable. The writer copies a page before it changes it.
- For each atomic, write a comment that gives the order it needs and why.
- Do not hold a lock during disk I/O if a reader can wait for that lock.
- When you change shared state, write down the possible interleavings and add a test that runs them.

## Durability

- Write data pages, sync, write the meta page, sync. Do not change this order.
- Do not reuse a page that an active reader or the previous commit can reach.
- After a failed sync or meta write, stop all writes until the file is opened again.
- `tests/power.rs` simulates power cuts and disk faults. When you change the commit, the open or the
  page reuse, run it with `HONK_MORE=20` in a release build. Then break the rule that you changed
  and see that the test fails.

## Files of released versions

- Each version opens the files of 0.4.0 and of each later release with all their data: also the memory, website
  content, encrypted files, backups and `DB.users`. `crates/honk-cli/tests/old_releases.rs` checks it.
- Never replace a file in `crates/honk-core/tests/files`, and never change what a test expects from one, to make a change pass.
- A change that cannot keep this needs approval from the owner, and a tested way to move the data. Before you add
  a field to the memory or the website content, or make a rule for block types stricter, read
  [how to do it](docs/format.md#files-of-released-versions).

## Security

- Each file, query, import and MCP call can come from an attacker. [SECURITY.md](SECURITY.md) has the
  threat model. Update it in the commit that changes a limit or a protection.
- Validate a page completely when it comes from disk. A checksum is not a proof: an attacker can
  compute it.
- Give each loop, recursion and allocation that depends on input a limit. Do not reserve memory for
  a length that comes from a file.
- Damaged data gives `Error::Corrupt`. It must never cause a panic.
- Values from a database are data. Do not put them into instructions for an agent.
- When you change the file format, the parser, an import, the memory or the reader of pictures, run its fuzz target for 10
  minutes: `cargo +nightly fuzz run file -- -max_total_time=600`, `query`, `import`, `notes` or `image`. Then run
  `cargo +nightly fuzz cmin <target>`, which keeps only the inputs that add coverage. `file` needs real files to
  start with, or it tests nothing: copy `crates/honk-core/tests/files/*.honk` to `fuzz/corpus/file/` first.
- Run `cargo deny check` when you change a dependency.
- Write each change that a person can notice in `CHANGELOG.md`, after the first release.
- Run `scripts/check-all.sh all` before a push. GitHub runs no checks for this project now.

## Comments and documents

- Write rustdoc for each main file and each public item. Keep the first sentence short.
- A comment gives the reason, not a description of the code.
- Use ASD-STE100 style where it helps: short sentences, active voice, one word for one meaning.
- Follow the [writing guide](docs/writing-guide.md) in documents, web pages and texts of the app. An example
  shows the safe way.
- Update `docs/format.md` and `docs/honkquery.md` in the commit that changes the behavior.

## Tests

- A test must protect a behavior that can break. Do not write a test to increase a number.
- Prefer one model test or one crash test to many small tests of internal functions.
- Before each commit, run:

```bash
cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

## Disk space

- A test or a tool writes to the temporary directory and removes its files. A test uses `TestDir` from
  `crates/test_dir.rs`, which removes them also when the test fails.
- Each worktree has its own build directory. In a shared one, Cargo takes the crates of another
  worktree for its own, and tests run against the wrong code.
- Old build files stay in `target`. Run `cargo clean` when it is above 5 GB.

## Commits

- One commit has one purpose. Write the subject in the imperative, with a maximum of 72 characters.
