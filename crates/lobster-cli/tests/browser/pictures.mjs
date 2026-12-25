// Tests of the files in records, in Chrome and with the real programs. See security.mjs.

import assert from "node:assert/strict";
import { after, afterEach, before, test } from "node:test";
import zlib from "node:zlib";

import { chrome, end, shop, sleep, web } from "./chrome.mjs";

let app;
let browser;
const pages = new Set();

before(async () => {
  const data = await shop();
  [app, browser] = await Promise.all([web(data), chrome()]);
  const page = await signIn("anna");
  await write(page, { op: "create_collection", collection: "papers",
    fields: [{ name: "title", type: "string" }, { name: "scan", type: "file" }] });
  await write(page, { op: "create_collection", collection: "photos",
    fields: [{ name: "data", type: "json" }, { name: "scan", type: "file" }] });
});
after(end);
afterEach(async () => {
  for (const page of pages) await page.close();
  pages.clear();
});

async function signIn(name) {
  const page = await browser.open(app.found, await browser.newContext());
  pages.add(page);
  await page.send("Page.bringToFront");
  await page.signIn(name);
  await page.wait('[aria-label="Records of customers"] .grid-row:not(.waiting)');
  return page;
}

/** Waits until a function in the page returns the expected value. */
async function expect(page, work, expected) {
  let found;
  for (let i = 0; i < 200; i++) {
    found = await page.run(work);
    if (found === expected) return;
    await sleep(25);
  }
  assert.equal(found, expected);
}

const write = (page, change) => page.run(async (change) => {
  const { call } = await import("/session.js");
  return (await call("/api/write", { changes: [change] })).inserted_ids?.[0];
}, change);

/** Saves a file without the screen. `seen` is the file that is there now. */
const put = (page, collection, id, name, content, seen = null) => page.run(async (place, name, content, seen) => {
  const { call } = await import("/session.js");
  const bytes = Uint8Array.from(atob(content), (sign) => sign.charCodeAt(0));
  await call("/api/file-change", new Blob([JSON.stringify({ place, name, seen }), "\n", bytes]));
}, { collection, id: String(id), field: "scan" }, name, Buffer.from(content).toString("base64"), seen);

const rows = (page, query) => page.run(async (query) => {
  const { call } = await import("/session.js");
  return (await call("/api/query", { query })).rows;
}, query);

const press = (page, text) => page.run((text) => {
  [...document.querySelectorAll("button")].find((one) => one.textContent === text).click();
}, text);

const buttons = (page) => page.run(() => [...document.querySelectorAll(".file .tools button")].map((one) => one.textContent).join());

/** A small picture that a browser can show. */
function png(...more) {
  const number = (value) => {
    const out = Buffer.alloc(4);
    out.writeUInt32BE(value);
    return out;
  };
  const chunk = (name, body) => {
    const content = Buffer.concat([Buffer.from(name), body]);
    return Buffer.concat([number(body.length), content, number(zlib.crc32(content))]);
  };
  const head = Buffer.concat([number(2), number(2), Buffer.from([8, 0, 0, 0, 0])]);
  return Buffer.concat([Buffer.from("89504e470d0a1a0a", "hex"), chunk("IHDR", head), ...more.map(([name, body]) => chunk(name, body)),
    chunk("IDAT", zlib.deflateSync(Buffer.alloc(6))), chunk("IEND", Buffer.alloc(0))]);
}

const PLACE = ["eXIf", Buffer.from("49492a000800000001002588040001000000" + "1a000000" + "00000000" + "0100" + "020005000300000000000000", "hex")];

/** Selects a file in the input, as a person does. */
const select = (page, input, name, content) => page.run((input, name, content) => {
  const dataTransfer = new DataTransfer();
  dataTransfer.items.add(new File([Uint8Array.from(atob(content), (sign) => sign.charCodeAt(0))], name));
  const place = document.querySelector(input);
  place.files = dataTransfer.files;
  place.dispatchEvent(new Event("change"));
}, input, name, Buffer.from(content).toString("base64"));

