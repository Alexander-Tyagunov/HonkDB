# The web app

`lobster web` lets people use a database of `lobster serve` in a browser on the same computer. They can look at
records and change them, ask queries, see charts, import and export files, and take changes back.

## Start it

Make a database with example data:

```bash
lobster demo shop.lobster
```

Add a person. The command asks for a password of at least 12 characters:

```bash
lobster web-account add shop.lobster anna --role write
```

Start the database server, and then the web app in a second terminal, as the same user and in the same directory:

```bash
lobster serve shop.lobster --socket run
```

```bash
lobster web shop.lobster --socket run
```

`run` is a directory that `lobster serve` makes. Only your user can open it. `lobster web` asks the system which user runs
the server, and sends no token when it is another one.

The second command prints an address with a long random name, such as `3f0c…9a.localhost:7700`. Copy the complete address
from the terminal, and open it in a browser. Each start makes a new address, so a bookmark does not work.
`127.0.0.1:7700` and an old address show only an error. With `--tls-cert`, the name is `localhost:7700`, with `https://`
before it. This address does not change.

The program needs its port on `127.0.0.1` and on `[::1]`. If another program uses one of them, stop that program, or
select another port with `--listen 127.0.0.1:PORT`. With port 0, `lobster web` finds a free one.

Google Chrome is the only supported browser. The tests ran in Chrome 159. Safari and Firefox are not tested. A browser
without WebCrypto gets no form for the sign-in.

An older version of LobsterDB can fail to open a database file after a newer one has used it. Before you change the
version, make a [backup](backup.md) and read the [changelog](../CHANGELOG.md).

### Use a port and a certificate for the server

A server that other programs reach over a port can serve the web app too. `lobster web` then needs the certificate of the
server, and accepts no other one. You need `openssl` and a directory that only you can write to:

```bash
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 30 -subj /CN=localhost -keyout server-private -out server-cert
```

```bash
chmod 600 server-private server-cert
```

```bash
lobster serve shop.lobster --listen 127.0.0.1:7600 --tls-cert server-cert --tls-key server-private
```

```bash
lobster web shop.lobster --server 127.0.0.1:7600 --server-cert server-cert
```

## Accounts

| Command | Result |
| --- | --- |
| `lobster web-account add DB NAME --role read` | Adds a person, and makes a token of the server for this person |
| `lobster web-account list DB` | Shows the names |
| `lobster web-account remove DB NAME` | Removes the person and the token. Open sessions end at the next request |

The role can be `read`, `write` or a role of the database, but not `admin`. An account ends after 365 days, or after
the time in `--days`. The accounts are in `DB.web-accounts`, and only its owner can read this file.

## The screens

| Screen | What it does |
| --- | --- |
| Records | Shows a collection. The filter takes a condition of [LobsterQuery](lobsterquery.md), such as `total > 100`. Select a record to read it, and **Edit** to change it. **Linked from** counts the records that link to it |
| Choices and currency | The list button above the records changes the choices of a field, makes a choice of a text field, or gives an exact number a currency. For a removed choice, you select what its records get. You see the result before it is saved |
| Rules and indexes | The switch button above the records shows the rules of a collection: required and unique fields, defaults, checks, fields that are unique together, computed fields and indexes. The server tries a change on all records before you save it. When records break a new rule, nothing changes. When the structure changed after you opened the window, the page saves nothing and tells you. An account that can only read, or that has a role, does not get this |
| Test a pattern | Explains a pattern for texts part by part, tries it on your own examples, and counts the records whose value fits. Open it below a query, or with the button next to a field in **Rules and indexes**. When all values fit, you can make a rule of the pattern. An account that can only read, or that has a role, can test a pattern but not make a rule. Everybody who can read the structure of a collection can read the patterns in its rules |
| Charts | Draws the numbers of a collection. The 3D view shows the same numbers as the flat chart, seen from the side |
| Ask a query | Runs a query. It never changes your data. While you type, it suggests names and words: select one with the arrow keys and Enter, or press Escape |
| History | Shows each saved change, with who made it and when. **Take back** gives the records their old values |
| Import a file | Reads Excel, CSV and JSON |
| New collection | Makes a collection with the fields that you choose. You see the result before it is saved. An account that can only read, or that has a role, does not get this |

