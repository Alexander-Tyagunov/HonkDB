# Parallel use and crashes

What happens when several people and programs read and write at the same time, and when a computer stops in the middle
of a write.

## One file on one computer

A database is one file, and one program has it open. For many programs, that one program is
[the server](server.md). There is no second copy that takes over: when the computer or the server stops, nobody can
read or write until it runs again. A lost disk loses everything since the last [backup](backup.md).

The CAP theorem is about a database on several computers. When their network breaks, such a database must refuse some
requests or give answers that can be old. LobsterDB has one computer, so it never has to choose between two copies.

## What a reader sees during a write

A query reads the database as it was after the last complete write. This state is a snapshot, and it stays the same
until the query ends. So a query never sees half of a write, and it can run while a write runs. A write does not need to
wait for the end of a query either.

On the server, all requests share the memory and a number of places. So a query can wait when many other requests are
there. For example, on a server with 256 MB of memory, many waiting writes of agents can use all the memory for
requests. The query then waits for a part of it. If it gets none in 10 s, the status is 503.

On the server, a snapshot is for one request. Two queries, one after the other, can have different answers when
somebody writes between them.

## Two writes at the same time

Writes run one after the other, and each one sees the result of those before it. All changes in the list of one
[write](server.md#writes) are saved, or none.

The server can save several waiting writes in one step on the disk. If a rule refuses one of them, the others are still
saved. Up to 128 writes can wait in this way or run. Another one waits for a place for 10 s and then gets the status
503, which means that nothing was saved. One token gets only a part of these places.

In the terms of databases, one request is a serializable transaction. This follows from the one writer and the snapshot
for each request. No transaction can have two requests in it, so the next section is about a program that reads first
and writes later.

[Release-ready](release-ready.md#6-speed) has a measurement with 100 clients that write (line P5), with its conditions.

## Two people change the same record

Anna and Ben read the same bill. Anna saves a new status, and then Ben saves another one. An update changes only the
fields that it has, so:

- when they change different fields, both changes stay;
- when they change the same field, the later write wins, and Ben gets no error. The
  [history](server.md#history-and-undo) shows both changes, if the database keeps one.

**`expected` prevents this. It is a draft, so its form can still change.** An `update` or a `delete` can have
`expected`, with the values that the program read before:

```json
{"changes": [
  {"op": "update", "collection": "bills", "id": "7",
   "expected": {"status": "sent", "total": "24.50"}, "record": {"status": "paid"}}
]}
```

If one of these values is different now, the server saves nothing of the request and answers `409 record_changed`. Then
read the record again and decide. `expected` works in `/v1/write` and in the tool `write` of
[an agent](mcp.md#change-a-record-only-when-it-is-still-the-same), and not in `/v1/load`.
[The contract](api/README.md#a-change-only-when-the-record-is-still-the-same) has all rules.

The clients for [JavaScript and TypeScript](sdk/javascript.md#change-a-record-without-a-lost-change),
[Python](sdk/python.md#change-a-record-without-a-lost-change), [Go](sdk/go.md#change-a-record-without-a-lost-change),
[Java](sdk/java.md#change-a-record-without-a-lost-change) and [Rust](sdk/rust.md#change-a-record-without-a-lost-change)
have `edit` (`Edit` in Go), which does these steps for you: it reads, runs your function and writes with `expected`.
When one of the fields changed in the meantime, it starts again, with at most 5 runs in total.

A file in a record has the same protection. `PUT /v1/file` compares the SHA-256 of the old file when the request asks for it: see
[Replace only the file that you read](api/README.md#replace-only-the-file-that-you-read).

This request is an example of the form. The demo shop has no collection `bills`, and no test runs this exact text. Tests
send similar requests to the server, one after the other.

## A second program on the same file

It gets the error `the database is open in another process` at once, and does not wait. This is also so for a program
that only wants to read. While the server runs, use the server, and not the app or a command with the file. See
[Problems](problems.md#the-file-does-not-open).

## When a write is safe

The server answers a write with the status 200 after the data is on the disk. On macOS, LobsterDB asks the disk to empty
its own memory too (`F_FULLFSYNC`). The settings have no faster and less safe mode.

After a crash or a power cut, the file has the last write or the one before it, always complete. A write that got its
200 is there. This is true only for a disk that really saves the data when the system asks for it. The tests stop the
writing program, and simulate a power cut after each step of a write: see
[Release-ready](release-ready.md#1-durability-and-crash-recovery). [The file format](format.md#commit) has the steps.

## A write without an answer

When the connection breaks before the answer, the write can be saved or not. There are two safe ways to continue:

- **With a key.** Send the write with the header `Idempotency-Key` and a new random value. When no answer comes, send
  the same bytes with the same key and the same token again. The server saves the write only once, also when it started
  again in between. A repeated answer has the header `Lobster-Replayed: yes`.
- **Without a key.** Look at the data before you send the write again.

A key works for `/v1/write` and `/v1/load`, and not for `/mcp` or `/v1/file`. `GET /v1/info` has the time that a
key lives in `idempotency`, which is one hour. Stop well before its end, because later the same request is a new write.
When the clock of the server's computer jumps forward, the keys of all writes since the start of the server still live
for this time. A key can end earlier only when the server starts again after the write, and the clock jumps forward by
about 7 days or more in total, before or after that start.

An error of the second try tells only about the second try: the first one can be saved. A database that you restored
from a backup does not have the later keys, so a repeated write can be saved a second time there.

**After the first write with a key, LobsterDB 0.1.0 cannot open the database any more.** See
[Before you use a newer version](backup.md#before-you-use-a-newer-version). The contract has
[all rules for the key](api/README.md#the-key-for-a-safe-write), and the server page has
[the meaning of each status](server.md#writes).

## Long reads and the size of the file

A write puts changed data in a new place in the file. The old place is free again when no query needs it. So a very long
query, or an export to a slow client, keeps old data, and the file can grow during that time. Later writes use the free
places again, but the file does not become smaller. While no program has it open, `lobster upgrade` writes the database
again without the free places, see [Commands](commands.md#keep-it-safe). The earlier file stays beside it.

The server stops long queries and exports, see [its limits](server.md#limits). For your own alarm,
[the metric](server.md#watch-it) `lobster_oldest_snapshot_commits` shows how old the oldest snapshot is.

## Where to put the file

- Use a disk in the computer, or a block volume of a cloud. Don't put the file on a network drive, because a lock or a
  sync can fail there without an error.
- Don't put it in a folder that another program copies while the database is open, such as a folder of iCloud or
  Dropbox. Such a copy can have one half of a change.
- Make copies with [`lobster backup`](backup.md#make-a-copy), or with [the server](server.md#backups) while it runs.
  Then move the finished copy to another place.