/** Opens the first record of a collection. */
async function openFirst(page, collection) {
  await page.reload();
  await page.wait(`[data-collection="${collection}"]`);
  await page.click(`[data-collection="${collection}"]`);
  await page.wait(`[aria-label="Records of ${collection}"] .grid-row:not(.waiting)`);
  await watch(page);
  await page.run(() => document.querySelector(".grid-row > div").click());
  await page.wait(".file .tools");
}

/** Notes the addresses that the page makes, the requests for files and the downloads. */
const watch = (page) => page.run(() => {
  const { createObjectURL } = URL;
  Object.assign(window, { made: [], asked: [], saved: [] });
  URL.createObjectURL = (content) => {
    const address = createObjectURL(content);
    window.made.push({ address, type: content.type });
    return address;
  };
  HTMLAnchorElement.prototype.click = function () {
    window.saved.push(this.download);
  };
  const { fetch } = window;
  window.fetch = (path, options) => {
    if (path.startsWith("/api/file")) window.asked.push(path);
    return window.instead?.(path, options) ?? fetch(path, options);
  };
});

/** Makes the only record of `papers`, with a file, and opens it. */
async function openPaper(page, name, content) {
  for (const [id] of await rows(page, "papers | select id")) await write(page, { op: "delete", collection: "papers", id: String(id) });
  const id = await write(page, { op: "insert", collection: "papers", record: { title: "one" } });
  if (content) await put(page, "papers", id, name, content);
  await openFirst(page, "papers");
  return id;
}

const nameOf = async (page) => (await rows(page, "papers | select scan"))[0][0]?.name;
const pictures = () => document.querySelectorAll(".workspace img").length;

/** The browser cannot load an address that the page gave back. */
const isRevoked = (page) => page.run(() => new Promise((done) => {
  const image = new Image();
  image.onload = () => done(false);
  image.onerror = () => done(true);
  image.src = window.made[0].address;
}));

test("WEB-15: a picture comes only after a click, and leaves the memory with the record", async () => {
  const page = await signIn("anna");
  await openPaper(page, "photo.html", png());
  assert.equal(await buttons(page), "Preview,Download,Replace,Remove");
  assert.deepEqual(await page.run(() => window.asked), []);
  assert.equal(await page.run(() => document.querySelector(".file").getAttribute("aria-label")), "scan");
  const views = [
    ["the preview", () => press(page, "Close the preview")],
    ["the record", () => page.click('.panel [title="Close"]')],
  ];
  for (const [what, close] of views) {
    await page.run(() => (window.made = []));
    await press(page, "Preview");
    await expect(page, () => document.querySelector(".file img")?.naturalWidth, 2);
    const seen = await page.run(() => ({ alt: document.querySelector(".file img").alt, types: window.made.map(({ type }) => type) }));
    assert.deepEqual(seen, { alt: "Preview of photo.html", types: ["image/png"] });
    assert.equal(await isRevoked(page), false);
    await close();
    await expect(page, pictures, 0);
    assert.equal(await isRevoked(page), true, what);
  }
  assert.equal(await page.run(() => document.querySelectorAll("iframe, object, embed").length), 0);
});

test("WEB-15, WEB-22: a page with the name of a picture is only a download", async () => {
  const page = await signIn("anna");
  await openPaper(page, "photo.png", "<html><script>window.attacked = 1</script>");
  await press(page, "Preview");
  await page.wait(".file .problem:not([hidden])");
  assert.match(await page.text(".file .problem"), /Only PNG, JPEG, GIF and WebP pictures.*You can download the file/);
  assert.deepEqual([await page.run(pictures), await page.run(() => window.made)], [0, []]);
  await press(page, "Download");
  await expect(page, () => window.saved.join(), "photo.png");
  assert.deepEqual(await page.run(() => window.made.map(({ type }) => type)), ["application/octet-stream"]);
  // A false type in the answer makes no picture.
  await page.run(() => {
    window.made = [];
    window.instead = (path) => path === "/api/file"
      && Promise.resolve(new Response("<svg xmlns='http://www.w3.org/2000/svg'/>", { headers: { "Content-Type": "image/svg+xml" } }));
  });
  await press(page, "Preview");
  await expect(page, () => document.querySelector(".file .problem").textContent, "This file has no preview. You can download it.");
  assert.deepEqual([await page.run(pictures), await page.run(() => window.made)], [0, []]);
  assert.equal(await page.run(() => window.attacked), undefined);
});

