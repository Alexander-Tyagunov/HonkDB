# Release-ready: the definition

A line is `done` only when its proof exists in this repository: a test, a part of
[`scripts/check-all.sh`](../scripts/check-all.sh), or a measurement
that you can run again. Status: `done`, `part` (the missing part is in the line), `open`.

There are two gates:

- **T, trial**: the owner installs HonkDB in a cloud account and tries it with real use.
- **R, release**: other people can trust it with their data. It needs all T lines too.

The scope is one machine: one process owns one file, and serves many clients. Replication and
automatic failover are not in this release. A disk that is lost takes the data since the last backup
with it. The guides must say this.

## 1. Durability and crash recovery

| # | Gate | Must | Proof | Status |
|---|---|---|---|---|
| D1 | T | A commit that returned is in the file after a power cut, if the disk obeys a flush | power-cut simulation | done |
| D2 | T | After a cut at any write, the file opens and has the last or the previous commit, complete | simulation: a cut after each step, with lost, torn and reordered writes | done |
| D3 | T | After a failed sync, no later commit reports success on the same open file. After a new start, the database continues without loss | fault injection on each sync, then a cut at each step | done |
| D4 | T | No space, a read error or a short write gives an error, and the last commit stays readable | fault injection on each call | done |
| D5 | T | On macOS, a commit uses `F_FULLFSYNC` | source of the pinned Rust version, and a check that a release build does not skip the sync | done: `scripts/check-sync.sh` counts the calls of a release program: 3 for an import, 0 for a query |
| D6 | T | A damaged page gives an error and never a wrong answer | flipped bits in each of the five page kinds | done |
| D7 | T | `honk check` reads the complete file: pages, trees, freelist, records, indexes and links. Writers continue | test with damage in each part | done |
| D8 | T | Open reports when one meta page is damaged and it uses the older commit | test | done |
| D9 | R | The file can become smaller: `honk compact` writes a compact copy | test | done |

