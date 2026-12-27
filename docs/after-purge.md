# After a purge or a deleted history

A purge removes a record with its earlier values, and `lobster history --keep none` removes the complete history. Older
bytes can remain in the file and in copies after both. **Do these steps in this order: run `lobster upgrade`, make a new
backup, check it, and only then delete all older copies.** The file `.before-upgrade` is one of them.

## Steps

**Was the file damaged, or did you restore a backup in its place?** Then the damaged file, which can now have the ending
`.before-restore`, can be the only place of newer data. Do steps 1 to 4, but not step 5. See
[Erase a record when the file is damaged](backup.md#erase-a-record-when-the-file-is-damaged).

Stop the server and the app first, because no other program can use the database during these commands.

1. Purge the record. This also removes all its earlier values, and the [notes of the memory](memory.md#notes-about-one-record) about it. Nobody can undo it:

   ```bash
   lobster purge shop.lobster customers 7
   ```

   Repeat this for each record. To remove the complete history in place of single records, use
   `lobster history shop.lobster --keep none`. In the app, the buttons are "Delete for ever" for a record, and
   "Delete the history" on the page History.

2. Write the file again. Until this step, older bytes can remain in the file, in free pages and in pages in use, for
   example in an index. A backup that you make before this step can have them too:

   ```bash
   lobster upgrade shop.lobster
   ```

3. Make a new backup:

   ```bash
   lobster backup shop.lobster shop-after-purge.lobster
   ```

4. Check the new backup, and look at the data in it. Go on only when it has no damage and the records that you need are
   there, because the next step deletes all other copies:

   ```bash
   lobster check shop-after-purge.lobster
   ```

   ```bash
   lobster query shop-after-purge.lobster 'customers | take 20'
   ```

5. Delete all older copies, but only when step 4 was good. Keep a damaged file, also one with the ending
   `.before-restore`, while newer data can be only in it. The older copies still have the data:

   - `shop.lobster.before-upgrade`, and the files `.before-restore` and `.before-repair` beside the database
   - `.before-repair-2` and leftover files, see [Saved answers](format.md#saved-answers)
   - all backups that you made before step 2, also one from after the purge, in each place where you keep them
   - exports and files that you imported, when they have the data

6. Look at your [live views](live-views.md) when you have some. The file `shop.lobster.views` beside the database is a place of
   old names: it keeps each name that you confirmed for a view, also of a stopped view, and the title of the view. A page
   keeps a purged name until its next reading, which can be up to one week later. Start the server or the app. Then, under
   **Live views**, do one of these for each view that can have the name:

   - Select **Change** or **Publish again**, look at the names and publish the view. It keeps its link, and the file then
     has only the names that you see.
   - Remove the view. Its page and its names are gone at once.

   Must the name go away immediately? Then remove the view before step 1.

A server can do step 1 with the operations `purge` and `remove_history` in [`/v1/write`](server.md#history-and-undo). Then
stop it for the other steps. The commands, the app and the answers of the server name them: "Older bytes can remain in the
file and in copies. Run lobster upgrade, make a new backup and check it with lobster check, then delete all older copies,
also .before-upgrade. But keep a damaged file, also one that is now .before-restore, while newer data can be only in it."

## What stays

- The log of the history still says when a record changed and who changed it, but not its values. A reason that somebody
  wrote for a change stays too.
- Other records can repeat the data, for example a name in a note about something else. A note that somebody deleted before stays in the history. Search for them before you start.
- An SSD, a file system with snapshots and a cloud disk can keep deleted files for some time. See
  [Install in a cloud](deploy.md) for the copies there.
- When the file is damaged, a purge can fail. Then nothing was purged: see
  [When a file is damaged](backup.md#when-a-file-is-damaged).