test("the name of a download has no path and no hidden signs", async () => {
  const page = await signIn("anna");
  const names = await page.run(async (names) => {
    const { cleanName } = await import("/file.js");
    return names.map(cleanName);
  }, ["../../a.png", "C:\\b\\a.png", "photo\u202Egnp.exe", "a\0\r\n\u200Bb.png", "...", "", ".bashrc", "a:b.txt", `${"x".repeat(500)}.pdf`, "图 ä.png"]);
  assert.deepEqual(names, ["a.png", "a.png", "photognp.exe", "ab.png", "file", "file", "bashrc", "a_b.txt", `${"x".repeat(120)}.pdf`, "图 ä.png"]);
});

test("a photo with a place gives a warning before it goes out", async () => {
  const page = await signIn("anna");
  await openPaper(page, "", "");
  assert.equal(await buttons(page), "Add a file");
  await select(page, ".file input", "home.png", png(PLACE));
  await page.wait('.question [role="alert"]');
  assert.match(await page.text(".question"), /home\.png.*contains the place where it was made/);
  assert.deepEqual(await page.run(() => [document.activeElement.textContent, window.asked.length]), ["Cancel", 0]);
  await press(page, "Cancel");
  await expect(page, () => document.querySelector(".question").childElementCount, 0);
  await select(page, ".file input", "text.txt", "hello");
  await expect(page, () => /cannot check this file/.test(document.querySelector(".question").textContent), true);
  await press(page, "Upload");
  await expect(page, () => /text\.txt/.test(document.querySelector(".file")?.textContent), true);
  await expect(page, () => document.activeElement.textContent, "Preview");
  assert.equal(await nameOf(page), "text.txt");

  await press(page, "Remove");
  assert.match(await page.text(".question"), /Remove text\.txt/);
  assert.equal(await nameOf(page), "text.txt");
  await press(page, "Remove the file");
  await expect(page, () => document.activeElement.textContent, "Add a file");
  assert.equal(await nameOf(page), undefined);
});

test("WEB-24: the newer file of another person stays", async () => {
  const page = await signIn("anna");
  const id = await openPaper(page, "one.txt", "one");
  const [[seen]] = await rows(page, "papers | select scan");
  await put(page, "papers", id, "two.txt", "two", seen);
  await select(page, ".file input", "mine.txt", "mine");
  await page.wait(".question button");
  await press(page, "Upload");
  await expect(page, () => document.activeElement.textContent, "Load the record again");
  assert.match(await page.text(".file .problem"), /Somebody changed this file/);
  assert.equal(await nameOf(page), "two.txt");
  await press(page, "Load the record again");
  await expect(page, () => /two\.txt/.test(document.querySelector(".file")?.textContent), true);
});

test("a person who can only read gets no buttons for a change", async () => {
  const anna = await signIn("anna");
  await openPaper(anna, "one.txt", "one");
  const page = await signIn("bo");
  await openFirst(page, "papers");
  assert.equal(await buttons(page), "Preview,Download");
});

test("WEB-09: the end of a session and a cover take the picture away", async () => {
  const page = await signIn("anna");
  await openPaper(page, "photo.png", png());
  await press(page, "Preview");
  await expect(page, () => document.querySelector(".file img")?.naturalWidth, 2);
  await page.run(async () => (await import("/session.js")).cover());
  assert.equal(await page.run(() => document.querySelectorAll("img[src^=blob]").length), 0);
  assert.equal(await isRevoked(page), true);
  await expect(page, () => document.querySelector("#cover[open]") === null, true);

  await press(page, "Preview");
  await expect(page, () => document.querySelector(".file img")?.naturalWidth, 2);
  await page.run(() => {
    window.made = [window.made.at(-1)];
    new BroadcastChannel("lobster-session").postMessage("ended");
  });
  await page.wait("#name");
  assert.equal(await page.run(() => document.querySelectorAll("img[src^=blob]").length), 0);
  assert.equal(await isRevoked(page), true);
});

