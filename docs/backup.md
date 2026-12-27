# Back up and restore

A disk can fail, and a person can delete the wrong thing. For the second one, the
[history](server.md#history-and-undo) is faster. For all the rest you need a copy in another place.

## Make a copy

```bash
lobster backup shop.lobster shop-copy.lobster
```

The command reads all of the copy again and checks it before it gives it its name. A file with this name is never
replaced, so put the date in it:

```bash
lobster backup shop.lobster shop-2026-12-23.lobster
```

Then move the copy to another disk or another place. **A copy on the same disk does not help when the disk is lost.**

Do not copy the file with other tools while a program uses it: the copy can have one half of a change. While no
program has it open, a normal copy is good.

When a server has the file open, the command cannot use it. The server makes the copy itself, and other people
continue to work: see [the server](server.md#backups). For a machine in a cloud, there is
[a script for each hour](deploy.md#4-back-up-each-hour), also for
[the Debian package](install.md#back-up-each-hour).

## How often

You lose what you wrote after the last copy. Ask how much of that you can write again: for a small shop, each hour is
usual, and for a private list, each week. Keep some old copies too, because a mistake can stay unseen for days.

A copy of 0.9 GB took 8 seconds on a Mac, and a restore took 5 seconds.

## Restore

```bash
lobster restore shop-copy.lobster shop.lobster --replace
```

The command checks the copy before it changes anything. The database of today stays as
`shop.lobster.before-restore`. Delete it when all is well. Without `--replace`, the command makes only a new file.

**Try it one time before you need it**, with another name:

```bash
lobster restore shop-copy.lobster try.lobster
```

```bash
lobster query try.lobster 'orders | agg count()'
```

## Before you use a newer version

**Make a copy first, and keep it until you are sure that you stay with the new version.** A newer version opens the
files of an older one. An older version refuses a file that uses something it does not know, and then only the copy
from before helps. The copy does not have what you wrote after it.

LobsterDB 0.1.0 cannot open a database any more after one of these in 0.2.0:

- **A write with an `Idempotency-Key`.** A program can send such a key to the server, see
  [Parallel use](parallel-use.md#a-write-without-an-answer).
- **A saved rule with an exponent**, such as `1.5e-7` in a trigger, a role, a schedule, a check, a default or a
  calculated field. This stays so when you delete the rule. If you perhaps need 0.1.0 again, write such a number
  without an exponent: `0.00000015`. An exponent in a query that you only run changes nothing in the file.

**After the first rename of a field or a collection, or the first removal of a computed field,** 0.1.0 and also earlier builds of
0.2.0 cannot open the database any more. The number is the same there, so compare the commit in `lobster --version`.

[The change log](../CHANGELOG.md) has the changes of each version.

## What is in a copy

- All data, the history, the files in records, and the rules, triggers and roles.
- **Not** the tokens of the server. They are in a file beside the database. Make new ones on a new machine.
- A copy of an encrypted database is encrypted with the same key. Without this key or password, nobody can read it, so
  keep the key in another place than the copies: see [encryption](encryption.md).

## When a file is damaged

`lobster check shop.lobster` reads the complete file and says what is wrong. When it finds damage, use the last good
copy, and check your disk. To save newer data, first try `lobster export shop.lobster orders --output orders.jsonl`
for each collection: a collection without damage can still be read.

### Erase a record when the file is damaged

A damaged file can refuse `lobster purge`. Then nothing was purged. **Delete nothing yet**, because newer data can be
only in the damaged file.

- Restore the last good copy under a new name, and purge the record there. Then follow
  [After a purge or a deleted history](after-purge.md) up to the check of the new backup. Do not do its last step yet,
  which deletes the older copies.
- Keep the damaged file until somebody has checked the new database for some days. Keep it encrypted and locked away.

The damaged file and older backups still have the record. [Saved answers](format.md#saved-answers) says when you can
delete them, and which other files have it. [Erase a record from a damaged file](erase.md) has all steps in their order,
with the commands.
