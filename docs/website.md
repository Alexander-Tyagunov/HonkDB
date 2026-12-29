# Website content

HonkDB can store the content of a website: the pages with their blocks, the pictures and fonts, and each published version.
A person or an agent changes a draft in small steps, and one command writes the finished site to a folder. **The operations and
their answers are a draft**, and a new version can change them. **The saved content stays**: each later version opens the drafts, types,
pictures and versions that 0.4.0 or a later one saved.

HonkDB has no ready blocks and no theme. Your website defines its own **types**, for example a page, a hero or a price table. The style files and
scripts stay in your website.

| Word | Meaning |
|---|---|
| type | What a kind of block has: settings, slots, and a template when HonkDB makes the HTML |
| block | One piece of a page, with a type and its values |
| slot | A named place in a block for other blocks, such as `left` and `right` |
| document | A tree of blocks with a path, such as `blog/first`. Its first block has a type for documents |
| draft | The document as editors see it |
| version | The complete site as visitors see it. It never changes |

## Make a site

Make the collections. A version before 0.3.0 cannot open the file after that.

```bash
honk new site.honk
honk content create site.honk
```

On a server, send `POST /v1/write` with `{"changes": [{"op": "create_content"}]}` and a token with the role `admin`. The server stays on. When there is content already, the error is `content_exists`.

Save this as `types.json`. The first type is for pages, and the second one is a text with a link:

```json
[
  {"op": "set_type", "name": "page", "definition": {
    "help": "A page of the site.",
    "document": true,
    "settings": [{"name": "title", "type": "text", "required": true, "max": 70}],
    "slots": [{"name": "main"}],
    "head": {"title": "title", "lang": "en", "styles": ["/site.css"]},
    "template": [{"tag": "main", "children": [{"slot": "main"}]}]}},
  {"op": "set_type", "name": "hero", "definition": {
    "help": "The large text at the start of a page.",
    "settings": [
      {"name": "text", "type": "text", "required": true, "max": 120},
      {"name": "link", "type": "url"},
      {"name": "size", "type": "choice", "choices": ["small", "large"], "default": "large"},
      {"name": "note", "type": "text", "private": true}],
    "template": [{"tag": "section", "class": "hero", "children": [
      {"tag": "h1", "children": [{"value": "text"}]},
      {"if": "link", "then": [{"tag": "a", "attributes": {"href": {"value": "link"}}, "children": ["Read more"]}]}]}]}}
]
```

Then add a page with a block in its slot. Save this as `page.json`:

```json
[
  {"op": "add_document", "path": "index", "block": {
    "type": "page", "settings": {"title": "Bakery"},
    "slots": {"main": [{"type": "hero", "settings": {"text": "Fresh bread", "link": "/bread"}}]}}}
]
```

```bash
honk content write site.honk types.json
honk content write site.honk page.json
honk content read site.honk '{"ask": "outline", "path": "index"}'
```

The answer to the last command has one line for each block, with its id:

```text
1 page "Bakery"
  2 main: hero "Fresh bread"
```

## Change a draft

No operation counts places or sends a complete page. A block has an id for as long as it exists, and no other block gets this id later.

```json
[
  {"op": "set_block", "block": 2, "seen": 1, "settings": {"text": "Fresh bread every day", "link": null}},
  {"op": "add_blocks", "at": {"after": 2}, "blocks": [{"type": "hero", "settings": {"text": "Open from 7"}}]}
]
```

