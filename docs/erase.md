# Erase a record from a damaged file

A damaged file can refuse `lobster purge`. Then nothing was purged, and the newest data can be only in this file.

**If you can, keep the damaged file until somebody has checked the new database for some days.** Keep it locked away, on
an encrypted disk. When you must erase the data at once, follow all steps in their order. Delete no database and no
backup before step 11.

**Run `lobster upgrade` after the last purge, and make the backup only after it.** Do the same after
`lobster history --keep none`, and after you remove or replace an attached file. Step 9 has the commands.

`lobster check shop.lobster` says if the file is damaged. If it finds no damage, and you did not restore a backup in
place of a damaged file, follow [After a purge or a deleted history](after-purge.md) instead.

If you used `lobster restore --replace`, the damaged file is now `shop.lobster.before-restore`, and it can be the only
place of newer data. Do not delete it. The steps below are for a damaged file that still has its first name.
[After a restore in place of the damaged file](#after-a-restore-in-place-of-the-damaged-file) says what to do first.

The examples use these names, and the record is number 7 of `customers`:

| File | Name | After step 10 |
| --- | --- | --- |
| The damaged file | `shop.lobster` | `shop-damaged.lobster` |
| The last good backup | `shop-copy.lobster` | the same |
| The new database | `restored.lobster` | `shop.lobster` |
| The backup of the new database | `shop-new.lobster`, from step 9 | the same |

When a database is encrypted, each command also needs its `--key-file` or `--password-file`.

Some steps say what a trial covered. The trials ran with invented data and with builds of 0.2.0 from before its release.

## After a restore in place of the damaged file

Leave this part out if you did not use `lobster restore --replace`. First stop all writes, as in step 1.

**Did a person or a program write to the database after the restore,** or did a scheduled action run? A purge,
`lobster history --keep none`, `lobster upgrade` and a backup do not count. If yes, both files can have newer data. The
steps below cannot join them: a new record in one file can have the same id as another record in the other file, and
the import of step 6 would replace it. Do not delete either file, and do not go on. Do the same when you are not sure.

If nothing wrote to it, the restored file is the new database of these steps. Give it that name first:

```bash
mv -n shop.lobster restored.lobster
```

When the new name is in use, `mv -n` changes nothing and can end without an error. So check that the old name is gone.
If the old name is still there: Stop, and choose another new name. Use that name in all steps in place of
`restored.lobster`. Only when the old name is gone, give the damaged file its first name:

```bash
mv -n shop.lobster.before-restore shop.lobster
```

Check again that the old name is gone. If it is still there, stop: another file has the name `shop.lobster`. Then check
which file is which. The first command must find the damage, and the second one must say `no damage`:

```bash
lobster check shop.lobster
```

```bash
lobster check restored.lobster
```

If not, stop and delete nothing. If yes, do all steps below, but leave out step 3, because you have the new database
already. If you purged the record before, do step 5 again: a second purge gives no error. Only when the history was
removed after the first purge, LobsterDB says that there is no such record. Then go on with step 6. A trial ran this way
with a record that was purged before, and with its history still there.

## 1. Stop all writes

Stop the server, the app, the agents and all programs that use `shop.lobster`. From now on, nobody may write to it: you
delete this file at the end, and a later change would be lost with it. Also turn off what starts them again, for example
a service of the computer.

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
Find the records that have a file, and save each file that is new or changed since the last good backup. If you do not
know which ones changed, or have no good backup, save all:

```bash
lobster query shop.lobster 'bills | where scan != null | select id, scan'
```

Keep the answer of this query for each file field. Step 7 needs it.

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

**With a good backup**, restore it under a new name. The new database has the encryption of the backup:

```bash
lobster restore shop-copy.lobster restored.lobster
```

**Without a good backup**, make an empty database. It is not encrypted, unless you give it a key file or a password, see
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

**Scheduled actions.** The new database does not know which actions ran after the backup was made. At its first start,
the server would run a missed one again. Show and save them, and remove each one:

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

Nobody has run the steps in the app, or the server with a missed action, in a trial.

## 5. Purge the record

LobsterDB refuses this while another record links to it. Change these links first.

```bash
lobster purge restored.lobster customers 7
```

Until the upgrade of step 9, use the new database only for these steps, and make no copy and no backup of it.

## 6. Import the newer data

**First compare the collections.** Show those of the new database, and compare them with the text from step 2:

```bash
lobster describe restored.lobster
```

- **A collection is missing**, because somebody made it after the last good backup. Make it now in the app, with the
  same fields and types, and an automatic number as **Text**. If the import makes the collection, whole numbers,
  decimals, amounts and links become texts. The import gives no warning, but it prints the new collection with the type
  of each field. Compare these types with the text from step 2, and look for `string` in place of another type.
- **A field has another type**, for example an amount that was a decimal number. Change it now in the app, under
  **Rules**.
- **A field is missing**, because somebody added it after the last good backup. Look at its line in the text from
  step 2. When the line has `:=`, it is a computed field: add it in the app, under **Rules**, **Computed fields**. Add
  any other field with a command, with the same type and rules:

  ```bash
  lobster field add restored.lobster customers phone string
  ```

  The records that are there get null in the new field, and the import brings the values from the export. Put a type
  with a space between quotes, such as `'money EUR'`. Add `--unique`, `--indexed` or `--default VALUE` when the line has
  this rule. LobsterDB refuses `--required` here, because the records have no value yet: set this rule in step 8. Add an
  automatic number as `string`. When a role can use the collection, the command asks first. Step 8 compares the roles.

  A default can also be an expression, such as `= issued + 14` in the line `due: date = issued + 14`. `--default` cannot
  set it, because it takes only a value, or `today()` for a date and `now()` for a timestamp. Add the field without a
  default, and set the expression in step 8.
- **Many collections or fields are different.** Then the backup can be of another database. Stop, and look for the
  correct backup.

In a trial, this comparison found a missing collection, and the tool `write` made it. A trial also added two missing
fields with the command. Nobody has tried the options `--unique`, `--indexed` and `--default`, a field with another type
or a missing computed field in a trial.

Then import one collection at a time. Begin with the collections that others link to:

```bash
lobster import restored.lobster customers.jsonl --into customers --update-by id
```

Each record keeps its id, so links stay correct. For this, the export must have its column `id`.

- An import of these exports cannot write attached files, because an export has only their description. It cannot write
  computed fields either. The database calculates them again. With `--update-by`, an empty cell for a record that has a
  file also stops the import. So leave the file fields and the computed fields out of the export with
  `--step 'drop NAME'`.
- LobsterDB refuses an import with a link to a record that does not exist, and saves nothing of it. This can be the
  purged record or a lost one. Empty such links in the export first.
- **If the import asks to add a field, answer `n`.** It then saves nothing. First add the field with its correct type,
  as above, and import again. Never answer `y` for a computed field: it would become a stored field.
- LobsterDB refuses a `json` value with more than 64 lists or objects in each other, which an earlier version could
  save. It then saves nothing of the import. The error has the column, and the number of the record in the export.
  Export the collection again to another file without this record, for example with `where id != 7 and id != 12`. Write
  down its id. The newer data of this record is then only in the damaged file and in the first export, and step 11
  deletes both.

**Compare the numbers in `json` fields.** An import can round a number with many digits in such a field, and gives no
message. An export with `--step` can do this too. So keep the exports, and after the import, export each `json` field
from both databases without `--step`. In both commands, leave out the erased record and the parts that the first one
cannot read, as in step 2:

```bash
lobster export shop.lobster 'notes | select id, data | sort id' --output notes-old.jsonl
```

```bash
lobster export restored.lobster 'notes | select id, data | sort id' --output notes-new.jsonl
```

```bash
diff notes-old.jsonl notes-new.jsonl
```

`1.50` and `1.5` are the same value. If another number is different, write the complete value of the field again, with
the digits from `notes-old.jsonl`. Save the change in a file, for example `notes.json`:

```json
{"changes": [{"op": "update", "collection": "notes", "id": "12", "record": {"data": {"size": 0.12345678901234567890}}}]}
```

```bash
lobster schema apply restored.lobster --file notes.json
```

This command keeps all digits. The tool `write` does too, but an agent can make a mistake when it copies a number. Both
refuse a number with more than 1,000 digits, or with an exponent outside -400 to 400. To keep its digits, write it as a
text, in quotes.

The import does one of three things with a number that it cannot keep:

- It rounds a number with too many digits.
- It makes 0 from a number that is very close to 0, such as `1e-500`.
- It refuses the file when a number is too large, such as `1e500`. The limit is about 1.8e308. The error is
  `number out of range`, with the line in the file. Make a copy of the export, write this number as a text in the copy,
  in quotes, and import the copy. Nobody has tried the import of such a copy in a trial.

Export the new database again to another file, and compare again. **Do not delete the damaged file while a number is
different,** unless you accept this. In step 11, also delete the files of this comparison and `notes.json`.

Then put each saved file back, before the triggers run again. The database uses the name on the disk. Add `--name` when
the file had another one:

```bash
lobster file put restored.lobster bills 12 scan bill-12.pdf
```

## 7. Remove what came back, and copies of the value

**Records that you deleted after the last good backup are there again.** To find them, compare the ids in the new
database with the ids in the exports:

```bash
lobster export restored.lobster 'customers | select id | sort id' --output new-ids.csv
```

An id that only the new database has is a deleted record, or one that the damage made unreadable. Compare it with the
ids that you wrote down in step 2. Delete each deleted record again. **If you had erased it with `lobster purge`, purge
it again now.** Otherwise it is also in the new backup.

An unreadable record can also be one that you had deleted or erased, and the damaged file cannot tell you. So check each
of these ids by hand, for example with your notes or with the person that the record is about.

**Attached files that you removed after the last good backup are there again too.** Run the query from step 2 in the
new database, for each file field, and compare the two answers:

```bash
lobster query restored.lobster 'bills | where scan != null | select id, scan'
```

A file that only the new database has was removed, or its record is one of the unreadable ones. Remove it again in the
app, or with the tool `write`:

```json
{"changes": [{"op": "update", "collection": "bills", "id": "12", "record": {"scan": null}}]}
```

The history still has the removed file, and also the old version of a file that you replaced in step 6. If such a file
must be erased, there are two ways:

- Remove the complete history, as at the end of this step.
- First save each other file of this record from the new database with `lobster file get`. Then export the record
  without its file fields, purge it, and import it as in step 6. Put its other files back, and compare them with the
  saved ones. LobsterDB refuses the purge while another record links to it. A trial did this with a record that had two
  files.

The content goes only when no record and no history uses it, so also look for the same file in other records.
Parts of it can remain in the database until step 9. Trials erased a removed file in both ways. Nobody has tried it with
the old version of a replaced file, or with the same file in two records.

**The erased value can also be in other records**, for example when a trigger copied it. Look for it in each text field
of each collection:

```bash
lobster query restored.lobster 'orders | where note contains "Ada Miller"'
```

Purge each record that has it. An update is not enough, because the history keeps the old value. Also look for other
ways to write the value.

**A query of the present records does not search in these places,** so look at them yourself:

- **The content of attached files, and `json` fields.**
- **The names of attached files,** such as `ada-miller.pdf`. The query for the file fields above shows them. Remove such
  a file, or save it again with another `--name`. The history still has the old name.
- **The history of other records.** A record can have had the value earlier, and then only its history shows it, for
  example `lobster history restored.lobster orders 12`.
- **The reasons of changes.** A purge keeps the lines of the log, with who made a change and why. This command shows
  the last 1000 lines at most, so an older reason can be there without being shown:

  ```bash
  lobster history restored.lobster --limit 1000
  ```

- **The rules:** roles, triggers, scheduled actions, checks, default values, computed fields and lists of choices.
  Search the text of `lobster describe`, `lobster role`, `lobster trigger` and `lobster schedule`. Also search the
  texts that you saved in steps 2 and 4, because step 8 uses them again.

**Only `--keep none` makes sure that no earlier value is left** in the history and in the reasons. It removes the
complete history, and nobody can undo an earlier change after it. Do this as the last part of this step:

```bash
lobster history restored.lobster --keep none
```

`lobster history restored.lobster --keep 90` starts a new history. In a trial, `--keep none` and the upgrade of
step 9 erased a value from the reason of a change and from the name of a removed file. Nobody has tried a file that is
saved again with another name, or a value in a rule.

## 8. Start the rules again

Keep this order: first the numbers, then the triggers. A trigger that runs already would act on the "void" record.

**Automatic numbers.** After a new start, the next number comes after the highest one in the records of this year or
month. When the record with the highest number is gone, the program would use that number again. To prevent this, add a
record with the highest number ever used while the field is still **Text**, for example with the status "void".

Then change the type back to **Automatic number** in the app, with the same text as before. Or use the tool `write`:

```json
{"changes": [{"op": "set_numbers", "collection": "bills", "field": "number", "auto": "INV-{year}-{0000}"}]}
```

This reads all records of the collection. One request of the tool can read at most 128 MiB of records, and take at most
30 seconds. When it refuses a larger collection, use the app. Or stop the agent, save the same JSON in a file, and run
this command, which does not have these limits:

```bash
lobster schema apply restored.lobster --file numbers.json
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

**Other rules** that you changed after the last good backup are old too. Compare `lobster describe restored.lobster`
with the text from step 2.

Set a default that is an expression in the app, under **Rules**, with `=` before it. Or save this JSON in a file, and
use `lobster schema apply` as above. It replaces all rules of the field. When the field is required or unique, also write
`"required": true` or `"unique": true`:

```json
{"changes": [{"op": "set_rules", "collection": "bills", "field": "due", "default_expression": "issued + 14"}]}
```

Nobody has set such a default, or run the steps in the app, in a trial.

## 9. Write the file again and check it

After a purge, parts of removed values can remain in the file until `lobster upgrade` writes a new one. Run it when
steps 5 to 8 are complete:

```bash
lobster upgrade restored.lobster
```

```bash
lobster check restored.lobster
```

The check reads the complete file, but it cannot know what is missing. So look at the data yourself:

- Compare the number of records, and look for the newest ones.
- Get each file from step 2 out of the new database, and compare it with the saved one.
- Look for the erased value one more time, as in step 7.

**If you must correct a record or a file,** make no backup yet. Correct it, and then do points 5 and 6 of the next list.

**If you still find the value,** make no backup yet:

1. Remove the triggers and stop the automatic numbers, as in step 4. LobsterDB does not purge a record with a running
   number, and a trigger would act on the changes that follow.
2. Remove the value as in step 7: purge each record that has it, and look at the other places too.
3. If you purged the record with the highest number, add the "void" record of step 8 now.
4. Start the numbers again, and only then add the triggers again, as in step 8.
5. Give the file of the first upgrade another name. The next upgrade needs this name and stops when it is in use:

   ```bash
   mv -n restored.lobster.before-upgrade restored-1.lobster.before-upgrade
   ```

   When the new name is in use, `mv -n` changes nothing and can end without an error. So check that the old name is
   gone. If the old name is still there: Stop, and choose another new name.

6. Do this step again from its start. Step 11 deletes both old files.

A trial ran this second upgrade for a value in a bill with an automatic number, and in a copy that a trigger made.

When all is good, make a new backup:

```bash
lobster backup restored.lobster shop-new.lobster
```

**If you purge, remove or replace something after this backup,** also after step 10 or 11, run `lobster upgrade` again,
and make a new backup only after it:

1. Stop all programs that use the database.
2. Give the earlier backup another name. `lobster backup` does not replace a file:

   ```bash
   mv -n shop-new.lobster shop-new-1.lobster
   ```

   Check that the old name is gone. If the old name is still there: Stop, and choose another new name.

3. Do the six points above, with the name that the database has now. If it has no file `.before-upgrade`, leave out
   point 5. The last point also makes the new backup `shop-new.lobster`.
4. Step 11 deletes the earlier backup and all files `.before-upgrade`. If you did step 11 before, do it again for them.

Nobody has tried this after step 10 in a trial.

## 10. Give people access again

**First give the damaged file another name.** If you give the new database the name `shop.lobster` before this, it can
replace the damaged file, and step 11 would then delete the new database. The option `-n` never replaces a file.
When the new name is in use, `mv -n` changes nothing and can end without an error. So check after each `mv` that the old
name is gone. If the old name is still there: Stop, and choose another new name.

```bash
mv -n shop.lobster shop-damaged.lobster
```

Files such as `shop.lobster.before-upgrade` belong to the damaged file. Rename them too, for example to
`shop-damaged.lobster.before-upgrade`. Then the new database can get the old name:

```bash
mv -n restored.lobster shop.lobster
```

Check which file is which. The first command must find the damage, and the second one must say `no damage`:

```bash
lobster check shop-damaged.lobster
```

```bash
lobster check shop.lobster
```

The server, `lobster mcp` and your scripts open the file by the name that you gave them. With the old name, they need no
change. With another name, change it in the service, in the settings of each agent and in each script.

Look at the scheduled actions before the first start of the server. An action whose planned time passed since step 8
runs at this start:

```bash
lobster schedule shop.lobster
```

If you change or remove one, run `lobster upgrade` and make a new backup again, as at the end of step 9.

The tokens of the server are not in the database, but in a file beside it. Under another name, no old token works.
**When the new file has the old name, the tokens in `shop.lobster.tokens` work again.** So delete that file before you
start the server and make new [tokens](server.md#tokens), or look at the old ones and remove each one that nobody may
use:

```bash
lobster token list shop.lobster
```

```bash
lobster token remove shop.lobster website
```

**The accounts of the web app work again in the same way.** They are in the file `shop.lobster.web-accounts`, and each
one has a token with the same name in `shop.lobster.tokens`. So `lobster token list` also shows the role and the last
day of each account. Look at the accounts, and remove each one that nobody may use. This also removes its token:

```bash
lobster web-account list shop.lobster
```

```bash
lobster web-account remove shop.lobster anna
```

If you deleted the file with the tokens, nobody can sign in with an old account. Remove all old accounts, and make new
ones for the people who need them, see [Accounts](web.md#accounts).

If `lobster web` still runs, stop it before you start the server. It keeps the open sessions only in its memory, so they
end when it stops. When only the server stopped, they can continue.

A trial ran the new names and the checks after them, and listed and removed an old token and old accounts. It also
deleted the file with the tokens: an old account was still in the list, and the command removed it. Nobody has tried to
sign in, to send a request with a token, or to start the server for the first time in a trial.

## 11. Delete the old files

**Do this only when all of the steps before are good. Nobody can undo it.** First check again which file is which:
`lobster check` must find the damage in `shop-damaged.lobster`, and no damage in the database that you use now. The new
backup must have no damage too:

```bash
lobster check shop-new.lobster
```

If not, delete nothing.

**If a collection or some records could not be exported or imported, their newer data is not in the new database.**
Delete the damaged file only if you accept that loss.

**Keep these two:** the new database, which is now `shop.lobster`, and its new backup `shop-new.lobster`. You must
have made this backup after the last `lobster upgrade`, and purged, removed or replaced nothing since. If not, first do
the end of step 9 again.

Then delete these in each place where you keep them:

- the damaged file `shop-damaged.lobster` and each copy of it, also copies that you made for this work
- all old backups that have the record, also `shop-copy.lobster`, the backup that you restored from
- each backup of the new database from before its last upgrade, such as `shop-new-1.lobster`
- the exports, also the ones that you changed, the saved attached files, and the texts from steps 2 and 4
- the files of the comparison in step 6, `notes.json`, `numbers.json` and `new-ids.csv`
- the attached files that you took out of the new database in steps 7 and 9
- the files `.before-upgrade`, `.before-restore` and `.before-repair` beside the old and the new database, also those
  with a new name from step 9 or 10. The file of the new database is still `restored.lobster.before-upgrade`.
  An upgrade after step 10 makes `shop.lobster.before-upgrade`.
  [Saved answers](format.md#saved-answers) has the complete list of such files
- files that somebody made with a spreadsheet program from an export, and exports that other people made
- Time Machine and other snapshots of the disk
- synchronised folders, with their trash and their old versions
- older versions of a file in cloud storage
- the history of your shell, if you wrote the value in a command
