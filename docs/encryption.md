# Encryption of the file

**Experimental, and off unless you choose it.** The code uses only known algorithms from known
libraries, but no person who knows cryptography has reviewed how they are put together. Until then, also
use the encryption of the disk, and do not trust this alone with data that must stay secret.

## Use it

With a password. Write the file in a folder that only you can read, not beside the database, and delete
it when you do not need it:

```bash
(umask 077 && nano ~/password.txt)
```

```bash
lobster new shop.lobster --password-file ~/password.txt
```

With a key file, for a server:

```bash
lobster key new lobster.key
```

```bash
lobster new shop.lobster --key-file lobster.key
```

Each command takes `--key-file FILE` or `--password-file FILE`. `-` reads the password from the standard
input. There is no option for the password itself, because other users can see the options of a program.
The variable `LOBSTER_KEY_FILE` can name the key file. The app asks for the password.

| To do | Command |
|---|---|
| Encrypt a database that exists | `lobster key set DB --new-key-file FILE` |
| Change the password or key | the same, with the old one as `--key-file` or `--password-file` |
| Also encrypt all data with a new data key | the same, with `--rewrite` |
| Remove the encryption | `lobster key remove DB --key-file FILE` |

When you encrypt a database, the earlier file stays as `DB.before-upgrade`, **and it is not encrypted**.
Delete it when the new one works, and also your earlier backups. An SSD can keep deleted data for some
time, so for secret data make the database with encryption from the start.

**Without the password or the key file, nobody can open the database, also not we.** Keep a copy of it in
another place than the database and its backups.

A new password has 15 characters or more. A person who has the file can try passwords for as long as
they want, so use four or more words that do not belong together. Use only letters without accents,
digits and signs of an English keyboard: programs can write `é` in two ways, and only one of them opens
the file.

The program warns when other users of the computer can read the password file or the key file. On Windows,
a new key file has the rights of its folder.

After a power cut in `lobster key remove`, a file with the ending `.upgrade` or `.upgrade.partial` can stay.
It is not encrypted. Run the command again, or delete it.

## What it protects

Somebody gets the file: a lost laptop, a copied backup, a disk in a cloud. Without the secret, they
cannot read the names, the values or the structure. When they change a page that is in use, the program
gives an error when it reads the page. It does not look at free pages, which have no data in use. When the
newest of the two meta pages is damaged, the program opens the commit before it and warns you.

It does **not** protect against this:

- **A person who controls the computer while the database is open.** The data key, the pages in the
  cache and [a copy of the notes](memory.md#limits) are in memory. The program clears the keys and passwords that it holds, but not the pages. Copies
  of a password can stay in the text field of the app and in the buffer of the standard input.
- **Old data.** A person who can write the file can put an earlier page back at its own place, or the
  complete earlier file. Each is a correct page of this file, so the program cannot see that it is old.
  The other checks of the engine find many mixed files, but not all.
- **An old password on an old copy.** A copy or a backup has the same data key and opens with the
  password that it had. A person who had a password can also put its old envelope back, when they can
  write the file. If somebody knows the secret, use `--rewrite` and delete the copies.
- **What the size tells.** The number of pages, which pages change between two copies, and the number of
  changes of the password are visible.
- Exports, the log, the token file, and the answers of the server.

## How it works

| Part | Choice | Why |
|---|---|---|
| Pages | AES-256-GCM-SIV with a new random nonce for each write, from [`aws-lc-rs`](https://docs.rs/aws-lc-rs/latest/aws_lc_rs/aead/index.html) | When a nonce occurs two times, for example in a copy of a virtual machine, equal pages look equal and nothing else is lost ([RFC 8452](https://www.rfc-editor.org/rfc/rfc8452), section 9) |
| Place of a page | The check of a page includes the id of the file and the number of the page | A page from another place or another file is not valid |
| Data key | 32 random bytes, made with the file | A new password does not need a new write of all pages |
| Password | Argon2id with 64 MiB, 3 passes and 4 lanes, from [`argon2`](https://docs.rs/argon2) | The second choice of [RFC 9106](https://www.rfc-editor.org/rfc/rfc9106#section-4), and more than [OWASP](https://cheatsheetseries.owasp.org/cheatsheets/Password_Storage_Cheat_Sheet.html) asks for |
| Key file | 32 random bytes as 64 hexadecimal digits | A server has no person to type a password |
| Envelope | The data key, encrypted with the key of the owner, two times at the start of the file | A power cut in a change of the password leaves one complete copy |

The first two pages say which feature the file needs, so an older program refuses it and changes nothing.
[format.md](format.md#encrypted-files) has each byte.

A file without a secret stays as it was. When you give a secret for a file that is not encrypted, the
program refuses it: somebody can have replaced the encrypted file.

**Why old pages are not found.** A tag of each child in its parent would find them. That is a tree of our
own design over all pages, and it changes each part of the engine. We do not want our own design in this
place without a review.

## How we test it

- The test vectors of RFC 8452 and RFC 9106 give the same result with the libraries.
- Power cuts, with parts of pages lost, in commits and in a change of the password.
- A changed byte in a page in use, a page at another place, a page of another file and a wrong secret give
  an error and never a crash.
- A fuzz target changed 264,000 encrypted files. Each opened with its correct old data or gave an error.
- An independent reader looked for mistakes: [the list](reviews/encryption.md).
- A search for known text in the encrypted file and its backup.

## What it costs

Measured on an Apple silicon Mac with 100,000 records, 1,000 commits for each file in turns, while other
work ran on the computer. Run it again with
`cargo run --release -p lobster-core --example commits -- <an empty folder>`.

| Work | Plain, median | Encrypted, median |
|---|---|---|
| Commit of 1 record | 12.03 ms | 12.08 ms |
| Commit of 100 records | 11.02 ms | 11.02 ms |
| Scan of all records, in the cache | 6.42 ms | 6.34 ms |

The disk decides the time of a commit. The cache holds pages that are not encrypted, so only a read
from the disk has a cost.

## Other ways, and why not

- **AES-GCM**: a repeated nonce breaks it, and a copy of a virtual machine can repeat random numbers.
- **XChaCha20-Poly1305**: a good choice with its long nonce, but `aws-lc-rs` does not have it.
- **Encrypt each field**: the names, sizes and order of the indexes stay visible.
- **A "recovery key" that we keep**: then we can read the data of everybody.
