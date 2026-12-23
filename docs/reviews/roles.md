# Review of the roles, triggers and scheduled actions

December 2026. Another AI agent, which did not write the code, read it for ways to see or change data
that a role forbids. It is not a person, so this review does not replace one by a security company.

It found no way to read a hidden record with a query, and no way to change a forbidden record. It
found these points around that:

| # | Point | Result |
|---|---|---|
| 1 | An upload of a file to a wrong collection or field gave the names of hidden ones | Fixed: the writer shows only the schema of the client |
| 2 | A client could insert the highest `id`, and no later insert got a number | Fixed: a client with a role cannot choose an `id` |
| 3 | An error about a link had the name and the `id` of a record that a trigger deleted | Fixed: a text without data |
| 4 | An error about a unique value named a field of a hidden collection, after a trigger | Fixed: a text without data |
| 5 | The answer to an insert had default values of a record that a trigger hid | Fixed |
| 6 | One record could stop all queries of a role that has a calculation in its condition | Fixed: a record is hidden when the calculation fails for it |
| 7 | An upload had no limit of 5 seconds for all its triggers | Fixed: the same limit as for a write |
| 8 | `has()` did not look at the time of the query for a client with a role | Fixed |
| 9 | Ids, automatic numbers and the number of a change tell how much others write | The number of a change is hidden. The others are in [SECURITY.md](../../SECURITY.md#roles) |
| 10 | The documents said that a rule cannot use the clock | The documents were wrong: it can, and each request calculates it again |
| 11 | One change that fails makes the others in its group run again | Fixed: a change of 0.1 s ran 29 times with 30 failures next to it, and now at most 2 times |

The tests are in `crates/lobster-core/tests/roles.rs` and `crates/lobster-cli/src/serve/tests.rs`.
