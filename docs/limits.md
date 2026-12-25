# Limits

Each number has a test. For the server, [its own page](server.md#limits) has the limits for time, connections and
memory.

| What | Largest | Test |
|---|---|---|
| Size of the database | No limit of its own. Tried with 10 GB, on a machine with 1 GB of memory | `scripts/check-all.sh large` |
| Collections | No limit of its own. Tried with 2,000 | `sizes.rs` |
| Records of a collection | 9,223,372,036,854,775,806 is the highest `id`. Tried with 2.6 million | `scripts/check-all.sh large` |
| Fields of a collection | 1,000, also with the ones that are added later | `sizes.rs`, `add_fields.rs` |
| Size of a record | 2 GiB. Tried with a text of 100 MB | `sizes.rs` |
| Size of a file in a record | 25 MiB | `attachments.rs` |
| Text in a field with an index, or that is unique | About 980 bytes | `sizes.rs` |
| Readers at the same time | 512. Writers wait for each other and need no place | `sizes.rs` |
| Programs that have the file open | 1. Use [the server](server.md) for more | `crash.rs` |
| Groups of fields that are unique together | 20 for each collection, with 2 to 8 fields | `sizes.rs` |
| Checks and triggers | 100 of each for each collection | `sizes.rs` |
| Scheduled actions and roles | 100 of each | `sizes.rs` |
| Time of a scheduled action | 5 seconds, and 5 seconds more for the checks and computed fields. Other writers wait for a run, so an action that runs every minute and always fails can hold them for about 12 seconds of each minute | `serve/tests/planned.rs` |
| Size of a request to the server | 4 MiB with 200,000 values. With less than 512 MiB of memory for the server: 1 MiB with 120,000 values. `/v1/info` shows the bytes | `memory.rs` |
| Work of the changes in one request | 128 MiB of records that they read and write, and 30 seconds. A load can have more | `work.rs` |
| Triggers that start each other | 8 in a chain | `triggers.rs` |
| Length of a query | 64 KiB, with 1,000 operators and 64 levels | `limits.rs` |
| Patterns with `matches` | 1000 bytes, 32 levels and 256 KiB when built. 20 for each query, 20 in all rules of a collection or a role, 20 in all scheduled actions, and 500 in all rules of a database. The rules of one change use at most 40 at once, also in triggers that start each other. That is at most 80 MiB, and each search of a trigger can use 64 MiB more | `patterns.rs` |
| Text for a pattern | 64 KiB. A longer one gives an error. A search cannot stop in the middle of a text, so a query with a slow pattern can end 1 to 2 seconds after its time limit | `patterns.rs` |
| Memory of a query | 1 GiB, and less in the server. A query that needs more gives an error | `limits.rs` |
| A file to import | 256 MiB and 50 million cells. An `.xls` file: 32 MiB. Divide a larger one | `limits.rs` of the import |
| A sheet to export | 1,048,575 records and 16,384 columns, as in Excel. CSV and JSON have no limit | |

An import is one commit: all of the file is saved, or nothing. [Parallel use](parallel-use.md) explains the limits for
readers and programs.

The step `cast … to choice … or empty` compares each text that is not in the list with the names of the list. An import with many such
texts and a long list of choices takes longer.
