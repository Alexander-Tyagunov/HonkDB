# Live frames

A live frame is one chart in the page of a website. It reads new numbers again and again, and a reader can turn a 3D
view. `honk frames` is a program of its own for these charts. It is off until you start it.

**Live frames work only on this computer.** The program has no option for another address, so the reader, the website
and the database are on the same computer. To give a chart to somebody
else, export it as a web page or as a picture. To keep a chart up to date for other people, use
[live views](live-views.md).

**Everybody with a pass from your website can see and copy the numbers of the frame.**

## Publish a frame

Use a normal user for all commands here. `honk frames` refuses to run as root.

1. Make a role that can only read what the chart needs, and a token for this one frame. The token must have a last day,
   which is also the last day of the frame:

   ```bash
   honk role shop.honk chart 'read orders'
   ```

   ```bash
   ( umask 077; honk user add shop.honk order-chart --role chart --days 90 > chart.token )
   ```

2. Start the database server with a socket, as the same user:

   ```bash
   honk serve shop.honk --socket run
   ```

3. In the app or the web app, make a plot, select **Export this chart** and then **Live frame**. The window has it
   for charts that cannot be a [live view](live-views.md), such as points, and for a heatmap. Write the address of
   the website, for example `https://shop.example` or `http://localhost:3000`. The app writes a file to your folder for
   downloads and shows a command. The file has no numbers, no token and no key. It publishes nothing.

4. Run the command, with the socket and the token:

   ```bash
   honk frames publish honk-frame-1767225600 --socket run --token-file chart.token
   ```

   It shows the title, the fields, some of the numbers, the role, the website and the last day. Read them, and type
   `yes`. The command then tells the name of the frame and the file with its key.
   The groups of a linked record have its name. The field is then, for example, `customer name and id`, because the
   page shows the id too when two records have the same name. The frame keeps the field of these names, also when somebody
   later adds the field `name` to the linked records. To show the new names, use `honk frames change`.

5. Move the key to the server of your website. Remove `chart.token`, because the frame has its own copy.

6. Start the program for frames:

   ```bash
   honk frames start
   ```

An automatic chart has no **Live frame**. Select **Open as a plot** first. The few charts without this button cannot
become a live frame, and their export says so. A table of colors can also be shown as blocks in 3D. The 3D view of
single records can be prepared only in the app.

## Commands

| Command | What it does |
| --- | --- |
| `honk frames start` | Shows the published frames, at `http://frames.localhost:7710`. `--port` selects another port |
| `honk frames publish NAME` | Checks a prepared file, shows it, asks, and publishes it |
| `honk frames list` | Shows all frames |
| `honk frames test ID` | Reads the numbers of a frame now, or says why there are none. It changes nothing |
| `honk frames change ID NAME` | Shows something else in the frame. All open pages end, and the key stays the same |
| `honk frames stop ID` | Stops a frame for ever, also while the program is not running |
| `honk frames replace-key ID` | Makes a new key. The old key and its unused passes end at once. It asks if open pages end too |

The frames are in `.honk/frames` in your home folder, or in the folder of `--folder`. Only your user can open it.
They are not in the database and not in its backups.

After a stop, remove the token too, with `honk user remove`.

## What the website must do

The server of the website swaps its key for a pass, and puts the address with the pass into the page. It gets the pass
from the private socket `honk.sock` in the folder of the frames, and never from the port. **So the server of the
website must run as the same user of this computer as `honk frames start`.** A pass works one time and for 5 minutes. The page of the frame swaps it for a session of at most one hour. After this hour, the reader
must load the page of the website again. A session also ends 90 seconds after the last request of its page, for example
when the reader closed the page or when the computer slept.

1. **Keep the key on the server.** Never put it into a page, a script or an app. The program refuses a key that comes
   from a browser. If this happens, replace the key.
2. **Send the key only to the socket.** Another program can take the port while `honk frames` does not run, and it
   would then get the key. Only your user can open the folder with the socket.
3. **Ask for a new pass for each reader, and only after you know that this reader may see the chart.**
4. **Check the address before you put it into the page**, and escape it, as the example does.
5. **Send the page with `Cache-Control: no-store`.** It has the pass in it.
6. **Trust each script on this page.** A script of the page can read the pass before the frame uses it.
7. **Use the sandbox of the example.** The frame needs its scripts and its own address, and nothing else.

This example for Node.js has no dependency. Each request at the socket has the name `honk.sock` as its `Host`:

