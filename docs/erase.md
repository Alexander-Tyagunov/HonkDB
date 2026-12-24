# Erase a record from a damaged file

A damaged file can refuse `lobster purge`. Then nothing was purged, and the newest data can be only in this file.

**If you can, keep the damaged file until somebody has checked the new database for some days.** Keep it locked away, on
an encrypted disk. When you must erase the data at once, follow all steps in their order. Delete nothing before step 11.

In the examples, the damaged file is `shop.lobster`, the last good copy is `shop-copy.lobster`, and the record is number
7 of `customers`. When a database is encrypted, each command also needs its `--key-file` or `--password-file`.

## 1. Stop all writes

Stop the server, the app, the agents and all programs that use `shop.lobster`. From now on, nobody may write to it: you
delete this file at the end, and a later change would be lost with it.

Until step 10, use the new database only for these steps. Do not start `lobster serve` with it.

## 2. Save the newer data

Export each collection from the damaged file, without the record:

```bash
lobster export shop.lobster 'customers | where id != 7' --output customers.jsonl
```

When the command cannot read a part, it stops with an error and leaves no file. Then try the records before and after
the damage, for example with `where id < 5000 and id != 7`. Write down which ids are missing.

**If a collection cannot be exported at all, its newer data is only in the damaged file.** Then do not delete that file,
unless you accept the loss. The same is true when the file does not open.

An export does not have the content of attached files, and `lobster check` cannot tell you later that one is missing.
Find the records that have a file, and save each file that is new or changed since the last good copy. If you do not
know which ones changed, or have no good copy, save all:

```bash
lobster query shop.lobster 'bills | where scan != null | select id, scan'
```

```bash
lobster file get shop.lobster bills 12 scan bill-12.pdf
```

An export also has no history, rules, triggers, scheduled actions and roles. Save the text that these commands print.
The first one shows the fields with their types, and the rules:

```bash
lobster describe shop.lobster
```

```bash
lobster role shop.lobster
```

The exports and the saved files are not encrypted, also when the database is.

## 3. Make the new database

**With a good copy**, restore it under a new name. It has the encryption of the copy:

```bash
lobster restore shop-copy.lobster restored.lobster
```