test("WEB-09: a late answer makes no picture and no download", async () => {
  for (const [button, stop, isOver] of [
    ["Preview", () => new BroadcastChannel("lobster-session").postMessage("ended"), true],
    ["Download", () => new BroadcastChannel("lobster-session").postMessage("ended"), true],
    ["Preview", () => document.querySelector('.panel [title="Close"]').click(), false],
    ["Download", async () => (await import("/session.js")).cover(), false],
  ]) {
    const page = await signIn("anna");
    await openPaper(page, "photo.png", png());
    await page.run(() => {
      window.instead = (path, { signal }) => path === "/api/file" && new Promise((answer) => {
        window.signal = signal;
        // It ignores the end of the request, as an answer does that is here already.
        window.late = () => answer(new Response("x", { headers: { "Content-Type": "image/png" } }));
      });
    });
    await press(page, button);
    await expect(page, () => Boolean(window.late), true);
    await page.run(stop);
    await expect(page, () => window.signal.aborted, true);
    if (isOver) await page.wait("#name");
    await page.run(() => window.late());
    await sleep(100);
    assert.deepEqual(await page.run(() => [window.made, window.saved]), [[], []]);
    assert.equal(await page.run(() => document.querySelectorAll("img[src^=blob]").length), 0);
  }
});

test("WEB-09: the result of an upload behind the cover shows after the cover, and only to its session", async () => {
  for (const isOver of [false, true]) {
    const page = await signIn("anna");
    await openPaper(page, "", "");
    await select(page, ".file input", "mine.txt", "mine");
    await page.wait(".question button");
    await page.run(() => {
      const { fetch } = window;
      const until = (name) => new Promise((go) => addEventListener(name, go, { once: true }));
      window.fetch = async (path, options) => {
        if (path === "/api/file-change") {
          // The server saves the file, and its answer comes late.
          const [answer] = await Promise.all([fetch(path, { ...options, signal: null }), until("answer")]);
          window.isAnswered = true;
          return answer;
        }
        if (path === "/api/challenge" && window.isCovered) await until("confirm");
        return fetch(path, options);
      };
    });
    await press(page, "Upload");
    await page.run(async () => {
      window.isCovered = true;
      (await import("/session.js")).cover();
    });
    if (isOver) {
      await page.run(() => new BroadcastChannel("lobster-session").postMessage("ended"));
      await page.wait("#name");
    }
    await page.run(() => dispatchEvent(new Event("answer")));
    await expect(page, () => window.isAnswered, true);
    if (isOver) {
      await sleep(300);
      assert.equal(await page.run(() => document.querySelector(".file")), null);
      continue;
    }
    const shows = () => /mine\.txt, 4 bytes/.test(document.querySelector(".file")?.textContent);
    await expect(page, shows, true);
    assert.equal(await page.run(() => getComputedStyle(document.querySelector(".file")).visibility), "hidden");
    await page.run(() => {
      window.isCovered = false;
      dispatchEvent(new Event("confirm"));
    });
    await expect(page, () => getComputedStyle(document.querySelector(".file")).visibility, "visible");
    assert.equal(await page.run(shows), true);
  }
});

test("WEB-09: an upload without an answer is named as perhaps saved", async () => {
  const page = await signIn("anna");
  await openPaper(page, "", "");
  await select(page, ".file input", "mine.txt", "mine");
  await page.wait(".question button");
  await page.run(() => {
    window.instead = (path, { signal }) => path === "/api/file-change" && new Promise((_, fail) => {
      window.signal = signal;
      signal.addEventListener("abort", () => fail(signal.reason));
    });
  });
  await press(page, "Upload");
  await expect(page, () => Boolean(window.signal), true);
  assert.equal(await page.run(() => window.signal.aborted), false);
  await page.run(() => new BroadcastChannel("lobster-session").postMessage("ended"));
  await page.wait("#name");
  assert.match(await page.text("#error"), /Perhaps saved: The file mine\.txt for papers \d+ \(its save had no answer yet, so it can be saved\)/);
  await expect(page, () => window.signal.aborted, true);
});