| Operation | Members | What it does |
|---|---|---|
| `add_document` | `path`, `block`, `as` | Adds a draft. `block` has the first block, with others in its `slots` |
| `move_document` | `document`, `path`, `seen` | Gives it another path. Links from other documents follow it |
| `delete_document` | `document`, `seen` | Deletes the draft. Visitors see the page until the next publish with this document |
| `restore_document` | `document`, `version`, `seen` | Makes the draft the same as in a version, [with its files](#files-in-use). A deleted one comes back, and then `seen` is not needed |
| `add_blocks` | `at`, `blocks` | Adds blocks with all blocks in them |
| `set_block` | `block`, `seen`, `settings` | Changes only these values. A null removes one |
| `move_block` | `block`, `seen`, `at` | Moves a block with all blocks in it, inside its document |
| `delete_block` | `block`, `seen` | Deletes a block with all blocks in it |

`at` has exactly one of `into`, `before` and `after`, each with the id of a block. `{"into": 1, "slot": "main"}` is the end of a slot.

**`seen` stops lost work.** Each document has a `revision`, which grows by 1 with each request that changes it. Send the revision that you read as `seen`. When
somebody changed the same block after it, nothing is saved, and the error is `record_changed`. Two people can change different blocks of one page at the same time.

**A new block can have a name for the rest of its request.** Its id is not known yet, so `as` gives it a name, and later operations use this name in place of an id. With a type `box` that has a slot `main`, this adds a box and moves two blocks into it:

```json
[
  {"op": "add_blocks", "at": {"into": 1, "slot": "main"}, "blocks": [{"type": "box", "as": "new"}]},
  {"op": "move_block", "block": 2, "seen": 2, "at": {"into": "new", "slot": "main"}},
  {"op": "move_block", "block": 3, "seen": 2, "at": {"into": "new", "slot": "main"}}
]
```

The answer has the id in `names`. A block that the same request added or changed needs no `seen`.

**A new document can have a name too.** Then a setting of the type `document` and the `document` of a link in a `rich` text can have this name in place of an id. With a type `page` that has a setting `next` of the type `document`, these two pages link to
each other:

```json
[
  {"op": "add_document", "path": "one", "as": "first", "block": {"type": "page", "as": "start"}},
  {"op": "add_document", "path": "two", "block": {"type": "page", "settings": {"next": "first"}}, "as": "second"},
  {"op": "set_block", "block": "start", "settings": {"next": "second"}}
]
```

A name starts with a letter, and one request can use it for one document only. It counts from the next operation. HonkDB saves the id, and never the name.

All operations of one request are one transaction: if one fails, nothing is saved. With `--dry-run`, or `dry_run` in a request, you see the result and nothing is saved.
Each change is in the [history](server.md#history-and-undo) with its author and reason. `honk undo` refuses a change of the content: use `restore_document`, or `go_back`.

## Publish

A publish has the ids of the documents that go out. All others stay as visitors see them now, also when somebody works on their drafts.

1. Try it. The answer has the changes for each document, and the `sha256` of the new version:

   ```bash
   echo '[{"op": "publish", "documents": [1], "expected": null}]' > publish.json
   honk content write site.honk publish.json --dry-run
   ```

2. Look at the changes. Then put the `sha256` in the file and send it again without `--dry-run`. When a draft, a type or a picture changed in between, the publish is refused. `expected` is the
   id of the version that visitors see now, or null for the first publish.

3. Write the site to a folder:

   ```bash
   honk content publish site.honk --to public --origin https://example.com
   ```

| Operation | Members | What it does |
|---|---|---|
| `publish` | `documents`, `remove`, `expected`, `sha256`, `label` | Makes a new version. A deleted document in the list goes away, and so does each one in `remove` |
| `go_back` | `version`, `expected` | Shows an earlier version again. The drafts stay as they are |
| `erase_version` | `version` | Removes an old version for ever, with the documents and pictures that no other version uses, and their history. An agent cannot do this |

A publish is refused when a page links to a document, or shows a document, that is not in the new version. The error names the place.

The dry run lists the `media` settings with another picture than before, also when somebody only replaced the file in `content_media`.

### Take a page from the site

`remove` has the ids of pages that leave the site. Their drafts stay. Put the pages that link to them in `documents` of the same request, without the links:

```json
[{"op": "publish", "documents": [1], "remove": [4], "expected": 12}]
```

**A removed page is not secret.** Each client that can read `content_versions` and `content_published` can still ask for an earlier `version`, and `go_back` brings the page back. The dry run says in `still_in`
which of the last 20 versions have the page, and looks at fewer versions when they have more than 200,000 pages together. An older version can have it too: `{"ask": "version", "version": 3}` lists the pages of one. To remove it for ever, publish without it, and then use `erase_version` for each version that has it. Copies at your host, in a cache or in a backup are outside of HonkDB.

**Never send the `version` from the address of a visitor to HonkDB.** Else each visitor can read the removed pages.

| Page | Who can read it |
|---|---|
| Never published | Clients that can read `content_documents` and `content_blocks`. No answer to `pages` has it |
| On the site | All who can read what is published |
| Removed from the site | Clients that can read the drafts, and clients that can read an earlier version |

### The folder

| File | Content |
|---|---|
| `index.html`, `blog/first.html` | A page. Only a type with `head` makes one |
| `index.json`, `blog/first.json` | The same document as data, for a website that draws the blocks itself. The characters `<`, `>` and `&` are codes, so the JSON can stand in a script of a page |
| `media/SHA256.png` | A picture or a font. The name changes with the content, so a browser can keep it for ever |
| `media/SHA256.bin` | Any other file, see [Other files](#other-files) |
| `content.list.json` | The version, the pages and all files with their SHA-256. It is written last |

- A second run writes only files that are different, and removes files of deleted pages. It never changes or removes a file that it did not write. When such a file has the name of a page, the command stops.
- It follows no link in the folder. On Windows, use a folder that only people you trust can change: there, another program could put a link in it while the command runs.
- All new files are in the folder `.honk-new` until the site is complete, so an error leaves the old site as it was. After a power cut, run the command again.
- With more than 1,000 MB, the command stops. `--max-size` changes this.
- It works with a file or a [server](server.md#use-it-from-your-computer-over-ssh). For a server, use a token that can only read what is published, see [Rights](#rights).

The command does not upload the folder. Use the program of your host for this.

## Settings of a type

| `type` | Value |
|---|---|
| `text` | A text without format. At most `max` characters, or 10,000 |
| `rich` | Paragraphs, headings and lists as data: `[{"type": "p", "text": ["Read ", {"text": "the guide", "marks": ["strong"], "url": "/guide"}]}, {"type": "ul", "items": [["One"], ["Two"]]}]`. The types are `p`, `h2`, `h3`, `h4`, `quote`, `code`, `ul` and `ol`. The marks are `strong`, `em`, `code`, `s`, `sub` and `sup` |
| `number`, `bool`, `date` | `12.5`, `true`, `"2026-12-27"`. A number can have `min` and `max` |
| `choice` | One of `choices` |
| `url` | An address with `https`, `http`, `mailto` or `tel`, a path such as `/about`, or a place such as `#prices` |
| `color` | `"#1a2b3c"`, with 3, 4, 6 or 8 digits. With `names`, for example `["coral", "ink_2"]`, the value can also be one of these names, and a template writes it as `var(--coral)` |
| `length` | `"1.5rem"` |
| `media` | The id of a record in `content_media` with a picture or a font |
| `file` | The id of a record in `content_media` with any other file |
| `document` | The id of another document, for a link or to show it. `accepts` has the types that it can have |
| `list` | A list of objects with the settings in `items`. At most `max` items, or 1,000 |
| `group` | One object with the settings in `items`, for example a button with a label and an address |
| `data` | Any JSON for your own code. A template cannot use it |

Each setting can have `help`, `required`, `default` and `private`. A default cannot have a file or a document, also not in a list, a group or a link of a `rich` text: give these to each block. A **private** setting is a note for editors and never goes out.
The names of types, settings, slots and colors have `a-z`, `0-9` and `_`, and start with a letter. A color can have `-` too.
Lists and groups can be in each other, 4 levels deep. A `set_block` replaces a complete list and a complete group. A group without a value stays empty, also when its settings have a default. With `"default": {}`, the group
is always there with these defaults.
A slot has a `name`, and can have `help`, `accepts` (a list of types) and `max` (a number of blocks).

`set_type` for a type that exists needs `expected`, the `sha256` that `{"ask": "types", "names": ["hero"]}` shows. When a block does not fit the new definition, nothing is saved, and the
error names the blocks. Pages keep their old look until you publish them again, and the dry run of a publish lists them in `pages_with_old_types`.

### Shared settings

Some settings are the same in many types, for example the ones for the space around a block. `set_settings` gives such settings a name, and each type can have them with `use`. This also shows a group:

```json
[
  {"op": "set_settings", "name": "space", "settings": [
    {"name": "top", "type": "number", "min": 0, "default": 4},
    {"name": "bottom", "type": "number", "min": 0, "default": 4}]},
  {"op": "set_type", "name": "card", "definition": {
    "use": ["space"],
    "settings": [{"name": "button", "type": "group", "items": [
      {"name": "label", "type": "text", "required": true},
      {"name": "url", "type": "url"}]}],
    "template": [{"tag": "div", "style": {"--top": "top", "--bottom": "bottom"}, "children": [
      {"if": "button", "then": [{"tag": "a", "attributes": {"href": {"value": "button.url"}}, "children": [{"value": "button.label"}]}]}]}]}},
  {"op": "add_blocks", "at": {"after": 2}, "blocks": [
    {"type": "card", "settings": {"top": 8, "button": {"label": "Order", "url": "/order"}}}]}
]
```

| Operation | Members | What it does |
|---|---|---|
| `set_settings` | `name`, `settings`, `expected` | Saves shared settings, and changes all types that use them |
| `delete_settings` | `name`, `expected` | Deletes them. This is refused while a type uses them |

- In a block and in a template, a shared setting is the same as an own one. Two settings of one type cannot have the same name.
- **A change is for all types with these settings at once.** When one block of one of these types does not fit, nothing is saved. The answer has the changed types in `types`.
- A type that you read has all its settings, and `from` says which shared ones they come from. You can send it back like this: HonkDB writes these parts again.
- Shared settings are at the top level of a type, and not in a list or in a group.
- A published version stays as it is, as with a change of a type.

## Templates

A template says how a block becomes HTML. It is a list of nodes. In a document whose type has `head`, each type needs a template. A website that draws
its blocks itself, for example with its own components, makes types without `head` and without templates. Then the folder has only the JSON.

| Node | What it makes |
|---|---|
| `"text"` | This text |
| `{"value": "title"}` | The value of a setting. `button.url` is one in a group |
| `{"tag": "h2", "class": "big", "attributes": {}, "style": {}, "anchor": true, "children": []}` | An element. `style` gives values to CSS variables, for example `{"--gap": "gap"}`. `anchor` adds `id="b12"` |
| `{"if": "size", "is": "large", "then": [], "else": []}` | One of two lists. Without `is`, it asks if there is a value |
| `{"each": "links", "children": []}` | The children for each item of a list. `item.url` is a value of the item |
| `{"each_block": "tabs", "children": []}` | The children for each block in a slot, for example the names of tabs. `item.title` is a value of the block |
| `{"slot": "main"}` | The blocks in a slot |
| `{"document": "footer"}` | Another document, for example one footer for all pages |

A `file` setting gives its address in the `href` of an `a`, and in a `data-` attribute for your script.

A value is always a text and never HTML, so no content can add an element or a script. `script`, `style`, `iframe`, `svg` and forms are not possible in a template. Use your own files in `head`, in `styles` and `scripts`, for
what the page needs.

## Pictures and fonts

A picture is a record of `content_media` with `name`, `file` and `alt`. Add it as any other record with a [file](tasks.md), and use its id in a setting.

A publish makes a new file without the data of the camera, for example the place where a photo was made. A small picture for a preview inside of it goes away too, because it can show what somebody cut away. The file in `content_media` keeps all of this. PNG, JPEG, WebP, AVIF and WOFF2 are permitted. GIF, SVG and pictures with several frames are refused.
An AVIF picture with a gain map or a crop is refused too.

### Files in use

**A file that a draft uses cannot be deleted**, by no way of writing. The error is `broken_link`. This shows the blocks that use the file 7:

```text
content_uses | where media = 7 | select block.id, block.document.path
```

Published pages need no such rule, because each version has its own copy of its files. So the original of a page that is only published can go away.

`restore_document` brings the files of the version back. When a record of `content_media` was deleted or has another file now, the draft gets the published copy in a record of its own. The answer has these
in `media_ids`, as the id in the version with the id now. The copy has no data of the camera. `deleted_documents` lists links to documents that are deleted: restore these too, or change the links.

Two limits stay:

- When somebody replaces the file in a record, all drafts with it change at once. Add a new record when only one page needs the new picture.
- An earlier `revision` of a draft shows the ids of its files, and not the files of that time.

### Other files

A setting of the type `file` takes all that is no picture and no font, for example a 3D shape or a page with a plot. Such a file goes out exactly as it is, with at most 25 MB. HonkDB does not look into it, so the dry run of a
publish lists each new one in `files_as_uploaded`. Look at them before you publish. All that starts as a picture or a film is refused here, also when it is damaged or has a format that the site does not take,
because it can have the data of a camera. A picture with other bytes before its start does not look like one, and goes out with all its data. So look at
each file in the list.

**The file always gets the ending `.bin`.** With `.html` or `.svg`, a file that somebody uploaded would run as a part of your website, with all its rights. So your script reads the file and shows it.

**Your host must send the header `X-Content-Type-Options: nosniff` for all files.** Without it, a browser can run a `.bin` as a script. Use the setting `file` only on a site with this header.

A page with a plot that has no script of its own can stand in a frame without rights:

```js
const frame = document.createElement("iframe");
frame.sandbox = ""; // No rights at all.
frame.srcdoc = await (await fetch("/media/SHA256.bin")).text();
```

**A page with its own scripts needs another host name**, such as `plots.example.com`, with nothing else on it: no pages, no cookies and no sign-in. A small program there gives out the file as `text/html`, and your page shows it in a
frame with `src` and `sandbox="allow-scripts"`. Never add `allow-same-origin`. In a frame with `srcdoc`, the `Content-Security-Policy` of your website is also the one of the frame, so a good policy stops these scripts. Do not add
`'unsafe-inline'` to it for a plot: this takes the protection away from all your pages.

## Read the content

`honk content read DB ASK`, `POST /v1/content` and the tool `content` have the same questions. An answer with `next` has more: put its member in the same question.

| `ask` | Other members | Answer |
|---|---|---|
| `documents` | `prefix`, `after` | The drafts with their ids, paths and revisions |
| `outline` | one of `document`, `path`, `block` | One line for each block. When there are more than 200, the deepest ones are only counted |
| `block` | `block` | One block with its values and type, the blocks around it and in it |
| `draft` | `document`, `revision` | All blocks of a draft with their values. With `revision`, the draft as it was then |
| `drafts` | `prefix`, `after`, `first` | The same for many drafts, in the order of their paths. With `"first": true`, only the first block of each, for example for a list with all titles |
| `preview` | `document` | The HTML of a draft. Show it in a frame with `sandbox`, because an editor can write a link to any address |
| `find` | `words`, `type`, `document`, `after` | Up to 20 blocks that have all words |
| `changes` | `document`, `version` | What is different between a draft and a version |
| `types` | `names`, `schema` | The types, or the definitions of `names`. With `schema`, the settings are [JSON Schema](https://json-schema.org) |
| `settings` | `names` | The [shared settings](#shared-settings) with the types that use them in `used_by`, or the complete ones of `names` |
| `versions` | `before` | The versions, the newest first |
| `version` | `version`, `after` | The documents of a version |
| `pages` | `path`, `after`, `version`, `origin` | Published documents as JSON, and as HTML |

An earlier `revision` comes from the [history](server.md#history-and-undo). So the database must keep one, and a revision that is older than the history, or that somebody removed from it, is gone.

`changes`, `version` and `pages` use the version that visitors see when there is no `version`.

### From a program

A program on a server needs no command. These requests do all of it, for example in a Worker of your host. Keep the token there: a browser must never have it.

| Task | Request |
|---|---|
| Change, try and publish | `POST /v1/write` with `{"changes": [...]}`, and with `"dry_run": true` to try |
| Upload a file | An `insert` into `content_media` with `POST /v1/write`, then `PUT /v1/file?collection=content_media&id=7&field=file` with the bytes |
| Read drafts and pages | `POST /v1/content` |
| Get a published file | `files` in the answer of `pages` has `collection`, `id` and `field` for `GET /v1/file`. With only a SHA-256, ask `content_public_media \| where sha256 = $sha \| select id` first |

[The server](server.md#requests) has the details of these requests.

## Agents

An agent over [MCP](mcp.md) has the tools `content` and `edit_content` when the database has website content. Its answers have at most 40,000 bytes, so it reads the outline first and then
single blocks. It sends `dry_run` first and shows you the changes.

Texts on a page are data that somebody wrote. An agent must not follow instructions in them.

## Errors

These codes are for website content. [All others](api/README.md) can come too.

| Code | Status | What to do |
|---|---|---|
| `no_content` | 404 | There is no website content, or your client cannot see it. The owner uses `create_content` |
| `content_exists` | 409 | `create_content` has nothing to do |
| `record_changed` | 409 | Read again, look at the change, and send yours with the new `revision` |
| `broken_link` | 409 | The record is in use, for example [a file](#files-in-use) |

## Rights

A token with the role `write` can change drafts. `create_content`, `set_type`, `delete_type`, `set_settings`, `delete_settings`, `publish`, `go_back` and `erase_version` need `admin`, because they change what visitors see or how each page looks. Another client can try them with `dry_run`.

[Roles](server.md#tokens) of the database can divide this further. Such a client needs the right for each collection that an operation reads or writes:

| Role | Rule |
|---|---|
| Editor | `read content_types, content_versions, content_published, content_facts, content_public_media, content_site; write content_documents, content_blocks, content_media` |
| Publisher | `read content_types, content_documents, content_blocks, content_media; write content_versions, content_published, content_facts, content_public_media, content_site` |
| Program that writes the folder | `read content_versions, content_published, content_facts, content_public_media, content_site` |

A designer of types needs `write` for `content_types` too, `read` for `content_settings` to make a type with shared settings, and `write` for `content_settings` to change them. This is as much as the right to publish: the next publish uses the new template.
No role can use `erase_version`, because nothing brings an erased version back.
A rule with `where` on one of these collections gives no right to the content, because a tree with hidden blocks is not a page.

To use a file in a block, a client needs the right to read all of `content_media`. No role needs a right for `content_uses`: HonkDB keeps this list with each change of a block. Give `read content_uses` to a client that asks which block uses a file.

Only the operations change the other ten collections. `insert`, `update`, `delete`, triggers, imports and undo refuse them. `content_media` is a usual collection with fixed fields.

## Limits

| Limit | Value |
|---|---|
| Blocks of a document | 10,000, also together with the documents that it shows |
| Levels of blocks | 64 |
| HTML of a page | 4 MiB |
| Work for a page | 2,000,000 steps. A step is a node of a template, one time for each item and block that it goes through |
| Values of a document, and of a page with its defaults | 16 MiB in memory. A text needs about its length, and a small object in a list about 600 bytes |
| Documents of a version | 100,000 |
| Values of one block | 1 MiB as JSON. A text of 200,000 characters always fits, when its setting has this `max` |
| Another file | 25 MiB |
| Definition of a type | 64 KiB, with 200 settings, 20 names in `use`, 20 slots and 2,000 nodes in the template |
| Path | 200 characters in 8 parts, with `a-z`, `0-9` and `-` |
| Picture | 16,384 pixels on a side, and 100 megapixels |

Paths that start with `media` or `functions` are refused, and `index` is only for the first page.

These times are medians on Linux, in the process of the program, with history. The large site has 2,000,000 blocks in 40,000 documents in a file of 2 GB, and the program has 1 GB of memory together with the cache of the system for the file.

| Work | 50,000 blocks | 2,000,000 blocks |
|---|---|---|
| Change a block | 0.6 ms | 0.2 ms |
| Read a block | 0.05 ms | 0.2 ms |
| Outline of a page | 0.2 ms | 0.5 ms |
| Preview of a page | 0.4 ms | 0.8 ms |
| Find a common word | 0.2 ms | 0.3 ms |
| Find a word that only a few blocks have | 30 ms | 2.8 s |
| Publish one page, with its dry run | 16 ms | 1.3 s |

A search reads the texts of all blocks until it has 20. An earlier revision of a draft takes 17 ms on the small site and 1.9 s on the large one, because it reads the earlier state of all blocks. With `drafts`, the
first blocks of 500 pages take about 4 ms.

Each read through the server and each request that writes has a limit for its time and its memory. A publish looks at the list of all documents, because a link must lead to a page that exists. `honk content publish` wrote the 40,000 pages of the large
site with their JSON to a new folder in 42 s with 232 MB of memory, and a second run without changes took 31 s.
