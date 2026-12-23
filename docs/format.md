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

A crash before step 4 ends keeps the previous commit. If step 3 or 4 fails, the result is
unknown. The engine then refuses writes until the file is opened again.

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
