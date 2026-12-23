# File format, version 1

A database is one file. The file is a sequence of 4096-byte pages. All numbers are
little-endian, except in keys. Page `n` starts at byte `n * 4096`.

## Page header (24 bytes)

| Bytes  | Field        | Use                                                          |
|--------|--------------|--------------------------------------------------------------|
| 0..4   | checksum     | CRC32C of the page number (8 bytes) and page bytes 4..4096    |
| 4      | kind         | 1 leaf, 2 branch, 3 overflow, 4 freelist, 5 meta              |
| 5      | reserved     | 0                                                            |
| 6..8   | count        | cells in a tree page, or payload bytes in a chain page        |
| 8..16  | commit       | the commit that wrote the page                               |
| 16..24 | layout       | tree page: `heap_start` u16, `garbage` u16. Chain page: next page u64 |

The page number is part of the checksum. Thus the engine finds a page that the disk
wrote to the wrong place. The engine checks each page when it reads it from the file.

## Meta pages (pages 0 and 1)

After the header: magic `LOBSTER\0`, version u32, catalog root u64, freelist head u64,
page count u64. Commit `t` writes meta page `t % 2`. On open, the valid meta page with
the higher commit number is the current one.

## Commit

1. Write the new pages. Do not change a page that a snapshot can reach.
2. Sync the file (`sync_all`; `F_FULLFSYNC` on macOS).
3. Write the meta page.
4. Sync the file again.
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

- Leaf cell: key length u16, value length u32, key, value. When the top bit of the
  value length is set, the value is a u64 page number of an overflow chain.
- Branch cell: key length u16, child page u64, key. The key is the lower limit of the
  child. The first key of a branch is not used.

A key has a maximum of 1000 bytes. A cell uses a maximum of one quarter of a page;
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
- A tree has a maximum of 32 levels, and a scan never goes back to an earlier key.
- Each page of an overflow chain is full, except the last one.
- Each page number in the freelist is in the file, is not a meta page and occurs one time.
- The schema has valid names, and each link goes to a collection that exists.

## Database layer

`lobster-core` keeps these trees in the store:

| Tree                       | Key                          | Value                        |
|----------------------------|------------------------------|------------------------------|
| `schema`                   | `catalog`                    | the schema as JSON           |
| `schema`                   | `version`                    | u64, changes with the schema |
| `schema`                   | `next_id/<collection>`       | u64, the next free id        |
| `records/<collection>`     | id, 8 bytes, big-endian      | the record                   |
| `index/<collection>/<field>` | value key, then the id     | empty                        |

`<collection>` and `<field>` are positions in the schema, starting at 0.

### Records

A record is one tagged value for each field, in schema order. Tags: 0 null, 1 false, 2 true,
3 int, 4 float, 5 decimal, 6 date, 7 timestamp, 8 string, 9 json. Int, decimal, date and timestamp are
zigzag varints. A float has 8 bytes. Text has a varint length and UTF-8 bytes. A record that
ends early has null in the remaining fields.

- decimal: a count of 10^-9 units. date: days from 1970-01-01.
- timestamp: microseconds from 1970-01-01 in UTC. link: the id of the target, as an int.

### Index keys

The byte order of a key is the order of the values. A key starts with 0 for null, or with 1
and then the value:

- int, decimal, date, timestamp: big-endian with the sign bit inverted (8, 16, 4, 8 bytes).
- float: big-endian bits; a negative number has all bits inverted, others only the sign bit.
- bool: one byte. string: the bytes, with `00` written as `00 FF`, and `00 00` at the end.
