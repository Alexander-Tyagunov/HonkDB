# Erase data for ever

A deleted record stays in the history, so that you can take the delete back. When a law or a person asks you to erase
data, use a purge. **After every purge, do these three steps in this order: run `lobster upgrade`, make a new backup, and
delete the older copies.** The older copies include the `.before-upgrade` file and all backups from before the upgrade.

## Steps

Stop the server and the app first, because no other program can use the database during these commands.

1. Purge the record. This also removes all its earlier values. Nobody can undo it:

   ```bash
   lobster purge shop.lobster customers 7
   ```

   Repeat this for each record. To remove the complete history in place of single records, use
   `lobster history shop.lobster --keep none`.

2. Write the file again. Until this step, parts of removed values can remain in the file, in free pages and in pages in
   use, for example in an index. A backup that you make before this step can have them too:

   ```bash
   lobster upgrade shop.lobster
   ```

3. Check the new file. Go on only when it has no damage:

   ```bash
   lobster check shop.lobster
   ```

4. Make a new backup:

   ```bash
   lobster backup shop.lobster shop-after-purge.lobster
   ```

5. Delete the copies from before. They still have the data:

   - `shop.lobster.before-upgrade`, and the files `.before-restore` and `.before-repair` beside the database
   - all backups that you made before step 2, also one from after the purge, in each place where you keep them
   - exports and files that you imported, when they have the data

A server can do step 1 with the operation `purge` in [`/v1/write`](server.md#history-and-undo). Then stop it for the
other steps. The output of `lobster purge` and the answer to this operation name them: "Parts of removed values can remain
in the file until you run lobster upgrade. Then make a new backup, and delete the older copies, including the
.before-upgrade file and older backups."

## What stays

- The log of the history still says when a record changed and who changed it, but not its values. A reason that somebody
  wrote for a change stays too.
- Other records can repeat the data, for example a name in a note. Search for it before you start.
- An SSD, a file system with snapshots and a cloud disk can keep deleted files for some time. See
  [Install in a cloud](deploy.md) for the copies there.
- When the file is damaged, a purge can fail. Then nothing was purged: see
  [When a file is damaged](backup.md#when-a-file-is-damaged).