**Without a good copy**, make a new database. It is not encrypted, unless you give it a key file or a password, see
[Encryption](encryption.md#use-it):

```bash
lobster new restored.lobster --key-file lobster.key
```

Then make each collection in the app, with the fields and types from the text that you saved. Make an automatic number
as **Text** for now. Without this, a JSON import makes texts of whole numbers, decimals, amounts and links, see
[Export](import.md#export). Set the other rules too, but no triggers and scheduled actions yet. Go on with step 6.

If neither is possible, stop here and delete nothing.

## 4. Stop triggers, scheduled actions and numbers

**Triggers.** The exports already have the results of the triggers, so a trigger would do its work twice. Show all
triggers, and save this text:

```bash
lobster trigger restored.lobster
```

Each line has the collection, the name, a colon and the rule. Remove each trigger:

```bash
lobster trigger restored.lobster orders pay --remove
```

**Scheduled actions.** The restored copy does not know which actions ran after it was made. At its first start, the
server would run a missed one again. Show and save them, and remove each one:

```bash
lobster schedule restored.lobster
```

```bash
lobster schedule restored.lobster late --remove
```

**Automatic numbers.** Open the database in the app. For each field with automatic numbers, look under **Rules**,
**Fields**, and write down the text in **Numbers look like**. Then change the type from **Automatic number** to
**Text**, save the rules, and close the app. An agent with `lobster mcp restored.lobster --allow-writes` can do the same
with the tool `write`:

```json
{"changes": [{"op": "set_numbers", "collection": "bills", "field": "number"}]}
```

## 5. Purge the record

LobsterDB refuses this while another record links to it. Change these links first.

```bash
lobster purge restored.lobster customers 7
```

## 6. Import the newer data

Import one collection at a time. Begin with the collections that others link to:

```bash
lobster import restored.lobster customers.jsonl --into customers --update-by id
```

Each record keeps its id, so links stay correct. For this, the export must have its column `id`.

- An import cannot write attached files and computed fields. Leave them out of the export with `--step 'drop NAME'`.
- LobsterDB refuses an import with a link to a record that does not exist, and saves nothing of it. This can be the
  purged record or a lost one. Empty such links in the export first.

Then put each saved file back, before the triggers run again. The database uses the name on the disk. Add `--name` when
the file had another one:

```bash
lobster file put restored.lobster bills 12 scan bill-12.pdf
```

## 7. Remove what came back, and copies of the value

**Records that you deleted after the last good copy are there again.** To find them, compare the ids in the new database
with the ids in the exports:

```bash
lobster export restored.lobster 'customers | select id | sort id' --output new-ids.csv
```

An id that only the new database has is a deleted record, or one that the damage made unreadable. Compare it with the
ids that you wrote down in step 2. Delete each deleted record again. **If you had erased it with `lobster purge`, purge
it again now.** Otherwise it is also in the new backup.

**The erased value can also be in other records**, for example when a trigger copied it. Look for it in each text field
of each collection:

```bash
lobster query restored.lobster 'orders | where note contains "Ada Miller"'
```

A query does not search in attached files and `json` fields: look at these yourself. Also look for other ways to write
the value.

Purge each record that has it. An update is not enough, because the history keeps the old value. A record can also have
had the value earlier, and then only its history shows it:

```bash
lobster history restored.lobster orders 12
```

If you do not need the history, `lobster history restored.lobster --keep none` removes all of it. Then nobody can undo
an earlier change. `--keep 90` starts a new history.

## 8. Start the rules again

**Automatic numbers.** After a new start, the next number comes after the highest one in the records of this year or
month. When the record with the highest number is gone, the program would use that number again. To prevent this, add a
record with the highest number ever used while the field is still **Text**, for example with the status "void".

Then change the type back to **Automatic number** in the app, with the same text as before. Or use the tool `write`:

```json
{"changes": [{"op": "set_numbers", "collection": "bills", "field": "number", "auto": "INV-{year}-{0000}"}]}
```

**Triggers.** Add them in the order of the saved text. Put the rule, without the part before it, between single quotes.
If the rule itself has a single quote, write `'\''` in its place:

```bash
lobster trigger restored.lobster orders pay 'on update when status = "paid" do insert payments { order: id }'
```

**Scheduled actions.** Add them in the same way. An action then waits for its next planned time:

```bash
lobster schedule restored.lobster late 'every day at 09:00 do delete drafts where done'
```

**Roles.** Compare each role with the text from step 2 before you give anyone access. An older role can permit more, and
a role that you removed is there again. Set a role again, or remove it:

```bash
lobster role restored.lobster sales 'read orders'
```

```bash
lobster role restored.lobster guest --remove
```

**Other rules** that you changed after the last good copy are old too. Compare `lobster describe restored.lobster` with
the text from step 2.

## 9. Write the file again and check it

After a purge, free pages can still have the data. The upgrade writes a file without them:

```bash
lobster upgrade restored.lobster
```

```bash
lobster check restored.lobster
```

The check reads the complete file, but it cannot know what is missing. So look at the data yourself:

- Compare the number of records, and look for the newest ones.
- Get each file from step 2 out of the new database, and compare it with the saved one.
- Look for the erased value one more time.

When all is good, make a new backup:

```bash
lobster backup restored.lobster shop-new.lobster
```

## 10. Give people access again

Look at the scheduled actions before the first start of the server. An action whose planned time passed since step 8
runs at this start:

```bash
lobster schedule restored.lobster
```

The tokens of the server are not in the database, but in a file beside it. Under the new name, no old token works.
**When the new file gets the old name, the tokens in `shop.lobster.tokens` work again.** So delete that file first and
make new [tokens](server.md#tokens), or look at the old ones and remove each one that nobody may use:

```bash
lobster token list shop.lobster
```

```bash
lobster token remove shop.lobster website
```

## 11. Delete the old files

**Do this only when all of the steps before are good. Nobody can undo it.** Delete these in each place where you keep
them:

- the damaged file and each copy of it, also copies that you made for this work
- all old backups that have the record, also the good copy from step 3
- the exports, also the ones that you changed, the saved attached files, and the texts from step 2
- the files `.before-upgrade`, `.before-restore` and `.before-repair` beside the old and the new database.
  [Saved answers](format.md#saved-answers) has the complete list of such files
- files that somebody made with a spreadsheet program from an export, and exports that other people made
- Time Machine and other snapshots of the disk
- synchronised folders, with their trash and their old versions
- older versions of a file in cloud storage
- the history of your shell, if you wrote the value in a command
