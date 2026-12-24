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
[a script for each hour](deploy.md#4-back-up-each-hour).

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

A damaged file can refuse `lobster purge`. Then nothing was purged. The newest data can be only in this file, so **do
not delete anything before step 8**. Until step 7 is done, use the new database only for these steps, and do not start
`lobster serve` with it. The server would run its scheduled actions. In this example, the record is number 7 of
`customers`.

1. **Export each collection from the damaged file**, without the record:

   ```bash
   lobster export shop.lobster 'customers | where id != 7' --output customers.jsonl
   ```

   The exports can be incomplete. When the command cannot read a part, it stops with an error and leaves no file. Then
   try the records before and after the damage, for example with `where id < 5000 and id != 7`. When the file does not
   open, no export is possible. An export never has the history, the content of files, the rules, the triggers, the
   schedules and the roles. It is not encrypted, also when the database is.
2. **Restore the last good copy under a new name:**

   ```bash
   lobster restore shop-copy.lobster restored.lobster
   ```

   Without a good copy, make a new database with `lobster new restored.lobster`. Empty the links to lost records in the
   exports, and [import](import.md) them. Set the rules again, and go on with step 7. If this is not possible either,
   stop here and delete nothing.
3. **Stop the triggers and the automatic numbers.** The exports already have the results of the triggers, so a trigger
   would do its work twice. Show all triggers, and save this text:

   ```bash
   lobster trigger restored.lobster
   ```

   Each line has the collection, the name, a colon and the rule. Remove each trigger:

   ```bash
   lobster trigger restored.lobster orders pay --remove
   ```

   For each field with automatic numbers, open the database in the app. Under **Rules**, **Fields**, write down the
   text in **Numbers look like**. Then change the type from **Automatic number** to **Text**, save the rules, and close
   the app. An agent with `lobster mcp restored.lobster --allow-writes` can do the same with the tool `write`:

   ```json
   {"changes": [{"op": "set_numbers", "collection": "bills", "field": "number"}]}
   ```
4. **Purge the record.** LobsterDB refuses this while another record links to it. Change these links first.

   ```bash
   lobster purge restored.lobster customers 7
   ```
5. **Import the newer data**, one collection at a time. Begin with the collections that others link to:

   ```bash
   lobster import restored.lobster customers.jsonl --into customers --update-by id
   ```

   Each record keeps its id, so links stay correct. For this, the export must have its column `id`. An import cannot
   write files and computed fields: leave them out of the export with `--step 'drop NAME'`. A record that you deleted
   after the last backup is there again.

   LobsterDB refuses an import with a link to a record that does not exist, and saves nothing of it. This can be the
   purged record, or a lost one that the last backup does not have. Empty such links in the export first.
6. **Start the numbers and the triggers again**, after all imports. In the app, change the type back to **Automatic
   number**, with the same text as before. Or use the tool `write`:

   ```json
   {"changes": [{"op": "set_numbers", "collection": "bills", "field": "number", "auto": "INV-{year}-{0000}"}]}
   ```

   The next number comes after the highest one in the records. In a new year, a template with `{year}` starts again
   at 1. When the purged record or a lost one had the highest number, LobsterDB uses that number again.

   Add the triggers in the order of the saved text. Put the rule, without the part before it, between single quotes. If
   the rule itself has a single quote, write `'\''` in its place:

   ```bash
   lobster trigger restored.lobster orders pay 'on update when status = "paid" do insert payments { order: id }'
   ```
7. **Write the file again, check it, and look at the data:**

   ```bash
   lobster upgrade restored.lobster
   ```

   ```bash
   lobster check restored.lobster
   ```

   After a purge, free pages can still have the data. The upgrade writes a file without them, and the check then reads
   the file that you keep. It cannot know what is missing, so compare the number of records and look for the newest
   ones. Rules that you changed after the last backup are missing too. Then make a new backup:

   ```bash
   lobster backup restored.lobster shop-new.lobster
   ```
8. **Only when all of this is good, delete the old files.** Nobody can undo this. Delete the damaged file and each
   copy of it, the exports, and all old backups that have the record, in each place where you keep them. Also delete
   the backup from step 2, and the files `.before-upgrade`, `.before-restore` and `.before-repair` beside the old and
   the new database. [Saved answers](format.md#saved-answers) has the complete list of files.