```js
import http from "node:http";
import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

const FRAME = "the name of the frame";
const SOCKET = join(homedir(), ".honk", "frames", "honk.sock");
const key = readFileSync("frame.key", "utf8").trim();
// The only form of an address that goes into the page.
const FORM = new RegExp(`^http://frames\\.localhost:7710/frame/${FRAME}#lfp_[0-9a-f]{64}$`);
const escaped = (text) => text.replace(/[&<>"']/g, (sign) => `&#${sign.charCodeAt(0)};`);

function read(text) {
  const { address } = JSON.parse(text);
  if (typeof address !== "string" || !FORM.test(address)) throw new Error("the address has a wrong form");
  return address;
}

function getAddress() {
  return new Promise((resolve, reject) => {
    const request = http.request({
      socketPath: SOCKET, path: "/pass", method: "POST", timeout: 5000,
      headers: { Host: "honk.sock", Authorization: `Bearer ${key}`, "Content-Type": "application/json" },
    }, (answer) => {
      let text = "";
      answer.setEncoding("utf8");
      answer.on("data", (part) => { text += part; });
      answer.on("end", () => {
        try {
          if (answer.statusCode !== 200) throw new Error(`no pass: ${answer.statusCode}`);
          resolve(read(text));
        } catch (error) {
          reject(error);
        }
      });
    });
    request.on("timeout", () => request.destroy(new Error("no answer")));
    request.on("error", reject);
    request.end(JSON.stringify({ frame: FRAME }));
  });
}

http.createServer(async (request, response) => {
  // Check here that this reader may see the chart.
  const address = await getAddress().catch(() => null);
  response.writeHead(200, { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" });
  response.end(address
    ? `<!DOCTYPE html><title>Orders</title>
<iframe src="${escaped(address)}" title="Orders" width="960" height="540" style="border:0"
  sandbox="allow-scripts allow-same-origin" referrerpolicy="no-referrer"></iframe>`
    : "<!DOCTYPE html><title>Orders</title>The chart is not available.");
}).listen(3000, "127.0.0.1");
```

With `--port` or `--folder`, change the port or the folder in the example too.

### The example on Windows

Windows has no socket with rights, so `honk frames` uses [a port with a secret](server.md#a-socket-on-windows) there. Both sides show that they know the
secret before the first request. Add this to the example:

```js
import { createHash, createHmac, randomBytes, timingSafeEqual } from "node:crypto";
import { realpathSync } from "node:fs";
import net from "node:net";

function connect(folder, done) {
  const full = "\\\\?\\" + realpathSync.native(folder);
  const name = `socket-${createHash("sha256").update(full).digest("hex")}.json`;
  const { port, secret } = JSON.parse(readFileSync(join(process.env.LOCALAPPDATA, "HonkDB", name), "utf8"));
  const mine = randomBytes(32);
  const prove = (side, server) =>
    createHmac("sha256", Buffer.from(secret, "hex")).update(`honk-socket-1 ${side}`).update(mine).update(server).digest();
  const stream = net.connect(port, "127.0.0.1", () => stream.write(mine));
  let got = Buffer.alloc(0);
  const read = (part) => {
    got = Buffer.concat([got, part]);
    if (got.length < 64) return;
    stream.off("data", read).off("error", done);
    const server = got.subarray(0, 32);
    // Another program can have the port. It must not get the key.
    if (got.length > 64 || !timingSafeEqual(got.subarray(32), prove("server", server))) {
      stream.destroy();
      return done(new Error("another program answers in the place of honk"));
    }
    stream.write(prove("client", server));
    done(null, stream);
  };
  stream.on("data", read).on("error", done);
}
```

Then replace the line with `socketPath` in the request by these two:

```js
      createConnection: (_, done) => { connect(join(homedir(), ".honk", "frames"), done); },
      path: "/pass", method: "POST", timeout: 5000,
```

Open the website with exactly the address that you published, here `http://localhost:3000`. No other website can show
the frame.

A website with `https` that shows an address of this computer can be blocked by the browser, or the browser asks the
reader first. A website at `localhost` with a port does not have this problem.

## What the reader sees

- **New numbers** come after the time that you selected, one hour if you selected nothing. This time starts again when
  the program starts. When the role reads only some records of a collection, they come after one hour at most.
- **Numbers end with the right to read them.** When the role loses a collection or a field, or gets another condition, the
  program finds it within a minute, deletes its numbers and reads new ones. An open page then asks for them, or clears itself.
- **A new field of a collection is not in the frame**, because a frame shows only what you published. A computed field
  keeps the expression that it had then: when somebody changes it, the frame shows nothing until the old expression is back,
  or until you publish the new one with `honk frames change`. A page that became empty needs a new load.
- **A frame with a computed field reads all records of its collection at each reading**, also when a filter needs only a
  few of them. It first makes the computed field from the kept expression, and then no index can help. With a large
  collection, this can be slow. Two things help: save the value in a stored field, or make the plot from a query without
  the name of a computed field. Such a query can have the condition itself, for example `bills | where status = "sent"`,
  and it can use an index of `status`.
- **Small groups are not shown.** At each reading, a group with fewer than 5 records goes into "Other" or is hidden. So
  is a total from which somebody can calculate a hidden group. A plot of points and the 3D view of single records show
  each record. The lowest and the highest value of a group are each from one record. The command warns you of both before
  it asks.
- **A histogram tells a little about hidden values**, because the size of its steps depends on the smallest and the
  largest value.
- **"(a part)" at a month or another date step tells that the records of the chart start or end inside it.** The
  program looks only at records that the role can read and that pass the filter of the plot.
- **Numbers from 10,000 are rounded to three digits**: 18,646 is shown as 18,600. With **Show only two digits of each number**,
  the values have two digits, and numbers of records are a multiple of 5. The page says so.
- **Two readings can tell what a new record added.** Select a longer time, or numbers with two digits, when this matters.
- **A stopped frame clears itself.** An open page asks each 30 seconds if it can stay. It becomes empty after a refusal,
  or after 60 seconds without an answer.

## Browsers

The pages of frames have the name `frames.localhost`. This version was tested with this name only in Chrome. Another
browser can fail to find the name, and then the frame stays empty.

## When a frame shows nothing

The page never says why. Use `honk frames test` with the name of the frame. The usual reasons:

- The frame or its token ended, or its role changed. A role that can write anything, also a note of the
  memory, stops the frame at once.
- Somebody changed the expression of a computed field that the frame uses. The command tells its name.
- Somebody renamed the collection or a field that the frame uses. Prepare the chart again and use `honk frames change`. The frame keeps
  the old names. So stop or change it before you permit an old name for another field with `reuse_names`: the frame would show that field.
- The database server is newer than `honk frames` and tells something that this program does not know. Your data has no
  fault: update `honk frames` and start it again.
- The chart comes from a query with `has(orders)`, and somebody added a second link from the orders. Then the query must
  name the link: `has(orders.customer)`.
- `honk serve` does not run, or has another version than `honk frames`.
- The website has another address than the published one. The port is a part of it.
- The server of the website runs as another user, or looks for the socket in another folder. Then it gets no pass.
- The page of the website is older than 5 minutes and loaded again without a new pass.

When a reading needs more than a minute, an open page becomes empty before the numbers are there. Load the page of the
website again to see them.

After a reading that gave no numbers, the program waits before it reads this frame again. How long depends on the reason:

- The database server is away or busy, or it refuses the token: 5 seconds for the first six times, then longer, and at most
  30 seconds. So most open pages show their chart again after a stop of the server of up to 30 seconds.
- The reading was much work, for example a query that needs too much time or memory: 5 seconds at first, and two times as
  long after each further failure of this kind, up to 5 minutes.

An open page that got no answer for 60 seconds is empty, and the reader must load the page of the website again.
`honk frames change` ends a pause, and so does a new start of the program.

## Limits

| Limit | Value |
| --- | --- |
| Frames | 100 |
| Expressions of the computed fields that one frame uses | 16 KiB together. Such a frame cannot use `has()` |
| Unused passes for one frame | 100 |
| Open sessions for one frame | 500 |
| Requests of one session | 1 a second, and 10 at once |
| Pages, passes for websites, passes that a page swaps, and requests with a wrong session | 50 a second and 100 at once for each of the four, from all together |
| Rows of a plot | 10,000 |
| Records in the 3D view of single records | 100,000 |
| The numbers and names of one chart | 8 MiB |
| The stored results of all frames together | 512 MiB |
| Frames that read the database at one time | 2. The others wait in a row |
| One reading of a frame, with all its queries | 2 minutes |
| The pause of a frame after a failed reading | 5 seconds at first, then up to 30 seconds. Up to 5 minutes when the reading was much work |

The log has a line when a frame is published, changed or stopped, when its key changes, and the number of new passes. It
never has a pass, a key or a value.
