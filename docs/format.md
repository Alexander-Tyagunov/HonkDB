# File format, version 2

A database is one file. The file is a sequence of 4096-byte pages. All numbers are
little-endian, except in keys. Page `n` starts at byte `n * 4096`.

## Page header (24 bytes)

| Bytes  | Field        | Use                                                          |
|--------|--------------|--------------------------------------------------------------|
| 0..4   | checksum     | CRC32C of the page number (8 bytes) and page bytes 4..4096    |
| 4      | kind         | 1 leaf, 2 branch, 3 overflow, 4 freelist, 5 meta              |
| 5      | tree layout  | tree page: 0 without counts, 1 with counts, 2 with lists of ids. Other pages: 0 |
| 6..8   | count        | cells in a tree page, or payload bytes in a chain page        |
| 8..16  | commit       | the commit that wrote the page                               |
| 16..24 | layout       | tree page: `heap_start` u16, `garbage` u16. Chain page: next page u64 |

The page number is part of the checksum. Thus the engine finds a page that the disk
wrote to the wrong place. The engine checks each page when it reads it from the file.

## Meta pages (pages 0 and 1)

After the header: magic `HONKDB\0\0`, version u32, catalog root u64, freelist head u64,
page count u64, and the two lists of features. Commit `t` writes meta page `t % 2`. On open, the valid
meta page with the higher commit number is the current one.

A list of features is a length u16 and names with a space between them. A name has a maximum of 40
bytes: `a` to `z` and `_`.

- **Required.** A program that does not know one of these names must not open the file. The error gives
  the name.
- **Optional.** A program that does not know a name can use the file. Its first commit removes the name,
  because it does not keep the data of that feature up to date. A newer program then builds the data
  again.

When one of the two meta pages needs a newer program, the file does not open. To use the other page
would lose the last commit.

