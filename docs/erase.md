# Erase data for ever

A deleted record stays in the history, so that you can take the delete back. When a law or a person asks you to erase
data, use a purge. **The last step after every purge is `lobster upgrade`. Keep only the backups that you make after
it.**

## Steps

Stop the server and the app first, because no other program can use the database during these commands.

1. Purge the record. This also removes all its earlier values. Nobody can undo it:

   ```bash
   lobster purge shop.lobster customers 7
   ```

   Repeat this for each record. To remove the complete history in place of single records, use
   `lobster history shop.lobster --keep none`.

2. Write the file again. Older bytes can remain in the file until this step, in free pages and in pages in use:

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
   - all backups that you made before step 2, in each place where you keep them
   - exports and files that you imported, when they have the data

A server can do step 1 with the operation `purge` in [`/v1/write`](server.md#history-and-undo). Then stop it for the
other steps. After `lobster purge` and after this operation, the answer says: "Older bytes can remain in the file until
lobster upgrade."

## What stays

- The log of the history still says when a record changed and who changed it, but not its values. A reason that somebody
  wrote for a change stays too.
- Other records can repeat the data, for example a name in a note. Search for it before you start.
- An SSD, a file system with snapshots and a cloud disk can keep deleted files for some time. See
  [Install in a cloud](deploy.md) for the copies there.
- When the file is damaged, a purge can fail. Then nothing was purged: see
  [When a file is damaged](backup.md#when-a-file-is-damaged).
