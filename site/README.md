# The website

One page that explains LobsterDB. It is plain HTML, CSS and JavaScript, with no library and no build step.
Nothing publishes it.

```bash
python3 scripts/site.py serve
```

- `index.html` has all of the text. It is complete without JavaScript.
- `boot.js` chooses between the moving scene and the still pictures, before the first paint. The pictures are for
  people who ask their system for less motion, and for computers with little memory, few cores or no WebGL 2.
- `main.js` moves the scene with the scroll. It draws only when something changes. After 40 slow frames it lowers
  the quality, and after three times it shows the pictures.
- `scene.js` draws the blocks. `lobster.js` makes a solid model from the shapes of
  `assets/mascot/night-rider.svg`.
- `orders.bin` has the total, the status and the country of the 31,500 orders of `lobster demo`. So each block is
  a real order of the demo shop, and the volume of a tower is its revenue.
- `_headers` has the security headers.

## The host must send the headers

Do not publish the page on a host that cannot send all of the headers in `_headers`. The page has its content policy
and its referrer policy in `meta` elements too, but a browser ignores `frame-ancestors` there, and the other three
headers have no `meta` form. Without them, another site can show the page in a frame.

Cloudflare Pages and Netlify read `_headers`. We found no support for it on GitHub Pages. On another host, put the
same headers in its settings. After the page is online, compare the answer of the host with `_headers`:

```bash
curl -sI https://YOUR-HOST/
```

`README.md` and `_headers` are for the people who work on the page. The host does not need to serve them.

## Check the page

Before a commit that changes the page, the demo shop or a query of the page:

```bash
python3 scripts/site.py check target/release/lobster
```

It runs the queries of the page and compares each number. It compares the policy, the headers, the links to other
sites and the files in `site/` with fixed lists in the script. So a new file needs a new line there. It looks for
tokens, keys and home folders in each file, and the first view must stay below 400 kB. The times in the table come from
[docs/release-ready.md](../docs/release-ready.md).

The still pictures `img/step-*.webp` are photos of the scene without its text. Take them again when the scene changes.
