# Review of the encryption

December 2026. Another AI agent, which did not write the code, read it and the sources of the libraries.
It is not a person who knows cryptography, so the encryption stays experimental until one looked at it.

It found no cipher, key function or nonce of our own, no way to get text or a key onto the disk, and no
way to stop the program with a changed file. It found these points:

| # | Point | Result |
|---|---|---|
| 1 | A change of the secret in a damaged file gave an error, but the new secret was already in use | Fixed: the file must open first, and the error says to keep both |
| 2 | The library does not clear the memory of Argon2id, and its last blocks give the key | Fixed: our own memory, which is cleared |
| 3 | The documents promised that each change is found. A change of a free page is not, and a damaged newest meta page gives the commit before it. The app did not say so | Fixed: the documents, and a warning in the app |
| 4 | A damaged start of the file had the error "not encrypted, somebody can have replaced it" | Fixed: it is damage |
| 5 | A key file or password file that others can read had no warning | Fixed: a warning. It is no error, because containers often give a secret such rights |
| 6 | After `key remove`, the plain file had the rights of the encrypted one | Fixed: only its owner can read it |
| 7 | After `--rewrite`, the text did not say that the earlier file opens with the old secret | Fixed |
| 8 | The guide did not say how to restore a backup from before the encryption | Fixed |
| 9 | Such backups stay in the bucket, and the script for the key accepted text after the key | Fixed: the guide and the script |
| 10 | Two programs can write the same letter with an accent in different ways | In the documents. A fix needs another library |

The tests are in `crates/lobster-core/tests/encryption.rs`, `crates/lobster-core/src/crypt/tests.rs` and
`crates/lobster-cli/tests`.
