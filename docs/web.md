# The web app

`honk web` lets people use a database of `honk serve` in a browser on the same computer. They can look at
records and change them, ask queries, see charts, import and export files, and take changes back.

## Open a database with one command

For a database that only you use, on your own computer:

```bash
honk web-view shop.honk
```

This opens the **Web view**: the web app in your browser, for this one database. A start page signs you in as `web-view` and goes to the database. This account can read and change the complete
database. Stop the command with Ctrl-C. While it runs, no other program can open the database, and the desktop app can't either.

The command needs no `honk serve` and no account. The tokens and the accounts of the database do not work here, and their
files stay as they are. The password is new for each start, and it is in a private temporary folder that goes away at the end.
Some things to know:

- Your browser can keep the address with this password in its history. A browser that shares its history between your
  devices can send it there too. The password works only on this computer, and only while the command runs.
- Other programs of your user can read this folder. They can read the database file too.
- After a crash, or `kill -9`, the folder stays, and its password works for nothing.
- For an encrypted database, name the key as for each other command, see [encryption](encryption.md).

If several people use the database, or programs need it at the same time, see [Start it](#start-it).

### People and apps in the Web view

The **Users** button at the side of a database opens its people and apps on the start page. Before you start `honk serve` for the file, you can add
an app that only reads, an app that writes, or a person there. [People and apps](users.md) explains the roles.

- **Add a user** makes an app or a person. The page shows the new token or the one-time password one time. Copy it before you leave the page.
- **Only some collections** makes a role of the database with the name of the user and `_access`, for example `report_access`. You select for each
  collection if the user reads it, writes it or does not see it.
- You can change the role, the right to the notes of agents and the last day, make a new token, remove a computer of a person, and remove a user.
- The page shows the admins and cannot make, change or remove one. Use [`honk user`](users.md) for them.
- For a database on a server, the list needs a person with the role `admin`, and this computer must have
  [joined the server](users.md#your-key-ring). Each change asks for the password of your key ring.
- With `--token-file`, or without an entry in the key ring, a server has no **Users** button. Use `honk user` with `ssh://HOST` there.

This needs the start page, which is another address in your browser. The page of a database cannot change users, because it shows data that
others wrote.

## Your saved connections

Without the name of a database, the start page lists all that you saved, and opens each with a click:

```bash
honk web-view
```

In the desktop app, **Use HonkDB in the browser** on the start page does the same, without a command. Then the page works until you close the app.

- The list is the one of the desktop app and of [`honk connection`](server.md#save-a-connection). What you save in one of them is there in the others.
- **Add a connection** has [the same form as the app](server.md#in-the-desktop-app): first how you reach the database, for example
  [with your account at a cloud provider](server.md#log-in-via-cloud-provider), and then only the fields for it. Without a token, HonkDB can make one on your own server. The form says so above the button, before you click.
- The word beside each name says [where the database is](server.md#where-a-database-is): Local, GCloud, AWS, Azure or Cloud.
- **Edit** and **Remove** are in the list. The page never shows a saved token or password. When you change the address, it asks for them again.
- A new command for a tunnel comes only from the desktop app or from `honk connection add`, because it starts a program on your computer. The page can use
  one that is saved.
- Each open database has its own page and process, as in the next section.

## Open several databases

Name more than one database, also one on [another computer](#open-a-database-on-another-computer) or of a server on this one:

```bash
honk web-view shop.honk office.honk ssh://HOST
```

Your browser opens the start page, which lists the databases. You are signed in to all of them. Select a database to open its own page. At the side,
that page lists the **Databases** of the command, and a click goes to the page of another one. Ctrl-C stops all of them.

- When a database is on a server that you [joined](users.md#your-key-ring), the start page asks for the password of your key ring. You type it one
  time, for all these databases together. It is for this sign-in and this browser. Files open without it.
- Only the start page signs you in. When the page of a database needs a sign-in, it goes to the start page and comes back. The page of a
  database never asks for a password. If it does, another program made that page: close it.
- **Sign out** on one page signs you out of all databases, in all tabs of this browser. A database that does not confirm this in 2 seconds is
  stopped, and its list entry says so. An open page of another database removes its data when you come back to it, and after about one minute in
  all cases.
- You stay signed in to all of them while you use one. The session ends after 30 minutes without a request on all pages together, and after 12 hours.
- An export or a live view needs an answer from the last 15 minutes. When it is older, the page has the button **Open the start page**. There, select
  **Allow for 15 minutes**, which is for this one database, and go back to the first tab.
- Each page has its own address and its own session, so a page can read and change only its own database.
- When one database stops, the others go on, and the list says **stopped**.
- When one database cannot start, the command stops the others and says why.
- One command opens at most 20 databases. Together they share the memory, but each one can use up to 512 MiB.
- `--key-file` or `--password-file` is for all files of the command. If only some files are encrypted, use a second command for the others.
- `--token-file`, `--login`, `--server-cert` and `--server-port` work with exactly one server. For an `ssh://HOST` without `--token-file` and without an entry
  in the key ring, the command asks for the token.

## Open a database on another computer

When `honk serve` runs on another computer, for example in a private network of a cloud, and you can reach it with `ssh`:

```bash
honk web-view ssh://HOST
```

The web app runs on your computer, and its requests go through SSH to the server. Other people and programs can use the database at the same time.

**With your key ring:** when this computer [joined the server](users.md#your-key-ring), your browser opens the start page. Type the password of your key ring
there. The history shows your name. An admin can use the pages too, but they do no more than with the role `write`. Only **Users** on the start page
uses the rights of an admin, and asks for the password again for each change. This also works for a server on this computer, with
`honk web-view unix:DIR` or `honk web-view https://127.0.0.1:7600`.

**With a token:** for a server that this computer did not join, the command asks for a
[token](server.md#tokens) with the role `read` or `write`, or with a role of the database. It refuses an `admin` token, and the history shows the name of the token.
[Use it from your computer over SSH](server.md#use-it-from-your-computer-over-ssh) has the options.

The token is only in the memory of the command. The command forgets a token of the key ring when you sign out, but parts of
its memory can keep a copy until the command ends. The private folder has the password of this start, which
opens nothing after the end of the command, and the folder goes away also after `kill -9`.

When the SSH connection ends, the command ends. A change that waited for its answer at that moment can be saved or not: look
at the history before you make it again.

## Start it from the desktop app

Open the database in the desktop app and select **Open Web view**. The web app opens in your browser and signs you in. This database is
closed in the desktop app until you select **Stop** there. This also stops when you close the desktop app.

For your cloud databases, select **Use HonkDB in the browser** on the start page of the app, see [Your saved connections](#your-saved-connections).

An encrypted database cannot do this yet. Close it in the app and use `honk web-view`.

## Start it

Use a normal user for all commands here. `honk web` and `honk web-account` refuse to run as root.
On Linux, start `honk web` without capabilities, because the import and the export of files refuse to run with them.

Make a database with example data:

```bash
honk demo shop.honk
```

Add a person. The command asks for a password of at least 12 characters:

```bash
honk web-account add shop.honk anna --role write
```

Start the database server, and then the web app in a second terminal, as the same user and in the same directory:

```bash
honk serve shop.honk --socket run
```

```bash
honk web shop.honk --socket run
```

`run` is a directory that `honk serve` makes. Only your user can open it. `honk web` asks the system which user runs
the server, and sends no token when it is another one.

The second command prints an address with a long random name, such as `3f0c…9a.localhost:7700`. Copy the complete address
from the terminal, and open it in a browser. Each start makes a new address, so a bookmark does not work.
`127.0.0.1:7700` and an old address show only an error. With `--tls-cert`, the name is `localhost:7700`, with `https://`
before it. This address does not change.

The program needs its port on `127.0.0.1` and on `[::1]`. If another program uses one of them, stop that program, or
select another port with `--listen 127.0.0.1:PORT`. With port 0, `honk web` finds a free one.

Google Chrome is the only supported browser. The tests ran in Chrome 159. A browser
without WebCrypto gets no form for the sign-in.

An older version of HonkDB can fail to open a database file after a newer one has used it. Before you change the
version, make a [backup](backup.md) and read the [changelog](../CHANGELOG.md).

### Use a port and a certificate for the server

A server that other programs reach over a port can serve the web app too. `honk web` then needs the certificate of the
server, and accepts no other one. You need `openssl` and a directory that only you can write to:

```bash
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 30 -subj /CN=localhost -keyout server-private -out server-cert
```

```bash
chmod 600 server-private server-cert
```

```bash
honk serve shop.honk --listen 127.0.0.1:7600 --tls-cert server-cert --tls-key server-private
```

```bash
honk web shop.honk --server 127.0.0.1:7600 --server-cert server-cert
```

## Accounts

| Command | Result |
| --- | --- |
| `honk web-account add DB NAME --role read` | Adds a person, and makes a token of the server for this person |
| `honk web-account list DB` | Shows the names |
| `honk web-account remove DB NAME` | Removes the person and the token. The server ends open sessions at the next request. An open page asks each minute |

The role can be `read`, `write` or a role of the database, but not `admin`. An account ends after 365 days, or after
the time in `--days`. The accounts are in `DB.web-accounts`, and only its owner can read this file.

## The screens

| Screen | What it does |
| --- | --- |
| Records | Shows a collection. The filter takes a condition of [HonkQuery](honkquery.md), such as `total > 100`. Select a record to read it, and **Edit** to change it. **Linked from** counts the records that link to it |
| Choices, currency and numbers | The list button above the records changes the choices of a field, makes a choice of a text field, or gives an exact number a currency. For a removed choice, you select what its records get. It can also start [automatic numbers](fields.md#automatic-numbers) in a text field, but only the owner can stop them, with the command or the API. You see the result before it is saved |
| Rules and indexes | The switch button above the records shows the rules of a collection: required and unique fields, defaults, checks, fields that are unique together, computed fields and indexes. The server tries a change on all records before you save it. When records break a new rule, nothing changes. When the structure changed after you opened the window, the page saves nothing and tells you. An account that can only read, or that has a role, does not get this |
| Test a pattern | Explains a pattern for texts part by part, tries it on your own examples, and counts the records whose value fits. Open it below a query, or with the button next to a field in **Rules and indexes**. When all values fit, you can make a rule of the pattern. An account that can only read, or that has a role, can test a pattern but not make a rule. Everybody who can read the structure of a collection can read the patterns in its rules |
| Charts | Draws the numbers of a collection. The 3D view shows the same numbers as the flat chart, seen from the side. **Open as a plot** opens a chart on the Plot page with the same fields. A chart that no kind of plot can show does not have it |
| Plot | Makes a plot from the fields that you select: bars, lines, areas, a progression, pies, points, a histogram or a table of colors. A query result has it too |
| Export this chart | Saves a chart as a PNG or SVG picture, as a web page without a script, or as CSV. The 3D view has PNG, CSV and a web page that a reader can turn. The window lists the fields in the file, and says when it has the values of single records. A name has at most 200 characters in a file, and a file has at most 8 MiB. A plot can also become a [live view](#live-views) |
| Live views | Shows all charts that other people can open with a link. You can publish, change and stop them here, see [Live views](#live-views). An account with a role of the database does not get this |
| Ask a query | Runs a query. It never changes your data. While you type, it suggests names and words. Press Tab to fill in the word with the hint, or select another with the arrow keys. Escape closes the suggestions, and then Tab leaves the editor. **Values and time zone** has the values for the names with a `$`, as JSON, and a time zone for this query. An export uses both, and a plot uses neither |
| Help | Shows the documents of this version, also without the internet. It opens at the part for the screen on which you are, searches, and opens the [citation](agent-docs.md#citations) that an agent gave you. The triangle in an example runs the query on your data when you have such a collection. The documents are the same for everybody, so the page gives them also without a sign-in |
| History | Shows each saved change, with who made it and when. **Take back** gives the records their old values |
| Import a file | Reads Excel, CSV and JSON. An account that can only read does not get this |
| New collection | Makes a collection with the fields that you choose. You see the result before it is saved. An account that can only read, or that has a role, does not get this |
| Add field | In the menu with three dots at the top. It adds fields to a collection. **Value for the existing records** gives all of them a value. Without it, they stay empty in the new field, also when the field has a default. You first see how many records change, and if a role of the database can use the new field. In that case, you must agree before you can save. An account that can only read, or that has a role, does not get this, and an older database server does not have it |
| Rename | In the same menu. It gives the collection or one of its fields [another name](fields.md#rename-a-field-or-a-collection). You first see how many links and saved rules get the name, and what keeps the old one. When a role, a trigger or a scheduled action has the name in its rule, only the owner can rename it. An account that can only read, or that has a role, does not get this |

**Two people can edit the same record.** When somebody saved it before you, your save changes nothing. The form
then shows both values, and you select one for each field. The form cannot change fields with the type `file`, and it
can set a `json` field only in a new record.

**A deletion makes the same comparison, also for the files of the record.** When somebody changed a value, or added, replaced or
removed a file since you opened the record, the page deletes nothing and says so. It compares only the content of a file, so it does
not notice a new name or type. It cannot compare a `json` field, and tells you that before you delete the record.

**A field that the owner adds while your page is open** is not compared, in a change or in a deletion, until the page reads the fields
again. It does that after your next save, and when you load it again.

### Files and pictures

Open a record to see its files. **Preview** shows a picture, and **Download** saves the file on your computer. With an account
that can write, you can also add, replace and remove a file. A file can have 25 MiB, or less when the database
server permits less. The page shows the number. For a new record, select the files
in the form: the page saves the record first, and then uploads the files. When a file is not saved, the page says so, and the
record stays.

A computed field that shows a file has only its name. The buttons are at the field that stores the file.

**A preview needs your click**, and works for PNG, JPEG, GIF and WebP. The server looks at the content, and not at the name. You can
only download all other files, and also:

- pictures that move, and damaged pictures,
- files with more than 16 MiB,
- pictures with more than 50,000,000 pixels, or with a side above 16,384 pixels.

The browser reads the picture, so keep your browser up to date. The preview goes away when you close the record, leave the tab
or sign out. When a file has arrived, the page first asks the server if your session is still good. If you leave the tab before that,
start the preview or the download again.

**A photo can contain the place where it was made.** Before an upload, the page looks for a place in the EXIF and XMP data
of JPEG, PNG and WebP files, and warns you when it finds one. When it finds none but did not read all parts of the file, it says that
the file may contain a place. You will see this for many photos of a phone, because they have a second picture or more data
behind the first one. You will also see it for damaged files, and for all other kinds of files, such as HEIC, TIFF, GIF and PDF. The page does not remove
the place, and it does not look at other data. So a file in which the page finds no place can still have one. Everybody who can read the
record can download the complete file.

**Two people can change the same file.** Directly before a change, the server compares the name, type, size and SHA-256 of the file
with those that your page got. When one of them is different, it saves nothing. The save itself compares the SHA-256 once more. So when
somebody saves another file at the same moment as you, only one of the two is saved, and the other person gets a message. The same
holds when you add the first file, and when you remove one.

When your database has a history, it keeps the earlier file. An import that changes records cannot change their files.

### Import a file

1. Select a file, or drop it on the page. It can have 64 MiB.
2. Look at each tab. The page suggests a collection, the types and links to other records. Change them, or clear
   **Import this tab**.
3. Add steps when the data needs them, for example `rename "Order No" to number`. The preview shows the result.
4. Select **Check the import**. The server checks the records and saves nothing.
5. Save the import.

**Cancel** stops the reading, the preview or the check. The server then ends its work on the file at once. The same happens
when you change a step, leave the screen, close the page or sign out, and when your session ends. A save that is on its way to
the database has no **Cancel**, and it goes on to its end.

When it takes too long to read a file, the page says so. Use a smaller file, or a file with fewer columns.

**Save the recipe** writes your tabs, steps and links to a file. For the file of the next month, open that file first, and
then select **Use a recipe**. It replaces the steps on the page. A recipe for a file with other tabs changes nothing, and the
page says so. The desktop app and `honk import` use the same recipes, see [import.md](import.md).

A column with numbers as text stays text until you select **Change to a number**. Codes with a zero at the start, such as
`0017`, always stay text unless you change the type yourself.

The import cannot add a field to a collection that exists. It refuses a recipe with the line `new fields`. Use the
command [`honk import`](import.md#the-lines-of-a-recipe) for it. An index on a large collection can be too much work for
the running server. The page then says so: stop the server, and create the index with
[`honk schema apply`](commands.md#large-changes-of-the-schema).

**An account with a role of the database can do less.** The server gives the ids of its new records. So a new record of
the file cannot link to another new record of the same file, and the import cannot make a collection. The preview says
this before anything is sent. Leave out the column, or ask a person whose account has the role `write`.

With a new collection and more than about 4 MiB of data, the check covers only the structure. With a database
server that has less than 512 MiB of memory, this starts at about 1 MiB, and an import can have fewer records. The records are checked
during the save: when one is wrong, no record is saved, and the new collections stay empty. The same can happen when your
session ends during the save. The page then says what is saved, and does not send the file again. Look at the new
collections before you import the file another time.

### Live views

A [live view](live-views.md) is a chart as a web page that updates itself. Other people open it with a link, and need no account.

1. Open a collection, make a chart under **Plot**, and select **Export this chart** and then **Live view**.
2. Write the title, and select how often the page gets new numbers and when it ends. Select **See what goes out**.
3. The page shows the numbers and the names that readers will see. Read them, and select **Publish**. When your last password is
   older than 15 minutes, the page asks for it again.

**Live views** on the left side then has the chart, with its state, its link and the code for a website. **Change** keeps the link.
**Stop** takes the page away at once, for everybody.

Your account can publish after the owner permits it with [`honk user publish`](live-views.md#who-can-publish). Without this
right, you see the list and cannot change it. With `honk web-view` and a file on your computer, you are the owner. The links then
work only on this computer, while the command that **Live views** shows runs in a terminal. The numbers stay new while the Web view is open.

### Export

Select the arrow next to the filter, or **Export** below a query. The formats are Excel, CSV and JSON. Steps can change the
data in the file, and not your records. **Cancel** ends the export, also on the server. When your last password is older than 15 minutes, the page asks for it again.

Before the browser gets the file, the page asks the server if your session is still good. When you look at another tab at
that moment, the file waits until you come back, for at most 5 minutes. After this time, or when the session ends first,
the page throws the file away and says so. Export it again.

For a spreadsheet, and always for data from other people, use the Excel format: it marks each text as text. In a CSV file,
only the start of a text is protected from running as a formula. When you open a CSV file in a spreadsheet, make sure
that the separator is the comma. With a semicolon or a tab as the separator, a part in the middle of a text can become a cell
of its own. The quotes around such a text prevent this only in the first column. The same is true for the CSV file of a chart,
which also waits for your session, as the other files of a chart do.

## What a session can do

A session ends after 30 minutes without a request and after 12 hours. The time during which the computer sleeps counts. A
new password ends all sessions of the person and replaces the token for the server. Select **Change password** in the menu beside your name
to change it.

After a session ends, the server answers no request of it. The browser completes a download that it already has.

**The page hides its data when you leave the tab.** When you come back, it asks the server, and shows the data again after
the server confirms your session. Unsaved text stays behind the cover during this time.
A file of a chart that becomes ready behind the cover is saved after you come back.

| What happened | What the page does |
| --- | --- |
| The session ended, or somebody removed the account or its token, or gave it another role | The data leaves the page, in all tabs. A page that you see asks each minute. It covers the data when it has no confirmation for about 70 seconds |
| Another person signed in at another tab of this browser | The data of the first person leaves the page, and nothing is saved in the name of the second one |
| The time of the session is over | The data leaves the page at once, also before an answer of the server |
| The server gives an error or no answer to this question | The data stays covered, and the page asks again. When the last confirmation is more than 5 minutes old, the data and unsaved text leave the page |
| `honk web` stopped, and the computer refuses the connection | A page that you look at can stay readable for up to 30 minutes after your last request, as long as nobody leaves the tab. The 12 hours of the session also end it. A covered page loses its data at once |
| The connection breaks, or another program answers | The data and unsaved text leave the page at once, and the page says how many changes were not saved |

When a session ends while a change is on its way to the server, the page says that a change had no answer yet. Look at the
data before you make the change again. The page says the same when the web server got no answer from the database server, or had no
memory for it: "The answer did not arrive, so the change can be saved." The message at the end of a session has only numbers, and does not name the change or the file of an export.
When the time of the session was over and you sign in again, the same screen and collection open, without your filter or query.

A browser can stop the clock of a tab that you do not see, and the clock of all tabs while the computer sleeps. The data is
then covered, but it can stay in the memory of the browser until the tab runs again. When you close the computer with the
page in view, the screen can show the last picture for a moment after it opens.

The page remembers the screen and the collection for 12 hours. It forgets them after each other end of a session, after a new
password, and when another account signs in. After a plot of a query, the screen for queries opens. A new account with the name of a removed one is another account. When the page says that
another program changed the cookies of the app, the app removed them and ended the session: sign in again.

**When you make the rules inside a role stricter**, each new request follows the new rules. Data that is already on a screen
can stay there until the session ends or the page loads it again. A sign-out ends it at once.

A sign-out does not stop a save that has reached the database. The database completes it, and the page does not show the
answer any more. When you signed out during a save, look at the record after the next sign-in.

The web app refuses operations that remove data for ever, and those that change roles, triggers, schedules, the
history or the time zone. Use the command `honk` for them.

## Before you use it on a shared computer

Do not use `honk web` without `--tls-cert` on a computer that other people use.

Without TLS, a browser cannot know which program answers. While `honk web` is stopped, another program on this
computer can take the port. It can then:

- show a false page for the sign-in in a tab that is still open, and get the password,
- get what you type in a tab that is still open, when it imitates HonkDB,
- use what the browser stores for the old address, such as the key for the session. The session itself ended with the
  program.

It cannot reach the address of the next start. Close the tabs of `honk web` when you stop it.

Use `--tls-cert` and `--tls-key` with a certificate that the browser trusts. `honk web` refuses each address that is
not on this computer, also with TLS. [SECURITY.md](../SECURITY.md#the-web-app) has all protections and their limits.

## Memory

`honk web` has no setting for its memory. These are the most bytes that it reserves at one time, and most of the time it uses
only a small part:

| For | Memory |
| --- | --- |
| Answers of the database server, imports, plots, files of charts, and files on their way to the database server | 256 MiB |
| Requests, which can need 16 times their size while the program reads them | 16 MiB, so 256 MiB of memory |
| Previews of pictures | 128 MiB |
| Downloads of files in records | 128 MiB |
| Checks of passwords, at most 4 at one time | 64 MiB for each |

Smaller lists, such as the values that an import looks up, are not in this table. The process that reads an imported file or writes an export is a program of its own and needs more memory. When a part is full, a
request waits for up to 10 seconds, and then the page says that the server is busy.

## Test it in Chrome

With Node 24 and Google Chrome:

```bash
cargo build -p honk-cli
```

```bash
node --test --test-force-exit crates/honk-cli/tests/browser/{security,sessions,ends,exports,messages,marks,owners,covered,plots,records,edit,files,pictures,late-files,place,collection,helpers,rules,pattern,new-fields,web-view,databases,users,ring,help}.mjs
```

The tests use a new profile of Chrome, example data and no library. When a run ends, also after an
error, Ctrl-C or a kill, its programs stop and its files go away.
