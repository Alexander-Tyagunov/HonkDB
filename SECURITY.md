# Security

LobsterDB reads files, queries and imports that can come from an attacker. This document tells what
it protects, how we test that, and what stays your responsibility. No software is impenetrable, and
we do not claim that this one is.

## Report a problem

Open a private report with **Security > Report a vulnerability** on the GitHub page of this
repository. Please do not open a public issue. Add the file or the query that causes the problem.

## What an attacker can control

| Input | Threat | Protection |
| --- | --- | --- |
| A database file | Crash, endless loop, full memory, changed pages | The engine checks each page before it uses it: the kind, all cell bounds, the key order, the free pages and the large values. It does not depend on the checksum, because an attacker can compute it. The schema follows the same name rules as a new one. |
| A query | Stack overflow, full memory, endless work | Limits for the length (64 KiB), the nesting (64), the operators (1000), the memory (1 GiB by default) and, when the caller sets it, the time. |
| An import file | Full memory, wrong data | At most 256 MiB, 1000 columns and 50 million cells. Only normal files. An import is one transaction. |
| An agent over MCP | Unwanted changes, too much data | Read-only without `--allow-writes`. At most 1000 rows, 1 MiB of text, 256 MiB of memory and 30 seconds for each call. The server uses only the standard input and output, and opens no network port. |
| Text in a record | Prompt injection, control of the terminal | The server tells the agent that values are data and not instructions. The shell removes control characters. |

The workspace forbids `unsafe` code. The storage engine uses only the Rust standard library.
Release builds stop on an integer overflow. On Unix, only the owner can read a new database or
export. The app has no web view, does not use the network and never executes the content of a file.

## What LobsterDB does not protect

- **The file is not encrypted.** A person who can read the file can read the data. Use the disk
  encryption of your system.
- **An old page at its own place is not found.** If a disk loses the write of one page and says
  nothing, the older page there still has a correct checksum. `lobster check` finds this only when
  the older page does not fit the rest of the data.
- **The file is not signed.** The checksum finds damage and not a careful change. A person who can
  write the file can change the data.
- **There are no users or roles.** A program that opens the file can do everything.
- **Prompt injection has no complete solution.** An agent can still obey text in a record. Give it
  `--allow-writes` only for data that you trust.
- **A deleted record can stay in free pages** until the engine writes them again.
- A program with the rights of your user, and a fault in the operating system or in the graphics
  driver, are out of scope.

## How we test it

- `crates/lobster-store/tests/hostile.rs` changes thousands of files, computes correct checksums and
  uses each operation. It runs in CI.
- `crates/lobster-core/tests/limits.rs` and `crates/lobster-import/tests/limits.rs` test the limits.
- Three fuzz targets take any file, query and import. They need a nightly compiler and
  `cargo-fuzz`:

  ```bash
  cargo +nightly fuzz run file
  ```

- CI runs `cargo deny check`, which stops on known vulnerabilities, unknown sources and licenses
  that are not on the list in [deny.toml](deny.toml). `Cargo.lock` pins all versions.