| Required feature | Use |
|---|---|
| `choices` | fields with a fixed list of values |
| `checks` | conditions for each record of a collection |
| `computed` | fields that a query computes from the other fields of the record |
| `compact_indexes` | trees with the layout 2, which has lists of ids |
| `encryption` | the file is encrypted, see [encrypted files](#encrypted-files) |
| `files` | fields with files, and the trees with their content |
| `history` | who changed which records, and how they were before |
| `time_zone` | the time zone of the database, when it is not UTC |
| `default_expressions` | fields with `default_expression`: a default that comes from the other fields |
| `money` | fields with amounts of one currency |
| `rules` | fields that are required or unique, or have a default value or automatic numbers |
| `unique_together` | groups of fields that are unique together, each with an index |
| `appointments` | fields with a local time and its own time zone |
| `triggers` | writes that follow a write |
| `schedules` | writes at planned times |
| `roles` | which records a client can read and write |
| `query_exponents` | saved rules and expressions with a number such as `1.5e-7` |
| `memory` | one collection has the notes of people and agents, see [the memory](#the-memory) |
| `content` | the content of a website, see [website content](#website-content) |
| `saved_answers` | short answers to writes that a client can send again, see [saved answers](#saved-answers) |
| `patterns` | `matches` in a rule: a check, a default, a computed field, a trigger, a scheduled action or a role |
| `changed_schema` | the old names of fields and collections, see [old names](#old-names) |

## Versions

| Version | Difference |
|---|---|
| 1 | no lists of features: the bytes after the page count are 0 |
| 2 | the lists of features, and trees with counts |

A program that knows version 2 also reads and writes version 1, and a version 1 file stays version 1. A
feature needs version 2. `honk upgrade` never changes a file: it writes each key again into a new
file, checks all of it, and gives the earlier file the name `.before-upgrade`.

### Files of released versions

Each version opens the files of 0.4.0 and of each later release with all their data. `honk-cli/tests/old_releases.rs` checks this with files that
the released programs wrote. Two parts of the format are strict today, so a change there needs these steps. **Nothing of this is built, because no version needs it yet.**

**A new field of the memory, or of a collection for website content.** The program compares the fields of the memory with one list, and reads a record of the
website content as a fixed number of values. With a longer list alone, a new version refuses each older file. So:

1. Keep the list of each released version, and add the new one. A new field stands at the end and is not required. A file must have exactly one of these lists.
2. Read a missing value as null. A record that ends early already has null in the remaining fields, so no old record changes. When the new field is about rights, null
   must mean the least rights. With another meaning, old records open to more people, and a person who makes a file can leave the value out on purpose.
3. An open changes nothing. The first write that needs the new field adds it to the schema in the same commit, and sets a new required feature, such as `memory_2`. An older
   program then names this feature, and does not call the file damaged. Without such a write, the older program can still open the file. The list of fields and the feature
   must agree: refuse a file with the new list and without the feature, and the reverse. With only one of them, a person who makes a file can choose the weaker rule.
4. Never change the type, the place or the meaning of a field that a release had. Use a new field.

**A stricter rule for the types of blocks.** A type is checked when somebody saves it, and also at each read of a draft or a version. With a stricter check in
both places, a new version cannot read a site that an older one saved. So:

1. Split the check. A **read** accepts each definition that a released version could save, and nothing more: it keeps the rules and limits of that version, because a file from
   another person can say that it is old. Only `set_type` and `set_settings` use the new rule.
2. A saved type that breaks the new rule continues to work: its drafts can change, and its versions stay. `set_type` tells what to correct when somebody saves it again.
3. `honk check` lists such types as a note, and not as damage.
4. Never write a published version again. Its SHA-256 belongs to its bytes.
5. When the rule stops an attack, the read must be safe too: the page leaves out the unsafe part, and the rest stays readable. The change log then says what is missing.
   Test this with a file made for the attack, for each way out: a page, the folder of the site, the server and an export.

The same is true for the limits, such as 10,000 blocks: a lower one is only for new writes.

For each of these changes, add a file with the old form to the tests before the change, and see that the test fails without these steps.

## Encrypted files

An encrypted file starts with two copies of the envelope. Page `n` of the engine, thus also its two meta
pages, is page `n + 2` of the file. [encryption.md](encryption.md) has the reasons.

An envelope is a normal meta page of an empty database with the required feature `encryption`, so each
program without the secret stops there. Its commit number is the number of the envelope, and envelope `t`
is page `t % 2`. The higher number is the newer one. At byte 1024 of the body are a length u16 and these
106 bytes:

| Bytes | Field |
|---|---|
| 0 | version, 1 |
| 1 | 1 for a password, 2 for a key file |
| 2..14 | memory in KiB, passes and lanes of Argon2id, each u32. 0 for a key file |
| 14..30 | salt. 0 for a key file |
| 30..46 | id of the file |
| 46..58 | nonce |
| 58..106 | the data key with AES-256-GCM-SIV, then its tag of 16 bytes |

The tag also protects bytes 0..46, after the 16 bytes `HonkDB key 00001`. The key is the content of the
key file, or the result of Argon2id (version 0x13, 32 bytes) for the password.

The engine keeps the last 28 bytes of each page free: its largest payload is 28 bytes smaller, and byte
20 of the header of a tree page has this number. Bytes 0..4068 are encrypted with the header, then come
the tag (16 bytes) and the nonce (12 bytes). The tag also protects `HonkDB page 0001`, the id of the file
and the page number as u64. A page with only zeros is read as zeros, because
nobody wrote it. The checksum of the engine refuses such a page when a tree uses it.

## Commit

1. Write the new pages. Do not change a page that a snapshot can reach.
2. Sync the file (`fsync`; `F_FULLFSYNC` on macOS). On Linux, `fdatasync` is sufficient when a complete sync had each
   of these places before: the file is not longer, and no page fills a hole.
3. Write the meta page.
4. Sync the file again. The place of the meta page never changes, so `fdatasync` is sufficient on Linux.
5. Publish the commit to new readers.

A crash before step 4 ends keeps the previous commit. If step 2, 3 or 4 fails, the engine refuses
writes until the file is opened again. After a failed sync, the system can forget which pages are not
on the disk, so a second sync proves nothing.

The first write after an open writes the current meta page again, with the same bytes, and syncs.
The last process can stop between steps 3 and 4. The system then shows a commit that is not on the
disk yet.

## Trees

Each tree is a B+tree. After the header, a tree page has a sorted array of u16 slots.
Each slot gives the position of a cell. Cells grow from the end of the page.
The engine writes a page with zeros in all bytes that it does not use, and a backup has zeros there too. A page from an
earlier version can have other bytes there, and `garbage` counts the ones between the cells. A program must ignore them.

- Leaf cell: key length u16, value length u32, key, value. When the top bit of the
  value length is set, the value is a u64 page number of an overflow chain.
- Branch cell: key length u16, child page u64, number of keys below the child u48, key. The key
  is the lower limit of the child. The first key of a branch is not used. A lower limit can be a part of a value that no
  record has any more, until `honk upgrade` writes each key into a new file. A backup copies it.

All pages of one tree have the same layout. In layout 0, which version 1 uses, a branch cell does not
have the number of keys.

The engine writes each page from the root to a changed leaf again in each commit, so the counts need
no other pages. With them, it goes down the tree one time to find how many keys are before a key, or to
find the key at a position. The number of keys in a range is thus exact, and `skip` reads no rows.

### Lists of ids (layout 2)

An index has many keys that start with the same value and end with the id of a record. In layout 2, a
leaf cell has the value one time, and then a list of ids. No value is the start of another value.

- The first list of a value has the value as its key. Each later list has the value and then an id, 8
  bytes, big-endian: its ids are not lower than this one, and the ids of the list before it are lower.
- The list is a mark (1 for the first list of a value, 0 for a later one), the number of ids u16, and the
  ids as varints: the first id, and then the difference to the id before. A list has at most 500 bytes
  and never uses overflow pages.
- A branch cell has one more field after the number of keys: the number of values below the child u48.
  The number of keys counts each id, and not each list.

A list is short enough to write it again for each change. A leaf with a cell that breaks these rules is
not valid. An index of version 1, or one that a version 2 file had before this feature, keeps its layout
until an upgrade.

### Limits

A key has a maximum of 1000 bytes. In layout 2, a cell uses a maximum of 1040 bytes. In the others, a cell uses a maximum of one quarter of a page;
larger values go to overflow pages.

The catalog tree maps the name of each tree to its root page u64 and key count u64.

## Freelist

The freelist is a chain of pages. The joined payload is a list of batches: commit
varint, page count varint, and the sorted page numbers as varint differences. Batch 0 holds
pages that are ready for use.

Commit `t` frees pages that commit `t - 1` can reach. The writer uses such a page again
only when both statements are true:

- No reader has a snapshot older than `t`.
- `t` is older than the current commit. Thus both meta pages always point to complete data.

Each commit writes the complete freelist. This is small in normal use, but it makes
commits slower after a very large delete.

## Checks when a page is read

A person can write a file with correct checksums and wrong content. The engine gives an error when
one of these statements is not true:

- A tree page has one or more cells. All cells are in the page and do not share bytes, and the
  keys are in order. The first key of a branch is not a part of this order.
- Each list of ids has a correct mark and number of ids. The ids increase, they fit in 64 bits and in
  their list, and each number has its shortest form.
- On the way to a counted key, each page has as many keys as its parent says.
- A tree has a maximum of 32 levels, and a scan never goes back to an earlier key.
- Each page of an overflow chain is full, except the last one.
- Each page number in the freelist is in the file, is not a meta page and occurs one time.
- The schema has valid names, and each link goes to a collection that exists.

The number of keys in the other parts of a tree is not compared when a page is read. A prepared file can
thus give a wrong number in a query, but no wrong memory access. `honk check` compares all counts.

## Database layer

`honk-core` keeps these trees in the store:

| Tree                       | Key                          | Value                        |
|----------------------------|------------------------------|------------------------------|
| `schema`                   | `catalog`                    | the schema as JSON           |
| `schema`                   | `version`                    | u64, changes with the schema |
| `schema`                   | `next_id/<collection>`       | u64, the next free id        |
| `schema`                   | `number/<collection>/<field>/<period>` | u64, the last automatic number |
| `records/<collection>`     | id, 8 bytes, big-endian      | the record                   |
| `index/<collection>/<field>` | value key, then the id     | empty, as lists of ids       |
| `index/<collection>/<1000 + group>` | value keys of a unique group, then the id | empty, as lists of ids |
| `schema`                   | `history`                    | the first and the last change and its time, as JSON |
| `changes`                  | number of the change, u64    | the log line, as JSON        |
| `files`                    | SHA-256 of the content       | the content of a file        |
| `file_uses`                | SHA-256 of the content       | u64, the number of records and states in the history that use it, and u64, its size |
| `history/<collection>`     | number of the change, id     | the record before the change |
| `created/<collection>`     | first id of a run            | number of the change, number of ids |
| `index/<collection>/2000`  | id, number of the change     | empty, as lists of ids       |
| `saved_answers`            | client, key                  | the time, the hash of the request and the answer |
| `saved_answer_times`       | client, time, key            | empty                        |

`<collection>` and `<field>` are positions in the schema, starting at 0.

A field in the schema has a name, a type and `indexed`. It can also have `required`, `unique`,
`default`, `default_expression` (HonkQuery, in place of `default`) and `auto`, the template of automatic numbers. The period of a number is `2026`, `2026-12` or
empty, from the parts `{year}` and `{month}` of the template. The text `today()` is the default of a date for the current day, and `now()` the one of a
timestamp for the current time. A field with an unknown word is not valid.

`triggers` of a collection is a list with a `name` and a `rule`, which is HonkQuery. It needs the
feature `triggers`. A file with a rule that is not valid does not open.

`schedules` of the schema is a list with a `name` and a `rule`. It needs the feature `schedules`. The key
`schedule/<name>` in the tree `schema` has JSON: `until` is the newest planned time that needs no run any
more, `last` is the planned time of the last run and `error` tells why it failed. The times are
microseconds.

`roles` of the schema is a list with a `name` and a `rule`, such as
`read products; write orders where owner = me()`. It needs the feature `roles`, because an older program
would show all records. A file with a rule that is not valid opens, and the clients of this role can do nothing.

A saved rule or expression can have a number with an exponent, such as `1.5e-7`. It needs the feature
`query_exponents`, because HonkDB 0.1.0 cannot read it. The feature stays when the rule is gone.

`zone` in the schema has the `name` of the time zone, such as `Europe/Berlin`, and `rules`, the version of
the IANA rules in the program that set it. Without `zone`, it is UTC. A timestamp is always in UTC, so
another zone does not change the records. A program that does not know the name does not open the file.

The type of a choice field has its list: `choice [draft, "a, b", paid#7]`. A name with one of `, " [ ] #`
is a JSON string. The number after `#` is the number of the choice; without it, the number is the
position in the list, from 1. A choice keeps its number when its name or its position changes.

### Old names

The first rename of a field or a collection, or the first removal of a computed field, sets the feature `changed_schema`, which stays for good. It is a
required one, so **an older program cannot open the file afterwards**. From then on, the schema has the list `retired` with the old names of collections, and
each collection has a list `retired` with the old names of its fields. A list can be empty. An entry has these members:

| Member | |
|---|---|
| `name` | the old name. It is only one time in a list |
| `to` | the name of the same field or collection today. A later rename changes it. It is missing when the field is gone, or when two of them had the old name |
| `at` | the time when the name went out of use, in microseconds from 1970-01-01 |

A rename back to an old name removes the entry with this name, because the name is in use again. A name without `to` belongs to nothing any more, so
only the owner can permit it again. A collection has at most 100 entries, and a file 1,000 in total. A missing list in a file with the feature is damage, and so
is a list in a file without it.

`honk repair --remove` keeps the lists, and adds the names of the computed fields that it removes. In a file without the feature, the first of these names sets
it, so an older program cannot open the repaired file. The copy `.before-repair` stays as it was. When a list is full, the repair still removes the
field. It then tells that the name is not in the list, so that nobody gives the name to another field.

A role whose rule does not fit the schema is not damage: the file opens, and the clients of this role can do nothing.

A rename changes only the schema: the types of links, the unique groups and the texts of the rules. Records, indexes and trees have positions and numbers.

### Records

A record is one tagged value for each field, in schema order. Tags: 0 null, 1 false, 2 true,
3 int, 4 float, 5 decimal, 6 date, 7 timestamp, 8 string, 9 json, 11 appointment, 12 file. Int, decimal, date and timestamp are
zigzag varints. A float has 8 bytes. Text has a varint length and UTF-8 bytes. A record that
ends early has null in the remaining fields. So a new field at the end of the schema changes no record. A record with
more values than the collection has fields is damage: `honk check` reports it, and a new field that needs to read
the records is refused.

- decimal: a count of 10^-9 units. date: days from 1970-01-01.
- timestamp: microseconds from 1970-01-01 in UTC. link: the id of the target, as an int.
- appointment: the local time as microseconds from 1970-01-01, a zigzag varint, and the IANA name of
  the time zone as a text. The moment is not stored, so it cannot have an index. It needs the feature
  `appointments`. A name that the program does not know is damage for this record.
- money: a decimal, with at most the digits of its currency. The type in the schema is `money EUR`.
- file: the SHA-256 of the content (32 bytes), the size as a varint, the name and the media type as
  texts. The size is at most 25 MiB. The name has at most 255 bytes, and no `/`, `\`, `:`, control
  character, invisible character or mark that changes the direction of the text.
- choice: its number, as an int. A number that is not in the list is damage.

### History

The history needs the feature `history`, and the schema has `history` with the number of days. A
change is all that one caller does in one transaction. The numbers of the changes have no gaps, and
the time never goes back. All numbers in the keys are big-endian u64.

A log line has `at` (microseconds from 1970-01-01), `by`, `reason`, `undoes`, `records`, `schema` and `renamed`, a list of texts
such as `renamed customers.phone to customers.mobile`. A member without a value is missing.
`history/<collection>` has one entry for each record that a change touched. The first byte is:

| Byte | Rest |
|---|---|
| 0 | none: the record did not exist |
| 1 | the values before the change, in the order of the fields. A choice is its text, because its list can change later |
| 2 | none: somebody removed the state for ever |
| 3 | a count, u64: this id and the next ones are new records. `created` has the same run, and the index has no entry for it |

The state after a change is the state before the next change of the record, or the record of today.
A commit removes the changes that are too old, at most 1000 states in one commit. Changes before the
first one in `schema` can still have states, which no program shows.

### The memory

`"memory": true` in the schema marks the collection with the notes, see [Memory](memory.md). There is at most one, and it needs the feature `memory`, because an older
program would let each client write who wrote a note. Its fields are always these, in this order: `topic`, `text`, `also`, `about`, `space`,
`source`, `pinned`, `until`, `by`, `role`, `version`, `created`, `updated`, `links`, `model`, `vector`, `record` and `cites`. A file with other fields, with checks, triggers or computed fields there, or with a link to it, does not open.

`about` is the number of a collection, as in the names of the trees, and not its name. A note with a number that no collection has is not in
an answer. `links` has the ids of other notes, with one space between two of them. An id without a note does not count. `vector` has one character for each number: the numbers are divided by the largest one, multiplied by 16 and rounded. The 33 characters of ASCII from the blank to `~` that are no letter and no digit stand for -16 to 16, in their order. So nobody can write a readable text there. `model` is the name of its model. `role` is `admin`, `write` or the name of a role. `topic` has small letters and one space between two words, and an index.

### Website content

A collection of the schema can have the member `content`, see [Website content](website.md). With `"records"`, only the operations for content write it, and with `"schema"`, its
records are usual ones and only its fields are fixed. The feature `content` is a required one, because an older program would let each client change a block without
the rules of the tree.

| Collection | `content` | Fields |
|---|---|---|
| `content_types` | `records` | `name`, `sha256` and `definition` as JSON |
| `content_settings` | `records` | `name`, `sha256` and `settings` as JSON: settings that several types share |
| `content_documents` | `records` | `path`, or null for a deleted one, `revision`, and `size`: the memory for the values of its blocks |
| `content_blocks` | `records` | `document`, `parent`, `slot`, `rank`, `type`, `revision`, `settings` as JSON, and `text` with the words of the settings |
| `content_media` | `schema` | `name`, `file`, `alt` |
| `content_uses` | `records` | `block` and `media`: one record for each block and each file in its settings |
| `content_published` | `records` | `sha256` and `body`: a definition, or a document with its blocks and the SHA-256 of each type that it uses |
| `content_facts` | `records` | `sha256` of a document and `facts`: the costs, links and pictures that a publish checks |
| `content_public_media` | `records` | `sha256` and `source`, `file`, `ending`, `width`, `height` |
| `content_versions` | `records` | `label`, `created`, `by`, `sha256`, and `documents`: the id, path and SHA-256 of each document |
| `content_site` | `records` | one record with the version that visitors see |

These rules hold for each document, and `honk check` looks at all of them: the first block has no parent, and each other block has a parent in the same document. There is no circle, and there are at
most 64 levels and 10,000 blocks. The parent's type has the slot, and the slot accepts the type of the child. Two blocks of one slot have different ranks. The values fit the type.
A definition is complete: after its own settings, it has the ones of each name in its `use`, in this order and with this name in `from`.
`content_uses` has one record for each block and each record of `content_media` in its `media` and `file` settings, and no other one.
A rank is a signed integer. A new one is in the middle of its neighbors, and 2^32 after the last one at the end of a slot. When there is no free number between two neighbors, all blocks of the slot get
new ranks.

`size` is the sum over all blocks of `m(settings)`, and at most 16 MiB. For a value, `m` is 100, and to this a text adds its bytes, a list the `m` of its items, and an object 300 and, for each name, 100, the bytes of the name
and the `m` of its value. For `settings`, the first 100 do not count.

`ending` is `png`, `jpg`, `webp`, `avif`, `woff2`, or `bin` for each other file. The start of its bytes decides it, and not its name.

The SHA-256 of a version is the one of its list of documents, which has the SHA-256 of each document. The body of a document has the ones of its types and pictures. So two versions with the same SHA-256 have the same content,
as long as nobody finds two texts with the same SHA-256.

### Saved answers

A client can give a write a random key. The commit of the write then also has an entry in the two trees with the feature
`saved_answers`. The feature is a required one: **after the first write with a key, an older program without it cannot open the file**, because it
would not keep the promise to run each write once. The feature stays when all entries are gone.

`client` and `key` are 16 bytes each, and the hash of the request has 32. The first two are the start of a SHA-256. The hash of the
request is an HMAC-SHA256 with the random key as its secret, so somebody with only the file cannot test guesses of a request. The file has no token
and no key. The time is a big-endian u64, in microseconds from 1970-01-01.

The answer is JSON after the first 40 bytes of the value: the new ids, the counts, the number of the change, and if the server
added values. It has no value of a record. The ids are runs of the number of the collection in the catalog, the first id and the count. A purge
of a record puts 0 in the place of its id.

In a file with the feature `changed_schema`, the answer also has `collections`: the numbers of the collections whose records the client changed, each one
time and in their order. So the rights for a repeated answer do not depend on a name. An answer from before the first rename does not have it, and a
program then finds the collection through the old names. When two collections had the name, it gives no answer to a client with a role. The member in a file
without the feature is damage.

An entry lives for 70 minutes, and `honk serve` promises 60 to its clients. The 70 minutes must be over by two clocks: the one of the computer, and
one of the program that cannot jump. The second one counts from the write, or from the start of the program for an entry that was in the file then. It is not in the
file. An entry from before the start of the program also ends when it is older than 7 days by the clock of the computer, because a program can always run for less than
70 minutes. So a clock that jumps forward ends an entry early only when the program started again after the write, and the entry then looks older than 7 days. Each new entry removes at most 8 that are too old. One
client can have 200,000 entries, and then its next write with a key fails.

A purge reads all answers. When one of them is not valid, the purge fails with an error about a damaged file and changes nothing, because the answer can have the
id of the record. A write with the same key fails too, because it could run a second time. Other writes work. What helps depends on the damage:

- The time at the start of the answer is still the time in the other tree: the entry goes away as an old one. This happens in a write with a key after the 70 minutes,
  or in a later one when more than 8 entries are old. Then the purge works again.
- The time is wrong too, or the entry in the other tree is missing: nothing removes the answer, and purges fail in this file for ever.

A page with a wrong checksum is another case: each read of it fails, and no write repairs it. `honk check` finds all of these.

While an answer is damaged, queries, `honk export` and writes without a key work. `honk backup` and `honk upgrade` do not: they check the new copy
and refuse it. There are two ways out:

- Restore a good copy, and purge in it.
- Export each collection, and import it into a new database. An export does not have the history, the bytes of files, the rules, the triggers, the schedules
  and the roles.

**When you must erase data, this is not enough.** The damaged file and its backups still have that data. They can also be the only place of newer data, so
[delete nothing yet](backup.md#erase-a-record-when-the-file-is-damaged). [Erase a record from a damaged file](erase.md)
has all steps, with the commands.

The new database can lack newer data and attached files, records that you erased earlier can be in it again, and other
records can hold copies of the value. Check all three before you delete a file. Then follow
[After a purge or a deleted history](after-purge.md) with the new database, up to the check of the new backup. After a
later purge, begin again with the upgrade.

Go on only when `honk check` finds no damage in the new database and in its new backup, and somebody has checked the
data. Then delete:

- the damaged file and each copy of it, also the one that `honk restore --replace` keeps as `.before-restore`
- the files `.before-upgrade` and `.before-repair` beside the damaged file and beside the new database. A second repair adds a number: `.before-repair-2`
- files that end in `.partial`, `.upgrade` or `.restore`, which a command leaves when the computer stops during its work
- all backups that have the record, in each place where you keep them, also the backup that you restored from, and the exported files.
  Keep the new backup from after the upgrade.

### Index keys

The byte order of a key is the order of the values. A key starts with 0 for null, or with 1
and then the value:

- int, decimal, money, date, timestamp: big-endian with the sign bit inverted (8, 16, 16, 4, 8 bytes).
- float: big-endian bits; a negative number has all bits inverted, others only the sign bit.
- choice: its position in the list from 0, as 2 bytes. A list with a new order builds the index again.
- bool: one byte. string: the bytes, with `00` written as `00 FF`, and `00 00` at the end.
