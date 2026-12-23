# Encryption at rest: a proposal

Status: **proposal, December 2026. No code.** It changes the file format, so the owner must approve it.
Then a person who knows cryptography must review it before a release (X5 and X9 in
[release-ready.md](release-ready.md)).

## What it is for

Somebody gets the file: a lost laptop, a copied backup, a disk in a cloud. Without the key, they must
not read the data. When they change the file and give it back, LobsterDB must find the change.

It does not help against a person who controls the computer while the database is open. The key and the
data are then in memory.

Until this exists, use the encryption of the disk, as the [install guides](deploy.md) do.

## The design

| Question | Answer | Why |
|---|---|---|
| What is encrypted | Each page except the two meta pages, with its header | One page is what the engine reads and writes |
| Algorithm | AES-256-GCM-SIV with a new random nonce for each write of a page | When a nonce occurs two times, the only loss is that equal pages look equal ([RFC 8452](https://www.rfc-editor.org/rfc/rfc8452), section 9). `aws-lc-rs`, which the server has already, [includes it](https://docs.rs/aws-lc-rs/latest/aws_lc_rs/aead/index.html) |
| Bound to the page | The page number is part of the check | A page that somebody moved is not valid |
| Old pages | The parent has the 16-byte tag of each child, and the meta page has the tags of the roots | See below |
| Meta pages | Not secret, but with a tag from a key that comes from the data key | The program must read the salt before it has the key |
| Key of the data | 32 random bytes, made with the file | The password can change without a new write of all pages |
| Key of a person | Argon2id makes a key from the password, and this key encrypts the key of the data | [OWASP](https://cheatsheetseries.owasp.org/cheatsheets/Password_Storage_Cheat_Sheet.html) recommends at least 19 MiB and 2 passes. We measure and take more |
| Key of a server | A file with 32 random bytes, from the secret store of the cloud | A server has no person to type a password |

**No secret from the commit number.** A commit that failed is tried again with the same number. A nonce
from the page and the commit could then occur two times, so the nonce is random. RFC 8452 allows 2^48
messages for one key with random nonces. At 10,000 pages each second, that is about 890 years.

**Old pages.** A tag in the page itself proves that LobsterDB wrote the page some time. It does not
prove that this is the newest one: an attacker, or a disk that lost a write, can leave an older page
there, and its tag is correct. When the parent has the tag of the child, only the newest page fits. The
engine never changes a page in place, so each commit writes all parents of a changed page anyway. The
tags need no more writes, only a fixed order: a child before its parent.

This also closes a gap of today: "an old page at its own place is not found" in
[SECURITY.md](../SECURITY.md).

## What it costs

- 28 bytes in each page for the nonce and the tag, thus 0.7% of the file.
- 16 bytes for each child in a branch page. With short keys, a branch then has about half as many
  children. A large file can need one more level.
- Time for each page that is read from or written to the disk. Pages in the cache are not encrypted, so
  a read from the cache costs nothing more. Stop when a commit gets more than 10% slower.
- Measured on an Apple M1 Pro with `aws-lc-rs` 1.20.0, for the encryption alone, without a prototype of
  the engine: 6.1 µs to write a page and 3.8 µs to read one. A commit of one record takes 7.7 ms there,
  so 20 pages would add about 1.6%. To read all 1,321 pages of the demo from the disk takes 5 ms more.
  AES-256-GCM needs 2.9 µs and 0.6 µs.
- The key from a password: 106 ms with 64 MiB and 3 passes, one time for each open.
- One new library for Argon2id in `lobster-core`. `lobster-store` keeps using only `std`: it gets the
  encryption as a trait, as it gets the storage today.

## What it does not hide or find

- The size of the file, the number of commits, and which pages change between two copies.
- **An old copy of the complete file.** All its tags fit each other. Only a number outside the file can
  show this. `lobster check` can print the commit number, and a person can compare it.
- Exports, and the text that an agent or the app shows.
- **A lost password or key file.** Nobody can open the file then, also not us. The program must say this clearly before
  it makes the file.
- A backup has the same data key as its source. A new password does not lock an old backup.

## A new password or key

- A new password writes only the encrypted data key again. It takes one commit.
- When somebody knows the data key, a new password does not help. `lobster compact` with a new data key
  writes a new file with all pages. The old file and its backups stay readable with the old key.

## Other ways, and why not

- **A tag only in the page**: smaller, but it cannot find an old page.
- **AES-GCM**: a repeated nonce breaks it, and a copy of a virtual machine can repeat random numbers.
- **XChaCha20-Poly1305**: a good choice with its long nonce, but `aws-lc-rs` does not have it.
- **Encrypt each field**: the names, sizes and order of the indexes stay visible.
- **A key in the file, or a "recovery key" that we keep**: then we can read the data of everybody.

## Order

1. The next version of the format gets the feature list (B4). `encrypted` is one feature in it. Files
   without encryption do not change their pages, so nobody pays for what they do not use.
2. A measurement with a prototype.
3. The review by a person who knows cryptography.
4. The code, with tests for each line: a wrong key, a changed bit in each page kind, a moved page, an old
   page, a power cut in a change of the password, and a search for known text in the file.