**Why D3.** Linux file systems can mark pages as clean after a failed `fsync`, so a second `fsync` can
succeed without the data. The authors tested ext4, XFS and Btrfs, and PostgreSQL, LMDB, LevelDB,
SQLite and Redis, and found that none of the strategies was sufficient
([Rebello et al., USENIX ATC 2020](https://www.usenix.org/conference/atc20/presentation/rebello)).
A new start can also read a meta page that is only in the memory of the system. Thus the first write
after a start writes the current meta page again and syncs, before it changes any other page.

**Why D2 has reordered writes.** The operating system can write in any order between two syncs
([SQLite, Atomic Commit](https://www.sqlite.org/atomiccommit.html)).

**Why D8 only reports.** A damaged meta page is the normal result of a power cut during its write. A
server that refuses to start then would turn each such cut into an outage. The engine cannot see the
difference between this and a disk that lost a page later, so a person must know about it.

**One sync for each commit is not a must.** It is only safe when recovery can prove that all pages of
the last commit are in the file. redb does this with a tree of checksums, and warns that a
non-cryptographic checksum lets an attacker who controls the order of writes defeat it
([redb design](https://docs.rs/crate/redb/3.1.3/source/docs/design.md)). Several clients can share
one commit with two syncs, which gives most of the speed without this risk.

## 2. Backup, restore and upgrades

| # | Gate | Must | Proof | Status |
|---|---|---|---|---|
| B1 | T | `honk backup` copies one complete commit to a local file while clients write, and checks the copy | tests with writers, also through the server | done |
| B2 | T | A restore never overwrites a database without a flag, and checks the copy first | test | done |
| B3 | T | The guides give the largest loss and the time to restore, measured for 1 GB | [deploy.md](deploy.md): 0.9 GB, backup 8 s, restore 5 s on a Mac | part: not measured on a cloud disk |
| B4 | R | The file has a list of the features that it uses. A program that does not know one refuses the file and names the feature | test | done: `honk-store/tests/format.rs` |
| B5 | R | Files of each released version stay in the tests, and each new version opens them | `honk-cli/tests/old_releases.rs` with files that the program of 0.4.0 wrote, one of them encrypted. They have each required feature, also the memory, website content and users. `honk-core/tests/old_files.rs` and `old_features.rs` with older files | done for 0.4.0. Each release adds its files, see [releases.md](releases.md#make-a-release) |
| B6 | R | An upgrade of a file keeps the old file until the new one passes `check` | test | done: `honk-core/tests/old_files.rs`, and a button in the app |

The upload to object storage uses the tool of the cloud, with the identity of the machine. HonkDB
holds no cloud keys. The metric "age of the last backup" is the time of the newest checked copy.

A snapshot of the one disk that holds the file is like a power cut, so D1 and D2 make it usable. The
guides still use `honk backup`, because it is checked before you need it and can go to another
account.

## 3. Server

| # | Gate | Must | Proof | Status |
|---|---|---|---|---|
| S1 | T | `honk serve` owns the file. A second process cannot open it | `tests/server.rs` | done |
| S2 | T | 100 clients read and write at the same time for 10 minutes. No error, and `check` passes | `tests/load.rs` with `LOAD_SECONDS=600` in a container with 1 GiB: 6,390 requests for each second | done |
| S3 | T | A slow or silent client cannot stop the others: limits for time, size, rows, memory, connections and open snapshots | `serve/tests.rs`: slow and large requests, clients that do not read, connections of one address, a query that needs too much memory or time | part: slow clients can stop the pictures of others and delay small answers, see S14 |
| S4 | T | A stop signal ends the running requests, and then closes the file | `serve/tests.rs` | done |
| S5 | T | The program listens on `127.0.0.1`. Another address needs TLS, or a flag that names the danger. The container listens on all its addresses and has the same rule | `tests/server.rs`, and `check-all.sh image` for the container | done |
| S6 | T | `/healthz` and `/readyz` work without a token and give no data | `serve/tests.rs` | done |
| S7 | T | Metrics: requests, errors, times, commits, file size, free pages, free disk space, oldest snapshot, age of the last backup | `serve/tests.rs` | done |
| S8 | T | The log has one line for each request, without values, tokens or query text | `tests/server.rs` looks for values, tokens and names in the log | done |
| S9 | T | Several requests share one commit. A request that fails gets its error, and the others are saved | `tests/server.rs`: 20 clients, 10% with errors | done |
| S10 | T | The server refuses a network or FUSE file system without a flag, because locks and syncs can work differently there | `check-all.sh image` on a Mac: a folder of the Mac (virtiofs) is refused. By hand: a FUSE disk | done |
| S11 | T | A failed sync ends the server with an error code | `serve/tests.rs` | done |
| S12 | T | The memory limits come from the memory of the container. 20 heavy queries at the same time do not stop the process | `tests/load.rs` in a container with 1 GiB: 20 clients sort 63,000 rows each | done |
| S13 | R | Before the disk is full, the server refuses new data with a clear error. Reading and deleting still work | `serve/tests.rs`, and by hand on a disk of 32 MB. The limit is 128 MiB, or 5% of a small disk | done |
| S14 | T | Before other computers can connect: a least speed for a client that reads a picture, so that one that is too slow loses its place long before 4 minutes. A large answer or picture that waits for memory must not hold back the small ones of other tokens | It is not built. Now such a client can keep its picture for up to 4 minutes, and a few of them stop the pictures of others. With little memory, slow clients and a large waiting answer can delay the small answers of other tokens for up to 10 s. A large picture that waits holds back a tiny one of another token for up to 10 s. See [SECURITY.md](../SECURITY.md) | open |

## 4. Security

| # | Gate | Must | Proof | Status |
|---|---|---|---|---|
| X1 | T | Each request needs a token. A token has a role: read, write, admin or one of the database. It can expire and be removed | `token.rs` and `serve/tests.rs` | done |
| X2 | T | A token has 256 random bits. The file has only its SHA-256, and the server finds it by this hash | `token.rs` and `serve/tests.rs` | done |
| X3 | T | TLS 1.2 and 1.3 with `rustls`, and no other version | the features of `rustls` in `Cargo.toml`, and `serve/tests.rs` | done |
| X4 | T | An admin who lost the token makes a new one on the machine, while the server is stopped | `token.rs` and `serve/tests.rs` | done |
| X5 | R | Encryption at rest: a decision, a reviewed design, and then the code or a clear "not in this release" | [encryption.md](encryption.md), the vectors of RFC 8452 and RFC 9106, power cuts and changed bytes in `crypt/tests.rs` | part: the code is there and says "experimental". Another AI agent [looked for mistakes](reviews/encryption.md), but no person who knows cryptography has reviewed it |
| X6 | T | No known vulnerability in a dependency. Each exception has a reason and an end date | `cargo deny` in `check-all.sh code`, which a person runs before each push | part: 4 libraries have no maintainer. Each has an end date in `deny.toml` |
| X7 | T | No `unsafe` code in our crates, except in `honk-limit`, the memory limit on Windows | `forbid(unsafe_code)`, and the proof and the tests of `honk-limit` | done |
| X8 | R | Fuzzing of files, queries, imports and requests: 10 minutes before a release (`FUZZ_SECONDS=600 scripts/check-all.sh fuzz`), and one run until 30 minutes give no new coverage | December 2026, up to 3 hours for each target without a fault in the database: 52 million queries, 2.2 million files, 1.8 million imports, 0.5 million lists of changes. The new targets: 600,000 Excel files and 480,000 recipes without a finding, after the correction of one fault in each | part: 30 minutes without new coverage for the ids and for encrypted files. The others still found a little |
| X9 | T | An independent review of the network protocol, the tokens and each cryptographic design | [review of the server](reviews/server.md), by an AI agent that did not write the code | part: no person from outside |
| X10 | R | Releases have checksums, a signature, a list of components (SBOM) and a build record | `scripts/release.sh`, tried with a trial key: a changed file, changed checksums and another key all fail. Two builds gave the same programs for Linux and the Mac. On a Mac, the folder must be the same too. See [releases.md](releases.md) | part: the owner must make the real key |

No database is impossible to break. `SECURITY.md` says what we defend against, and what we do not.

**Until X5 is done**, the guides use the disk encryption of the cloud and an encrypted bucket, and the
encryption of the file is an extra step. It does not find an old page at its own place: that needs a tag
of each page in its parent.

## 5. Data features that change stored types

Gate R. The details, examples and sources are in [business-features.md](business-features.md). Each
line needs an entry in `format.md`, a round-trip test, a test of the order in an index, and a fuzz
seed.

| # | Feature | Status |
|---|---|---|
| F1 | The feature list of the file (B4) | done |
| F2 | Choices | done |
| F3 | Required, unique and checks | done |
| F4 | Defaults and computed fields | done |
| F5 | Automatic numbers without gaps | done |
| F6 | Zone of the database, date functions, `appointment` | done |
| F7 | Money | one currency for a field done; a currency for each value open |
| F8 | Files | done |
| F9 | Trash, history, undo and dry run | done |
| F10 | Triggers, schedules, webhooks, roles and row rules | triggers, schedules, roles and row rules done, webhooks open |

## 6. Speed

| # | Gate | Must | Now | Status |
|---|---|---|---|---|
| P1 | R | Read by id, in the process: under 1 µs | about 0.3 µs | done: `check-all.sh speed` |
| P2 | R | Query by id: under 10 µs | 2.5 to 4 µs | done: `check-all.sh speed` |
| P3 | R | Scan and sum of 31,500 records: under 5 ms | 2 ms | done: `check-all.sh speed` |
| P4 | T | Read by id through the server on the same machine: median under 0.2 ms, 99% under 1 ms | median 0.14 ms, 99% 0.2 to 0.3 ms (`tests/load.rs`, Linux container) | done |
| P5 | T | 100 clients that write: over 2,000 saved requests for each second and 99% under 50 ms, on a disk with a sync of 2 ms or less | 5,093 for each second, 99% 33 ms, on a Mac with a full flush for each sync (`tests/load.rs`) | done |
| P6 | R | Open a file of 10 GB: under 100 ms | 0.6 ms, with 1 GB of memory. The file was in use just before | done: `check-all.sh large` |
| P7 | R | A database of 10 GB on a machine with 1 GB of memory works without an error | 2.6 million records: made in 47 s, read by id in 0.25 ms, a sort of all numbers in 35 s, a full check in 139 s. A query that needs more memory gives an error | done: `check-all.sh large`. The server was not in this test |
| P8 | | The app shows a frame in 16.7 ms or less | 6 to 9 ms, with a copy that a window does not need | done |

P1 to P3 come from an Apple silicon Mac with the demo shop. They are a check only on this one computer.

A commit has two syncs. With a sync of 2 ms, one machine makes at most 250 commits for each second, so
P5 needs S9.

## 7. Install and operate

| # | Gate | Must | Proof | Status |
|---|---|---|---|---|
| I1 | T | Container: no root user, small base, read-only root, for x86-64 and ARM | `check-all.sh image` builds and starts it on ARM. Ran in emulation for x86-64 | done |
| I2 | T | Guide for AWS, each step with a link to the official page | [guide](deploy-aws.md), and [the common part](deploy.md) | part: no cloud account was used |
| I3 | T | Guide for Google Cloud, same rules | [guide](deploy-gcp.md), and [the common part](deploy.md) | part: trials with the package on 2026-12-26 and 2026-12-27, the second one with a separate data disk. A script did the steps, and no person followed the guide |
| I4 | T | Guide for Azure, same rules | [guide](deploy-azure.md), and [the common part](deploy.md) | part: no cloud account was used |
| I5 | T | Each guide has: disk and file system, growth of the disk, firewall, TLS, token, backup to object storage, a restore with its time, upgrade, removal, cost | two checks against the official pages | part: a person must follow each guide |
| I6 | T | Each guide says which steps ran and which were only compared with the documents | tables in the guides | done |
| I7 | R | A person who does not know the project installs from the guide without help | owner's trial | open |

The disk decides the service:

- **AWS**: EC2 with an EBS volume. An ECS task cannot attach an existing EBS volume, and a volume that
  a service makes goes away with its task
  ([AWS](https://docs.aws.amazon.com/AmazonECS/latest/developerguide/ebs-volumes.html)).
- **Google Cloud**: Compute Engine with a Persistent Disk. Cloud Run has no lasting local disk.
- **Azure**: a virtual machine with a managed disk. The container services have only network disks.

The guides have the sources.

## 8. Documents and quality

| # | Gate | Must | Status |
|---|---|---|---|
| Q1 | T | All checks pass on Linux, macOS and Windows | part: local only, see below. On Windows, 1,115 tests passed at `abedeb89` |
| Q2 | R | Guides: start, HonkQuery, file format, server, backup, security, limits | done: [start](start.md), [HonkQuery](honkquery.md), [format](format.md), [server](server.md), [backup](backup.md), [security](../SECURITY.md), [limits](limits.md) |
| Q3 | R | Each limit has a number and a test (record size, key size, fields, collections, file size, readers) | done: [limits.md](limits.md) names the test of each one |
| Q4 | R | Examples in the documents run in a test | done: queries, triggers, schedules, the options of each `honk` command and the requests to the server |
| Q5 | R | Version numbers follow semantic versioning, and a change log exists | done: [CHANGELOG.md](../CHANGELOG.md) |

### Where the checks ran

GitHub runs no checks for this project now. `scripts/check-all.sh all` runs them on one Mac, and a person must
start it before each push.

| System | Clippy | All tests | Notes |
|---|---|---|---|
| macOS, ARM | yes | yes | Real hardware and a real disk. Also fuzzing, speed and power cuts |
| Linux, ARM | yes | yes | In Docker on the Mac |
| Linux, x86-64 | yes | yes | In Docker on the Mac, in emulation |
| Windows, x86-64 | yes, for `windows-gnu` | yes, on GitHub | **1,115 tests passed on December 28, 2026, at `abedeb89`, without the desktop app.** Before, 10 failed at `a4d7af9f`. The tests of 0.4.1 ran in Wine on Linux. On a real Windows computer, the installer and the desktop app were only tried by hand. File locks, syncs, the replacement of an open file and the rights of files can behave in another way |

## Order of the work

1. The engine: D1 to D8.
2. The feature list of the file and the design of X5, because both change the format. Then F2 to F8.
3. Server, shared commits, tokens, TLS, limits, backup.
4. Container and guides. **Here the trial can start.**
5. F9 and F10, encryption when X5 says so.
6. Long fuzzing, speed on a real disk, reviews and signed releases.

## Review record

An independent critic read the first version, the engine and the tests in December 2026.

| Point of the critic | Result |
|---|---|
| The crash test only kills a process, so D2 was not `part` but `open` | Correct. The simulation now exists |
| Open uses an older commit without a word | D8. We report it and do not refuse to start; the reason is above |
| "Read the state from the disk again" is not safe after a failed sync | Correct, and the simulation found the same fault. The first write now repeats the meta page. We do not demand a restart of the machine, because this makes the page dirty again; S11 ends the server |
| Shared commits need a way to drop one bad request | S9 |
| No `honk check` command, and `check` blocks writers | D7 |
| Only one page kind has a test with flipped bits | D6 is `part` |
| Network file systems | S10 |
| The container rule contradicted the address rule | S5 |
| Wrong reason for not using disk snapshots | Section 2 |
| Encryption: no place for the nonce, repeated commit numbers, old pages | X5, and the trial uses the encryption of the cloud |
| The data features had no lines to check | Section 5, and B4 has a feature list |
| P5 counted commits and not requests | P5 |
| A memory limit of 1 GiB on a machine with 1 GB | S12 |
| Speed lines were `done` without a check that repeats | Now a test with the limits, for one computer |
| D5 had no check, daily `cargo deny` did not exist | D5 has a check now. X6 is `part` |
| Constant-time comparison and slower answers do not help a token of 256 bits | Removed. X4 is now the lost admin token |
| Nobody owned the upload of the backup | Section 2 |
| The file never becomes smaller, a full disk stops everything | D9, S13 |
| A trial and a public release need different gates | The gate column |
| TLS only in a proxy at first | Not accepted. TLS in the server makes the guides shorter than a second program |
