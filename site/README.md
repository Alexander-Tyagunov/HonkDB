# The website

One page that explains HonkDB, pages for the download, the SDKs and the tools, and the documents. It is plain HTML, CSS and JavaScript, with no library.
Nothing publishes it.

```bash
python3 scripts/site.py serve
```

- `index.html` has all of the text. It is complete without JavaScript.
- `boot.js` chooses between the moving scene and the still pictures, before the first paint. The pictures are for
  people who ask their system for less motion, and for computers with little memory, few cores or no WebGL 2.
- `theme.js` runs first on every page. It adds the list with the themes System, Light and Dark, and stores a choice of
  light or dark in the browser. Without it, or without a choice, the pages follow the system.
- `main.js` moves the scene with the scroll. It draws only when something changes. After 40 slow frames it lowers
  the quality, and after three times it shows the pictures.
- `scene.js` draws the dots. `goose.js` reads the goose: 11,800 points on the surface of a 3D model from `goose.bin`, and
  the colors and the moving parts from `goose.json`. `goose.bin` also has a coarse mesh just inside the points. The scene
  draws the distance of that mesh into a texture first, and then hides each dot that is behind it.
- `orders.bin` has the total, the status and the country of the 31,500 orders of `honk demo`. So each dot is a
  real order of the demo shop. Its height in the mountains is its total: the orders and the places are both sorted,
  so the largest order gets the highest place. The height of a column is the revenue of the country.
- `copy.js` adds the buttons that copy an example.
- `_headers` has the security headers. The script adds the rules for the cache and for the pages as Markdown.
- `docs.css` is for the documents. Their pages are not in this folder: `scripts/site_docs.py` makes them from
  `docs/`, with the text and the addresses of the help in the apps. The website also has the HTTP API, the SDKs and
  the list of changes.
- `docs.js` is the search in the documents. It loads all sections at the first search, and `find.js` looks at every
  one, so it misses no section that has all of the words. The documents work without them.
- `live.js` puts the newest public versions and the result of the automatic tests into the elements with `data-live`, see below.
- `pages/` has the text of `download.html`, `sdk.html`, `tools.html`, `status.html` and `404.html`, and the links at the end of each page.

`python3 scripts/site.py build FOLDER https://example.com` writes the complete website for that address to a new
folder. Publish that folder, because the links to the documents lead nowhere in `site/`. With the address, the pages
have a preview picture for chats, there is a `sitemap.xml`, and the links have no `.html`, because Cloudflare sends
visitors to the short address anyway. Without the address, the pages work too.

With the address, each file that a page loads also gets a new name in the folder `a`, such as `a/style.c09ba5b21ed20481.css`.
The digits are the start of the SHA-256 of the file. So a browser can keep the file for a year without a question, and a
changed file has another name. `scripts/site_names.py` explains why this is safe. `scripts/site_search.py` has the
titles and descriptions that search engines show, and the facts about the program for them. The date of a page in
`sitemap.xml` is the day of the last commit that changed its text.

Give the folder of the website that is online as the last value. The new folder then also has the files that its pages
load, for visitors who still have an old page open:

```bash
python3 scripts/site.py build FOLDER https://honkdb.com release.json PREVIOUS
```

For agents, the folder has `llms.txt`, `llms-full.txt`, `docs/docs.json` and each page as Markdown.

## The downloads

`scripts/site_release.py` puts the files, their sizes and checksums, and the packages of the clients into `pages/download.html`,
`pages/sdk.html` and the pages of the clients. They come from a JSON file that belongs to the release, and its form is at the start of the script:

```bash
python3 scripts/site.py build FOLDER https://honkdb.com release.json
```

It refuses an address outside of this release, a wrong checksum, and each command or package that is not in its table. Without the file, the pages
say how to build HonkDB. After a new release, build the website again with the new file.

## The live versions

The pages have the versions of the day of the build. In the browser, `live.js` asks `/status.json` one time after the page is complete, and shows newer
versions, never older ones, also inside the commands for Go and Java. Without an answer, or with a wrong one, the texts of the page stay. The files on `download.html`
never change this way, because their checksums need a review. The page only says that a newer version is out.

`/status.json` comes from a small Worker of Cloudflare in `packaging/website/status`, and it is the only code on the host. Every 15 minutes it asks
GitHub, the image registry and the five package registries, and it keeps the last good answers:

- The sources get at most 864 requests a day, for any number of visitors, because a visitor only reads the stored answers. The address of a visitor goes
  to none of them.
- A source that does not answer changes only its own value: the last one stays, a version for 7 days and the result of the tests for 6 hours. Then
  the pages show their own text.
- A new version is on a page after at most 15 minutes, the time that Cloudflare needs to copy the store, and 5 minutes in the cache of the browser.

The test compares the Worker with a simple model over 3,000 rounds with random failures:

```bash
node --test packaging/website/status/worker.test.js
```

The free plan of Cloudflare allows 100,000 requests a day to this address. Above it, only the live versions are missing, because the website itself has
no code.

## Make the goose again

The scripts are in `assets/mascot/goose/`. `goose.py` is the model, `export.py` makes `goose.bin` and `goose.json`,
`flat.py` draws `img/icon.svg` as `app-icon-tiny.svg`, and `hero.py` renders the picture for `img/goose.webp`.
They need Blender as a Python package, and nothing in the product uses them. With Python 3.13 and these versions,
`export.py` makes exactly the files in `site/`:

```bash
pip install bpy==5.3.1 scipy==1.18.1 pillow==13.0.0
python3 assets/mascot/goose/export.py site
```

`export.py` also writes two pictures for a look at the result. Do not add them to `site/`.

## The host must send the headers

Do not publish the page on a host that cannot send all of the headers in `_headers`. The page has its content policy
and its referrer policy in `meta` elements too, but a browser ignores `frame-ancestors` there, and the other
headers have no `meta` form. Without them, another site can show the page in a frame.

Cloudflare Pages and Netlify read `_headers`. We found no support for it on GitHub Pages. On another host, put the
same headers in its settings. After the page is online, compare the answer of the host with `_headers`:

```bash
curl -sI https://YOUR-HOST/
```

`README.md` and `_headers` are for the people who work on the page. The host does not need to serve them.

Publish from a clean checkout of the reviewed commit. The check reads the files on the disk and not the commit, so it
cannot see that they differ. These commands must print nothing before you build `honk` and run the check:

```bash
git status --porcelain --ignored
git ls-files -v | grep '^[a-zS]'
```

The check also refuses files in the root of the repository that a host can read, such as `netlify.toml`,
`wrangler.toml` and `functions/`. They can change the headers or run code.

## Check the page

Before a commit that changes the page, the demo shop or a query of the page:

```bash
python3 scripts/site.py check target/release/honk
```

Before each release, `python3 scripts/site.py links` opens the addresses of other sites and lists the dead ones.

The check runs the queries of the page and compares each number. It compares the policy, the headers, the links to other
sites and the files in `site/` with fixed lists in the script. So a new file needs a new line there. The page can
use only the elements and attributes on a list, and no comments, because Python and a browser can disagree on where a
comment ends.

A change of any file that a visitor loads needs a new SHA-256 in the script, and the check prints it. Read the change
first: the content policy does not stop a script that sends a visitor to another site. The check compares `orders.bin`
with the demo shop instead. It also looks for tokens, keys, home folders and downloads that go into a shell, and the
first view must stay below 400 kB.

Two rules catch simple mistakes only: the one for a download that goes into a shell, and the one for addresses of
other hosts in CSS, JavaScript and SVG. Another spelling can pass them. The real protection is the SHA-256 together
with a careful review of the change.

The times in the table come from [docs/release-ready.md](../docs/release-ready.md).

The still pictures `img/step-*.webp` are photos of the scene without its text, and `img/social.jpg` is the preview for
chats. Take them again when the scene changes. `img/app-*.webp` are parts of the pictures that `take_screenshots`
makes, see `CLAUDE.md`.

## The fonts

Both fonts have the [SIL Open Font License 1.1](https://openfontlicense.org), and neither licence reserves a font
name. The licence text is next to each font.

| File | Font and version | Source | Project |
| --- | --- | --- | --- |
| `fonts/inter.woff2` | Inter 4.001 | `crates/honk-app/assets/InterVariable.ttf` | <https://github.com/rsms/inter> |
| `fonts/jetbrains-mono.woff2` | JetBrains Mono 2.304 | `crates/honk-app/assets/JetBrainsMonoVariable.ttf` | <https://github.com/JetBrains/JetBrainsMono> |

They have only the characters and the weights that the page needs. We made them with fonttools 4.69.1 and brotli 1.2.1:

```bash
A=crates/honk-app/assets
fonttools varLib.instancer $A/InterVariable.ttf wght=400:700 -o inter.ttf
fonttools varLib.instancer $A/JetBrainsMonoVariable.ttf wght=450 -o mono.ttf
pyftsubset inter.ttf --flavor=woff2 --output-file=site/fonts/inter.woff2 \
  --layout-features=kern,liga,calt,tnum,ccmp,locl,mark \
  --unicodes=U+0020-007E,U+00A0-00FF,U+2013,U+2014,U+2018-201D,U+2022,U+2026,U+20AC,U+00B5,U+03BC,U+2192
pyftsubset mono.ttf --flavor=woff2 --output-file=site/fonts/jetbrains-mono.woff2 \
  --layout-features=kern,ccmp --unicodes=U+0020-007E
```

A new file differs from this one only in the time that it stores, so its SHA-256 changes too.