**Two people can edit the same record.** When somebody saved it before you, your save changes nothing. The form
then shows both values, and you select one for each field. The form cannot change fields with the type `file`, and it
can set a `json` field only in a new record. A deletion makes the same comparison. When a collection has only fields of
these two types, there is nothing to compare, and the question before the deletion says so.

### Import a file

1. Select a file, or drop it on the page. It can have 64 MiB.
2. Look at each tab. The page suggests a collection, the types and links to other records. Change them, or clear
   **Import this tab**.
3. Add steps when the data needs them, for example `rename "Order No" to number`. The preview shows the result.
4. Select **Check the import**. The server checks the records and saves nothing.
5. Save the import.

**Save the recipe** writes your tabs, steps and links to a file. For the file of the next month, open that file first, and
then select **Use a recipe**. It replaces the steps on the page. A recipe for a file with other tabs changes nothing, and the
page says so. The desktop app and `lobster import` use the same recipes, see [import.md](import.md).

A column with numbers as text stays text until you select **Change to a number**. Codes with a zero at the start, such as
`0017`, always stay text unless you change the type yourself.

**An account with a role of the database can do less.** The server gives the ids of its new records. So a new record of
the file cannot link to another new record of the same file, and the import cannot make a collection. The preview says
this before anything is sent. Leave out the column, or ask a person whose account has the role `write`.

With a new collection and more than about 4 MiB of data, the check covers only the structure. The records are checked
during the save: when one is wrong, no record is saved, and the new collections stay empty.

### Export

Select the arrow next to the filter, or **Export** below a query. The formats are Excel, CSV and JSON. Steps can change the
data in the file, and not your records. When your last password is older than 15 minutes, the page asks for it again.

For a spreadsheet, use the Excel format: it marks each text as text. In a CSV file, only the start of a text is protected
from running as a formula. When you open a CSV file in a spreadsheet, make sure that the separator is the comma. With
another separator, such as the semicolon, a part in the middle of a text can become a cell of its own.

## What a session can do

A session ends after 30 minutes without a request and after 12 hours. A new password ends all sessions of the person
and replaces the token for the server.
After a session ends, the data leaves the page, in all tabs. For a session that ends without a click in this browser, this
takes about one minute, or longer in a tab that you do not see. When the same person signs in again on this page, it
opens the same collection with the same filter, or the same query text. When the page says that another program changed
the cookies of the app, the app removed them and ended the session: sign in again. Select **Change password** at the side
to change the password.

A sign-out does not stop a save that has reached the database. The database completes it, and the page does not show the
answer any more. When you signed out during a save, look at the record after the next sign-in.

The web app refuses operations that remove data for ever, and those that change roles, triggers, schedules, the
history or the time zone. Use the command `lobster` for them.

## Before you use it on a shared computer

Do not use `lobster web` without `--tls-cert` on a computer that other people use. The security review of the
protection against other programs on the same computer is not complete.

Without TLS, a browser cannot know which program answers. While `lobster web` is stopped, another program on this
computer can take the port. It can then:

- show a false page for the sign-in in a tab that is still open, and get the password,
- use what the browser stores for the old address, such as the key for the session. The session itself ended with the
  program.

It cannot reach the address of the next start. Close the tabs of `lobster web` when you stop it.

Use `--tls-cert` and `--tls-key` with a certificate that the browser trusts. `lobster web` refuses each address that is
not on this computer, also with TLS. [SECURITY.md](../SECURITY.md#the-web-app) has all protections and their limits.

## Test it in Chrome

With Node 24 and Google Chrome:

```bash
cargo build -p lobster-cli
```

```bash
node --test --test-force-exit crates/lobster-cli/tests/browser/{security,sessions,records,edit,files,collection,helpers,rules,pattern}.mjs
```

The tests use a new profile of Chrome, example data and no library. When a run ends, also after an
error, Ctrl-C or a kill, its programs stop and its files go away.
