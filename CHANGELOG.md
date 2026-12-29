# Changes

The version numbers follow [semantic versioning](https://semver.org). Before 1.0, a new middle number
(0.1 to 0.2) can change the API, the commands or the answers of the server, and this file says what to do.

The format of a file has its own number and its own list of features, see [docs/format.md](docs/format.md). A
program never writes a file that it does not know, and `honk upgrade` keeps the earlier file.

**From 0.4.0 on, each new version opens the files of 0.4.0 and later with all their data**, also the memory and the website
content. See [Before you use a newer version](docs/backup.md#before-you-use-a-newer-version).

## 0.4.1

The files and the API are as in 0.4.0, and all commands of 0.4.0 work as before. You save a connection to a server only one time, and Windows gets all
features of macOS and Linux.

- **Save a connection one time, and then open it with a click**, also after a restart: with its host, its port, its token and, when the server needs it, SSH with
  a password or a key. You need no terminal, no name in a hosts file and no SSH settings file. Edit or remove it when you like. See
  [In the desktop app](docs/server.md#in-the-desktop-app).
- **You have no token?** On your own server, HonkDB makes one for this computer through SSH. The form says so before you click. It ends after 90 days, and one click makes a new one.
- **The web interface has the same connections.** `honk web-view` without a database, or **Use HonkDB in the browser** in the app, opens
  [the start page](docs/web.md#your-saved-connections).
- **The command has them too:** `honk connection add`, `list`, `open` and `remove`, and `saved:NAME` in the place of `ssh://HOST`. See
  [Save a connection](docs/server.md#save-a-connection).
- **Log in via cloud provider:** select your Google Cloud project and then your database. You need no address, no key and no token. Machines with HonkDB come first. See
  [Log in via cloud provider](docs/server.md#log-in-via-cloud-provider). AWS and Azure work with SSH, or with your own command for a tunnel.
- **Each database shows where it is:** Local, GCloud, AWS, Azure or Cloud, in the app, in the web interface and in `honk connection list`, which also has `--json`. See
  [Where a database is](docs/server.md#where-a-database-is).
- The tokens and passwords are in the keychain of macOS, the Credential Manager of Windows, or GNOME Keyring or KDE Wallet. A Linux without these has them in a
  file that only you can read, without encryption, and the form says so.
- The form goes step by step: first how you reach the database, then only the fields for it, then **Ready to connect**. While it connects, it shows each step
  with its time.
- The connections in the list of 0.4.0 still work, also through `~/.ssh/config`. The app asks for their token one last time.
- **Windows has an installer** with the desktop app and the command. These work there now, as on macOS and Linux: cloud databases over SSH, `honk login`, the Web
  view and `honk web`, live views, live frames, `--socket` and `honk content publish`. Most of their tests ran in Wine, and not on a real Windows
  computer, so try them with sample data first. See [Windows](docs/install.md#windows).
- The archives for Linux have the desktop app too.
- **The desktop app has a [user agreement](AGREEMENT.txt).** You accept it one time: in the installer for Windows, and on macOS and Linux at the first start. HonkDB
  comes as is, and you use it at your own risk. The license is still Apache 2.0.

- Copy and paste work between the app and other programs, in each field. Before, a text from another program, such as a
  token, did not arrive, and a copied citation, link or password did not leave the app.
- A link to a website in **Help** opens in the browser. Before, it did nothing.
- The desktop app can give each database a name and a color, for example "my website" in green: in the form for a cloud database, and later with
  **Name and color** in its menu. They stay on your computer, and the real address stays at the top left. The list of 0.4.0 stays as it is, so
  both versions can use it.
- The form **Connect to a cloud database** has a question mark. It opens [the guide](docs/server.md#in-the-desktop-app), which now has all steps from the
  address to the token.

## 0.4.0

This is the first version with files to download. The versions below were never public.

What to do after 0.3.0:

- **Make a database with website content from an earlier version again.** No step changes it. This was the last time: later versions open the content of 0.4.0.
- A question or a change without website content has the code `no_content` with the status 404, and not `invalid_input` with 400.
- Each member in an answer about website content has one meaning now, and `openapi.yaml` describes the answer of each operation. These names changed:

  | Answer | Before | Now |
  |---|---|---|
  | `outline` | `blocks` | `block_count` |
  | `publish` | `documents` | `document_count` |
  | `publish`, a line of `changes` | `blocks` | `block_count` for a new page, `changed_blocks` for a changed one |
  | `publish`, a line of `changes` | `types` | `changed_types` |
  | `erase_version` | `documents`, `types`, `media` | `document_count`, `type_count`, `media_count` |
  | `restore_document` | `blocks` | `block_count` |

New for websites:

- A file that a draft uses cannot be deleted, and `restore_document` brings the files of the version back. Before, a restored page could go out with another picture.
  The dry run of a publish lists each picture that changed.
- `publish` has `remove`: a page leaves the site and keeps its draft. `documents` can be missing.
- `add_document` has `as`, so new documents can link to each other in one request.
- A setting can be a `group`: one object, for example a button with a label and an address.
- [Shared settings](docs/website.md#shared-settings): several types can have the same settings with `use`. `set_settings` and `delete_settings` change them, and `{"ask": "settings"}` reads them.
- An agent can publish and change types with `edit_content`. Before, the server answered with "a defect".
- The names of colors can have `_`.
- New codes: `no_content` and `content_exists`.

New for the server:

- A server on a computer with one or two processors has three places for queries, so one user cannot make the others wait. Each query there can use less memory.
- On Windows, the server reads the file of the users for each request, so a right that somebody took away always ends at once.
- There is a file for [Windows](docs/install.md#windows), with the command `honk`.
- Each `tar` can unpack the archives that a Mac built.

## Not released: 0.3.0

New for the installation:

- [Docker for local development](docs/docker.md): the image `ghcr.io/alexander-tyagunov/honkdb` starts the server with one command and has a health check. It has the
  program of the release. An image that you built before starts in another way: its command `serve` is now `start`, without an address.
- The maintainer of the Debian package is HonkDB, with the address `security@honkdb.com`.
- The guide for [live views](docs/live-views.md) closes `ssh -R` for the key of a reader. Who used the earlier guide should add this step.

New in HonkQuery:

- `matches` tests a complete text with a regular expression: `code matches "[A-Z]{2}-\d+"`. It works in queries, checks, calculated fields,
  defaults, triggers, scheduled actions and roles, see [Patterns](docs/honkquery.md#patterns).
- A wrong text of a query has the code `invalid_query` everywhere. Before, `honk query` with a file and `honk mcp` said `invalid_input`.
  A wrong `--zone` or a wrong value in `--params` is an error in JSON now, with a file as with `ssh://HOST`.
- `honk query` with a file prints whole numbers, links, decimals and money as strings, as the server and `ssh://HOST` do: `"12.30"` and not `12.3`.
  A script that calculates with them must change the strings to numbers, for example with `tonumber` in `jq`.

New for websites:

- [Website content](docs/website.md): a database can have the pages, blocks, pictures and versions of a website. The website defines its own types of blocks. A
  draft changes in small steps, and a publish makes a version that never changes. **After `honk content create`, an earlier version of HonkDB cannot open the
  file.** This is a draft.
- `honk content publish` writes the published site to a folder: HTML, JSON, pictures without the data of the camera, fonts, and other files, which always have the ending `.bin`.
- `/v1/write` has 14 new operations, and `POST /v1/content` reads. An agent has the tools `content` and `edit_content` when there is website content.
- `honk check` also looks at the trees of blocks and at all versions.

New in the command and the server:

- **People and apps in place of tokens:** `honk user` replaces `honk token`, and `DB.users` replaces `DB.tokens`. A person joins with a one-time password
  and signs in with one password for all databases (`honk login`). An app has a token, as before.
  `honk shell https://anna@127.0.0.1:7600` signs in as `anna`. See [People and apps](docs/users.md).
  There is no way to take over old tokens: make new ones with `honk user add`.
- A token alone cannot change users, roles, triggers and scheduled actions any more. This needs a person with the role `admin`, whose computer signs the change.
- The notes of agents are hidden until an admin gives the right with `--knowledge use` or `add`.
- The role `backup` can make a backup and read the metrics, and nothing else.
- A write that waits for others is refused when its user was removed in this time. Before, it could still be saved.
- `honk pattern` and `POST /v1/pattern` explain a pattern in words, and try it on texts and on all values of a field. They change nothing.
  The address of the server is a draft.
- **Live views**: charts as web pages that update themselves, for people without an account, see [live views](docs/live-views.md). `honk serve --views` makes
  the pages, and `honk views serve` shows them at a port of its own, so the port of the database stays closed. An `admin` token can publish, and
  others after `honk user publish`. With the Debian package, the port is closed until you switch it on.
  In the desktop app and the web app, **Live view** in the export of a plot publishes it, and **Live views** has the list of all of them.
- `packaging/cloud/create-gcp.sh` makes a machine for HonkDB in Google Cloud with one command: the Debian package, a separate disk, a private
  network and a backup each hour. It shows what it makes and asks first, and it never deletes anything.
- `packaging/cloud/create-aws.sh` does the same in AWS.
- `ssh://HOST` in the place of the database file works with a server on another computer: `honk web-view ssh://HOST` opens its database in your
  browser, and most other commands read and change it, for example `shell`, `query`, `import`, `undo`, `file`, `trigger` and `role`. `ssh` makes the connection, and the token stays in the memory, see
  [Use it from your computer over SSH](docs/server.md#use-it-from-your-computer-over-ssh).
- `honk web-view shop.honk office.honk` opens several databases with one command. You sign in one time, on a start page that lists them. Each database has its own
  page and its own process, and a sign-out ends all of them, see
  [Open several databases](docs/web.md#open-several-databases).
- **Users** in the Web view adds, changes and removes the people and apps of a database on this computer, also with access to only some collections, see
  [People and apps in the Web view](docs/web.md#people-and-apps-in-the-web-view). Only `honk user` makes or changes an admin.
- `honk web-view` opens all databases of your key ring with one password, which you type on the start page. An admin changes the users of a server there too,
  see [Open a database on another computer](docs/web.md#open-a-database-on-another-computer). The new header `Honk-Most: write` limits a request, and is a draft.
- The desktop app lists the servers of your key ring under **Connect to a cloud database**, also those on this computer, and opens all of them with one password.
- `honk shell` and the new command `honk write` change records with a line of HonkQuery, such as
  `update orders where id = 7 set status = "paid"`, in a file and with `ssh://HOST`, see
  [Change records](docs/commands.md#change-records). In `/v1/write`, this is the operation `run`, which is a draft.
- `honk shell` makes and changes collections: `.create tasks title: string, required`, `.add` and `.rename`. `.new` makes a
  database, and `.open` goes to another file or server, see
  [Use the shell](docs/commands.md#use-the-shell).
- `unix:DIR`, `http://127.0.0.1:7600` and `https://127.0.0.1:7600` in the place of the database file work with a server on the same computer. The
  shell and the other commands for `ssh://HOST` use them, see [Use it on the same computer](docs/server.md#use-it-on-the-same-computer).
- `set_trigger`, `set_schedule` and `set_role` in `/v1/write` change one entry and keep the others, and `run_schedule` runs a scheduled action
  now. `GET /v1/rules` lists the triggers, scheduled actions and roles. All of these are drafts, see [One trigger, schedule or role](docs/fields.md#one-trigger-schedule-or-role).
- The desktop app opens a database on another computer over SSH, on macOS and Linux: **Connect to a cloud database**. It reads
  records, charts, plots, queries and the history, and exports them. It adds, changes and deletes records, see
  [In the desktop app](docs/server.md#in-the-desktop-app).
- The desktop app has several databases in one window, files and databases on other computers. **Databases** on the left side lists them with
  their collections. **Add a database** opens or creates one, and the app shows the list again after its next start, see
  [Several databases in one window](docs/install.md#several-databases-in-one-window).
- A web page of a chart, a live frame and a live view say when their numbers are rounded, and how. Before, 18,646 was shown as 18,600
  without a word. The commands say it before you confirm. The numbers are the same as before.
- `honk docs` prints the documents of this version, or one section of them, and searches in them.
- The tool `docs` of `honk mcp` and of the server gives `cite`, the text with which an agent names the section of a statement, and `more`
  for the other sections of a page.
- `query` of `honk mcp` and of the server has `cite`: a text for each record of the answer, or one for the query, so that a person can check a statement.
  A citation has no value of a record and gives no access, see [Cite a record or a query](docs/mcp.md#cite-a-record-or-a-query).
- `--web-address` of `honk mcp` and `honk serve` turns these citations into links that open the section in the web app.
- `honk undo` with `ssh://HOST` says how many records it took back. The answer of the server has the number in `undone_records`, which is a
  draft. `honk write` gives the position of an error in a line with a file too.
- On Linux with ext4 or XFS, a program that saves many small changes one after the other needs less time for each. The promise is the same: a
  write that got its answer is on the disk.
- `honk schema apply` with `ssh://HOST` also asks before the older `set_triggers` and `set_schedules` for all records.

New installers, see [Install](docs/install.md):

- A disk image for a Mac with an Apple processor has the app and the command. A Debian package installs the server as a service on Ubuntu and
  Debian. There is no public download yet: `scripts/release.sh build` makes both files.
- The Debian package has a [backup each hour](docs/install.md#back-up-each-hour) and a service that gets the key of an encrypted database at the start. Each has
  a user of its own, and both are off until you write their settings in `/etc/honkdb`. The scripts `deploy/honk-backup.sh` and
  `deploy/honk-key.sh` for a container are gone.
- `honk serve` tells systemd when it has its port, for a service with `Type=notify`.
- `honk serve --backup-group-read` lets the group of the folder read each finished backup.
- The [guides for a cloud](docs/deploy.md) install this package directly on the machine, as a service. Docker is only for local development.

New in the web app:

- The new look of the desktop app is here too. **Add field**, **Rename**, **Rules and indexes**, **Choices, currency and numbers** and **Load again**
  are in the menu with three dots beside **Add a record**. **Change password** and **Sign out** are in the menu beside your name.
- **Help** shows the documents without the internet. It searches, opens the section that an agent cites, and runs an example on your data.
  A message about a wrong query has a link to the common mistakes.
- **Go to** and **Help** open the record that an agent cites, mark the cited fields, and say if they changed since then.
- **Ask a query** shows the codes of signs in a query that nobody can see.
- **Values and time zone** in **Ask a query**, also in the desktop app, takes the values for the names with a `$`, as JSON, and a time zone for one query. The values of a
  citation go there on their own.

New in the desktop app:

- **Knowledge** shows the notes of agents as a graph in 3D and as a list, with their links and the records that they are about. A question shows the notes that an agent
  gets, in their order. A record and a table show which notes there are, and you can add, correct and delete one, see
  [the memory](docs/memory.md#see-and-correct-the-notes-in-the-desktop-app). It works for a database file, and not yet over SSH.
  The app has the same small model as the command, so it is 23 MB larger too, and its questions find the same notes.
- When changes that are not saved stop another action, the reason is over the form, and not at its end. Fields differ more from what is behind them, here and in the
  web app. A name that is too long for its line ends with `…`, and the pointer shows all of it.
- The app keeps the theme that you select, also after a restart. **Use the theme of the system** in **Go to** goes back to the one of your computer, which is also the
  one without a choice. After you close a database, the window shows another one that is open.
- When a crash stopped an export, its part `FILE.part` stays and stops the next export to that file. The error now says so, and what to do.
- The app has a new look: a quiet warm gray in place of the dark purple, one sheet for the content, and red only on the main button and on the
  answer of a chart. Exported pages have the same colors.
- **Rules**, **Rename**, **New field** and **Faster searches** of a collection are in the menu with three dots beside **Add record**, and **Delete**
  of a record is in the same menu of the record. **Time zone** and **Close database** are in the menu of the database at the top left. **Go to** has
  **Rules**, **Rename**, **New field**, **Faster searches** and **Time zone** too.
- A field with a list of choices shows a colored dot in front of each value.
- **Help** shows the same documents as the web app, with the same search and citations. An example that fits your data has a button that runs it.
  The query page has links to the guide, the common mistakes and the list of functions.
- **Go to** and **Help** open a record that an agent cites, mark the cited fields, and say if they changed since then. A cited query goes into the
  editor and waits there. The editor shows the codes of signs that nobody can see.
- The app does not stop any more when you run a shorter query directly after one with an error.

Changed:

- A new field or collection cannot have a name that a query reads as a word, such as `And` for a field or `select` for a collection. A file
  that has such a name already still opens.
- The checks, calculated fields, defaults and roles of one change have 30 seconds together when the change comes through the server or
  `honk mcp`. After that, the change fails with `query_timeout` and saves nothing. A new check reads all records of its collection in this
  time.

**What to do:** HonkDB 0.2.0 and older cannot open a file that had a pattern in a saved rule, also when the rule is gone. Make a backup before
you save the first one when you perhaps need an older version again.

## Not released: 0.2.0

New in the server, see [the API](docs/api/README.md):

- `Idempotency-Key`: a client that got no answer to `/v1/write` or `/v1/load` can send it again, and it runs only once.
  A clock of the computer that jumps forward does not end a key early while the server runs.
- `/v1/load` can create a collection with `create` in its first line, and `ref` gives a new record a label for links in the same load. Both are drafts.
- An error of `/v1/load` about a broken link has the `position` of its line, and never an id.
- `null` as the `expected` of a change is an error now, as an empty object is. Before, the server saved such a change without a comparison.
- `Honk-Request-Check`: the server sends the value of this header back. Some builds with the number 0.1.0 do that already. An SDK always sends the
  header. When the value in the answer is missing or wrong, the result is unknown, whatever the version is. `request_check` in `/v1/info` is only
  information.
- `commit` in `/v1/info`, and in `honk --version`: the commit of the source, or `unknown` for a build without a git repository.
- The changes of one request can read and write 128 MiB of records, and no new change starts after 30 seconds. More get `422 write_too_large`, and
  nothing is saved. `write_work_bytes` in `/v1/info` has the number. A load can have more. Send fewer changes in one request.
- A file in an answer has the member `sha256`, also in an export and in the history, and `GET /v1/file` has the header `Honk-File-Sha256`. A
  program that refuses unknown members needs a change. Keep an export with hashes as private as the files.
- `PUT /v1/file` can replace only the file that the client read, with `expected` in the address and the hash in the header `Honk-File-Expected`.
  `expected` in `/v1/write` and in the tool `write` takes the hash of a file too. Before, a file there was an error. This is a draft.
- The first change whose `expected` has a different value stops the request. An error that only a later change would find is not in the answer.
- `add_fields` adds fields to a collection that exists, in `/v1/write` and the tool `write`, with a value for the records that are there in `fill`. When a
  role can use the collection, the request needs `roles_can_use`. This is a draft. A program that keeps the fields of a collection must read them again.
- `rename_field` and `rename_collection` give a field or a collection [another name](docs/fields.md#rename-a-field-or-a-collection), in `/v1/write` and the
  tool `write`. Links and saved rules keep their meaning. The file keeps the old names: a second use gets `409 name_retired`, and only the owner can
  permit it with `reuse_names`. The other new codes are `same_name`, `owner_only` and `too_many_renames`. The history shows the owner a rename in `renamed`.
  This is a draft.
- The file also keeps the name of a computed field that `set_computed` removes. A new field cannot have it without `reuse_names`.
- The dry run of an `admin` has `roles_changed`: the roles that can show other records after a change of a computed field, a list of choices, a currency or
  the time zone.
- A database opens when the rule of a role does not work. The clients of this role get an error for each request, and all others work. `honk check`, the
  log of the server and `describe` for the owner name the role. Before, nobody could open the file. Until the owner corrects the role, only the owner can
  add or rename fields and collections.
- When a new field makes such a role work again, the owner must say yes first: with `roles_can_use` in `add_fields`, with `--roles-can-use` in
  `honk field add` and `honk import`, and with a checkbox in the import of the app. The question names the role and what it can read and write.
- A client whose role is gone gets the error `the role of this client does not work`. Before, the error had the name of the role. The server looks at the
  role before the body of the request, so a wrong body gives the same error.
- `/v1/describe` and the MCP tool `describe` show the roles and their rules only to the owner. Before, each client without a role of the database saw them.
- The dry run of a load with `create` has `roles_changed` for an `admin`, as `/v1/write` does.
- A repeated write whose client lost its right or its role gets `409 saved_answer_unavailable`: the write is saved, and its answer can't be shown. Before, the
  client got the error of a new write.
- An undo of a change that also changed the schema has `schema_kept` in its dry run and in its answer: the records have their earlier values, and a new
  field stays. An undo that fails because of a new required field says that the schema changed.
- The hint of `write_too_large` also names `honk undo`, for an undo that needs more memory than the server has for it.
- The answer to `purge` and `remove_history` has `note`. `honk purge`, `honk history --keep none` and "Delete for ever" in the app say the same: run
  `honk upgrade`, make a new backup and check it with `honk check`, then delete all older copies, also `.before-upgrade`. But keep a
  damaged file, also one that is now `.before-restore`, while newer data can be only in it. The new page
  [After a purge or a deleted history](docs/after-purge.md) has the steps.
- A new field, computed field or collection cannot have the name `True`, `NULL` or `Not` in any letter case, and a new link cannot have the name `old` or
  `new`. Before, only the lower-case names were refused. A database that has such a name still opens.
- `set_rules` refuses to make a field required when a trigger or a scheduled action adds records to the collection without a value for it.

- The memory: notes that people and agents keep in the database, see [Memory](docs/memory.md). `/v1/write` has the operations `remember`, `forget` and
  `create_memory`, `POST /v1/recall` finds notes, and an agent has the tools `recall`, `remember` and `forget`. `describe` shows the pinned notes of the owner.
  Only the owner makes the memory. **After that, an earlier version of HonkDB cannot open the file.** This is a draft.

New in the commands:

- `honk memory` saves, finds and deletes notes.
- A note can have `links` to other notes, and a recall that finds one of them also finds the others.
- A note can be about one `record` of a collection, such as one customer, and it can cite the records that show why it is true, such as `orders/17`.
  Only a client that can read the record gets the note. A purge of the record removes them too, also when the record itself is already gone.
- A recall with a `record` starts there: it finds the notes about the record, about the records that it links to, about its collection and about the database. `ids` reads single
  notes, and `steps` shows how the recall found each note.
- **Search by meaning, without any setup.** HonkDB has a small English model, and gives each note and each question its meaning on your computer: "when do shipments arrive in Paris?" finds
  "Parcels to France need five days." The program is 23 MB larger, see [The meaning of a text](docs/memory.md#the-meaning-of-a-text).
- The memory can have 100,000 notes, and a question over 99,000 took 7 ms in our test, and 26 ms with the meaning. [The mathematics of a recall](docs/memory-search.md) says what is proven about the answer.
- A program can send a `vector` with a note and with a question, from its own model. A recall then compares meanings too.
- A server keeps a copy of the notes in memory, so a recall in 10,000 notes takes about 1 ms and not 18 ms.
- `honk field add` adds a field. `honk import` asks to add a field for a column that the collection does not have, and a recipe keeps the answer with
  the line `new fields`. The app shows these fields and the roles that can use them, and waits for a yes. It asks again,
  and saves nothing, when all rows of a large file give another type than the first 5,000.
- `honk field rename` and `honk collection rename` give another name. They show what changes, and ask first.
- `honk user add` tells when the database does not have the role, or when it cannot look.
- `honk repair --remove` keeps the names of the computed fields that it removes, and tells when the list of old names is full.
- `honk serve` shows a warning when it runs as `root`.
- An import with `update by` in the command and the app says how many files of records it replaced.

New in the web app, see [the guide](docs/web.md#files-and-pictures):

- `honk web` lets people use a database of `honk serve` in a browser on the same computer. `honk web-account` adds, shows and removes these
  people. Both commands are new.
- A record shows its files. You can add, replace, download and remove a file, and see PNG, JPEG, GIF and WebP pictures.
- When two people change the file of a record at the same moment, only one change is saved, and the other person gets a message.
  The deletion of a record also stops when one of its files is another one now.
- Before an upload, the page warns when it finds a place in a photo.
- A record of a collection with only `json` and `file` fields can be deleted.
- A computed field that shows a file has no buttons, because only the stored field can give and change it.
- **Ask a query**: Tab fills in the suggestion that has the hint **Press Tab to autofill**.
- **Add field** above the records adds fields to a collection. Before it saves, it shows the records that get a value, and that roles can read or
  write the field. An open form keeps its texts and gets the new fields.
- **Rename** above the records gives a collection or a field another name. Before it saves, it shows how many links and saved rules get the name.
- The window for choices and currencies can also start automatic numbers in a text field that exists.
- **Ask a query** also suggests `upper`, `weekday`, `date` and `has`.
- An account that can only read does not get **Import a file**.
- A computer that sleeps while a page renews its session does not have to sign in again.
- `honk web-view DB` opens a database in the browser with one command, see [the guide](docs/web.md#open-a-database-with-one-command).

New in the desktop app:

- **Ask a query**: Tab fills in the first suggestion, and Escape closes the suggestions. A hint shows when Tab does that.
- When a record changed while a person edited it, the form saves nothing and marks each field that changed. An edited field shows the value that is
  saved now, and each other field gets its new value. The person can save again or discard the edits. A save writes only the fields that the person changed.
- A field that is added to a collection while a form is open appears in this form. A save of the form does not change its value.
- An open form stays at its record when the collection or a field gets another name.
- A record that changed after a click on **Delete** is not deleted. The app shows the new values first.
- **New field** adds a field to a collection that exists. Before it saves, it shows the records that get a value, and the roles that can read and write
  the field.
- **Open Web view** opens the web app for the database, and signs you in. The database is closed in the desktop app until you select **Stop**.
  An encrypted database cannot do this yet.
- **Rename** gives a collection or a field another name. Before it saves, it shows the links and the saved rules that get the name.
- **Delete the history** on the page **History** removes all earlier values and stops the history. It asks for a yes before, because nobody can undo
  this. Then follow [After a purge or a deleted history](docs/after-purge.md).
- After **Delete for ever** or **Delete the history**, the result on **Ask a query** goes away, because it can show removed values. The text of the query stays.
- When an internal fault stops an import, an export, a query or the work of a dialog, the app says so. Before, it waited for ever. After a change, it
  says that nobody knows if the change was saved, and what to do.
- **Ask a query** also suggests `upper`, `weekday`, `date` and `has`.

New for agents, see [pictures](docs/mcp.md#pictures):

- `read_file` returns a PNG, JPEG, GIF or WebP with one frame as an image, up to 3,500,000 bytes and 8000 x 8000 pixels. Before, a small one came in
  base64 and a larger one gave an error. A picture with more than one frame gives an error now. All other files come as before.
  The answer with an image has no `sha256`.

New in HonkQuery:

- A number can have an exponent: `where part < 1.5e-7`.

New in the desktop app and the web app:

- The Plot page makes a plot from the fields that you select, for a collection or for the result of a query: one number, bars, a line, an area, a
  progression, a pie, points, a histogram or a table of colors. **Open as a plot** opens most of the automatic charts there.
- **Export this chart** saves a plot or an automatic chart as a PNG or SVG picture, as a web page without a script, or as CSV. The window lists the
  fields in the file.
- A 3D view is saved as a PNG picture, as a web page that a reader can turn, or as CSV.
- A web page of a chart needs nothing from the internet, and the window shows the code that puts it in another page.

New in the `honk` command:

- `honk frames` shows a plot or a 3D view in the page of a website, and reads new numbers again and again, see [live frames](docs/frames.md). It
  works only on this computer, with macOS or Linux, and not on Windows. It is off until you start it. You prepare a frame in the window
  **Export this chart**, and a command shows what other people will see and asks before it publishes. Everybody with a pass from the website can see
  and copy the numbers.

Corrected:

- A program that closes a database can open it again at once, also while it starts another program. Before, it sometimes got the error "the database is
  open in another process".
- An import with `update by` in the command and the app refuses an empty cell that would remove the file of a record. Before, it removed the file without
  a warning. A cell with a file still replaces the earlier one.
- A `float` that a client sends as a JSON number keeps its exact value. Before, the last digit of a number with 16 or 17 digits could change, `expected`
  could refuse an unchanged value, and the server refused the largest float in the form of its own answers.
- A number in a `json` field keeps all its digits and its form, in `/v1/write`, `/v1/load`, `/mcp` and `honk mcp`. Before, a number with a fraction,
  an exponent or more digits than 64 bits was rounded to a float. An import of a file and a `default` still round it. A number in a `json` field has at
  most 1,000 digits and an exponent from -400 to 400. Others get `400 invalid_value`, because some programs cannot read them.
- A new `json` value has at most 64 lists and objects in each other, also in an import, a default, a trigger and a
  program that uses the library. Before, only a request to the server had this limit. Older records stay as they are, and their other fields can
  change. An undo gives back a deeper value too, but a trigger cannot copy one.
- A query compares a `float` with the nearest float of the number in its text. Before, a number above nine million with a fraction could become a
  neighbour of it, and find nothing.
- `sum` and `avg` of a `float` give an error when the sum is too large. Before, the sum started again at the next record, or was 0.
- The negative zero of a `float` is `-0.0` in an answer and an export. Before, it was `-0`, and a JSON parser such as the one of Python read that as the
  integer 0.
- The `version` of `/v1/schema` for a token with a role of the database also changes when the rule of this role changes. It is another one after each
  start of the server.
- `honk export` and the app put quotes around a CSV text that has a semicolon or a tab. Each CSV reader gives the same text as before.
- An error that repeats a name or a value of the client has at most the first 200 bytes of it, and `…`.
- A write of an agent over HTTP and a new file use the places for writes. Before, they used the places for queries while they waited for another write.
- A write that is refused because of another write, such as `409 record_changed`, gets its answer after the other write is saved. Before, a client that
  read the record at once could still find the old value and be refused again.
- One token can use at most half of the memory for answers that the tokens without the role `admin` share, and an agent uses less of it. For this, a
  server with less than 384 MiB keeps 48 MiB for answers, and a query there has less memory: with 256 MiB, about 6 MiB in place of 10 MiB.
- One token can use at most half of the memory for complete requests too. A server with less than 512 MiB of memory therefore takes requests of
  1 MiB with 120,000 values, in place of 4 MiB with 200,000. `request_bytes` in `/v1/info` has the number of the server. With 512 to 682 MiB, a query has less
  memory: with 512 MiB, about 24 MiB in place of 30 MiB.
- When the disk fails at the end of a commit, the answer to a write is always `500 internal`, and the tool `write` says that the outcome is unknown.
  `honk mcp` then stops after this answer, as `honk serve` does. Start HonkDB again, and look at the data before you send the write again.
  `507 disk_full` is only for a disk that is full before the commit, and then nothing is saved.

**What to do:** after the first write with an `Idempotency-Key`, HonkDB 0.1.0 cannot open the database any more. Make a backup before it when you
perhaps need 0.1.0 again.

After the first rename of a field or a collection, or the first removal of a computed field, HonkDB 0.1.0 and earlier builds of 0.2.0 cannot open the
database any more, also when you take the change back. Make a backup before it.

A saved rule with an exponent, such as `1.5e-7` in a trigger, a role, a schedule, a check, a default or a calculated field, also needs 0.2.0. HonkDB
0.1.0 does not open a file that had such a rule, also when the rule is gone. Write the number without an exponent when you perhaps need 0.1.0 again.

## Not released: 0.1.0

The first version. It has:

- A database in one file, with commits that survive a power cut, snapshots, a check and backups.
- HonkQuery, with links between collections, groups, and data of an earlier time.
- Choices, money, dates with a time zone, appointments, files, automatic numbers, defaults, calculated fields,
  and rules for required, unique and valid values.
- Triggers, scheduled actions, a history with undo, and roles with rules for records.
- Encryption of the file, which is **experimental**.
- The desktop app, the `honk` command, a server with TLS and tokens, and an MCP server for agents.
- Guides for AWS, Google Cloud and Azure.