test("a server error during an upload does not offer to send it again", async () => {
  const page = await signIn("anna");
  await openPaper(page, "", "");
  await select(page, ".file input", "mine.txt", "mine");
  await page.wait(".question button");
  await page.run(() => {
    window.instead = (path) => path === "/api/file-change"
      && Promise.resolve(new Response(JSON.stringify({ error: { message: "No answer." } }), { status: 502 }));
  });
  await press(page, "Upload");
  await expect(page, () => document.activeElement.textContent, "Load the record again");
  assert.match(await page.text(".file .problem"), /the change can be saved/);
  assert.equal(await page.run(() => [...document.querySelectorAll(".question button")].every((one) => one.disabled)), true);
});

test("a new record is saved before its file, and the page says when the file is not", async () => {
  const page = await signIn("anna");
  await openPaper(page, "", "");
  const add = async (title) => {
    await page.click("#add");
    await page.wait("#field-scan");
    await page.type("#field-title", title);
    await select(page, "#field-scan", "new.png", png());
    await expect(page, () => /EXIF and XMP/.test(document.querySelector(".edit").textContent), true);
    await page.click("#save");
  };
  await add("good");
  await expect(page, () => /new\.png/.test(document.querySelector(".file")?.textContent), true);
  assert.deepEqual((await rows(page, 'papers | where title = "good" | select scan')).map(([scan]) => scan.name), ["new.png"]);

  await page.run(() => {
    window.instead = (path) => path === "/api/file-change"
      && Promise.resolve(new Response(JSON.stringify({ error: { message: "The disk is full." } }), { status: 422 }));
  });
  await add("bad");
  await page.wait("#open-saved");
  assert.match(await page.text(".edit"), /The record is saved as papers \d+, but not with all its files.*new\.png is not saved: The disk is full\./);
  // Nothing here can add the record a second time.
  assert.equal(await page.run(() => document.querySelector("#save")), null);
  await page.run(() => document.querySelector(".edit").requestSubmit());
  await page.click("#open-saved");
  await page.wait(".file .tools");
  assert.deepEqual(await rows(page, 'papers | where title = "bad" | select scan'), [[null]]);
});

test("a file that is too large does not go out", async () => {
  const page = await signIn("anna");
  await openPaper(page, "", "");
  await page.run(() => {
    const input = document.querySelector(".file input");
    const dataTransfer = new DataTransfer();
    dataTransfer.items.add(new File([new Uint8Array(25 * 2 ** 20 + 1)], "large.bin"));
    input.files = dataTransfer.files;
    input.dispatchEvent(new Event("change"));
  });
  await page.wait(".file .problem:not([hidden])");
  assert.match(await page.text(".file .problem"), /large\.bin is too large\. A file can have at most 25 MiB\./);
  assert.deepEqual(await page.run(() => window.asked), []);
});

test("a collection with only json and file fields can add, change and delete", async () => {
  const page = await signIn("anna");
  const id = await write(page, { op: "insert", collection: "photos", record: { data: { page: 1 } } });
  await openFirst(page, "photos");
  await select(page, ".file input", "a.png", png());
  await page.wait(".question button");
  await press(page, "Upload");
  await expect(page, () => /a\.png/.test(document.querySelector(".file")?.textContent), true);
  await page.run(() => {
    window.writes = [];
    window.instead = (path, { body }) => void (path === "/api/write" && window.writes.push(JSON.parse(body).changes[0]));
  });
  await page.click("#edit");
  await page.wait("#delete");
  // There is nothing to save, also not with the Enter key.
  assert.equal(await page.run(() => document.querySelector("#save").disabled), true);
  await page.run(() => document.querySelector(".edit").requestSubmit());
  await page.click("#delete");
  await page.wait("dialog.ask");
  assert.match(await page.text("dialog"), /can have changed since you opened it/);
  await press(page, "Delete");
  await expect(page, () => document.querySelector("dialog .problem:not([hidden])")?.textContent
    ?? document.querySelector(".panel").hidden, true);
  assert.deepEqual(await page.run(() => window.writes), [{ op: "delete", collection: "photos", id }]);
  assert.deepEqual(await rows(page, "photos"), []);
});
