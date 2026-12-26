// Tests of the files in records, in Chrome and with the real programs. See security.mjs.

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { after, afterEach, before, test } from "node:test";

import { chrome, end, shop, sleep, web } from "./chrome.mjs";
import { answer } from "./parts/covers.mjs";
import { showCharts } from "./parts/charts.mjs";
import { buttons, expect, openFirst, openPaper, PLACE, png, press, put, rows, select, write } from "./parts/papers.mjs";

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

const hash = (content) => createHash("sha256").update(content).digest("hex");
const nameOf = async (page) => (await rows(page, "papers | select scan"))[0][0]?.name;
/** The page has pictures of its own too. */
const pictures = () => document.querySelectorAll("img[src^='blob:']").length;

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

test("WEB-24: a deletion of a record does not take a newer file with it", async () => {
  const page = await signIn("anna");
  const scan = async () => (await rows(page, "papers | select scan"))[0]?.[0] ?? null;
  // The file that the person sees, and if the other one comes before the form opens or after it.
  for (const [content, isEarly] of [["one", false], ["one", true], ["", false], ["", true]]) {
    const id = await openPaper(page, "a.txt", content);
    // Only the content is another one, when there is a file.
    const change = async () => put(page, "papers", id, "a.txt", "two", await scan());
    if (isEarly) await change();
    await page.click("#edit");
    await page.wait("#delete");
    if (!isEarly) await change();
    await page.click("#delete");
    await page.wait("dialog.ask");
    assert.doesNotMatch(await page.text("dialog"), /JSON/);
    await press(page, "Delete");
    await page.wait("dialog .problem:not([hidden])");
    assert.match(await page.text("dialog .problem"), /Another person changed this record\. Nothing was saved\..*the file in scan/);
    assert.equal((await scan()).sha256, hash("two"));
  }
  // The person knows about the other file now, and can still decide to delete the record.
  await page.click("dialog footer button");
  await expect(page, () => document.querySelector("dialog.ask") === null, true);
  await page.click("#delete");
  await page.wait("dialog.ask");
  await press(page, "Delete");
  await expect(page, () => document.querySelector(".panel").hidden, true);
  assert.deepEqual(await rows(page, "papers"), []);
});

test("a computed file has no buttons, and its record can be deleted", async () => {
  const page = await signIn("anna");
  await write(page, { op: "create_collection", collection: "copies",
    fields: [{ name: "title", type: "string" }, { name: "scan", type: "file" }] });
  await write(page, { op: "set_computed", collection: "copies", computed: [{ name: "copy", expression: "scan" }] });
  const id = await write(page, { op: "insert", collection: "copies", record: { title: "one" } });
  await put(page, "copies", id, "a.txt", "one");
  await openFirst(page, "copies");
  assert.deepEqual(await page.run(() => [...document.querySelectorAll(".file")].map((one) => one.getAttribute("aria-label"))), ["scan"]);
  assert.equal(await buttons(page), "Preview,Download,Replace,Remove");
  const copy = await page.run(() => {
    const name = [...document.querySelectorAll(".panel dt")].find((one) => one.textContent.trim() === "copy");
    const value = name.nextElementSibling;
    return [value.textContent, value.querySelectorAll("button, input").length];
  });
  assert.deepEqual(copy, ["a.txt", 0]);
  await page.click("#edit");
  await page.wait("#delete");
  await page.click("#delete");
  await page.wait("dialog.ask");
  await press(page, "Delete");
  await expect(page, () => document.querySelector("dialog .problem:not([hidden])")?.textContent
    ?? document.querySelector(".panel").hidden, true);
  assert.deepEqual(await rows(page, "copies"), []);
});

test("a collection with files has charts, and its files work after them", async () => {
  const page = await signIn("anna");
  await write(page, { op: "create_collection", collection: "bills",
    fields: [{ name: "status", type: "choice [open, paid]" }, { name: "total", type: "int" }, { name: "scan", type: "file" }] });
  for (const total of [1, 2, 3, 4, 5]) {
    const record = { status: total % 2 ? "open" : "paid", total };
    const id = await write(page, { op: "insert", collection: "bills", record });
    await put(page, "bills", id, "secret name.png", png());
  }
  await page.reload();
  await page.wait('[data-collection="bills"]');
  await showCharts(page, "bills");
  const charts = await page.text(".analysis");
  assert.match(charts, /status/i);
  assert.doesNotMatch(charts, /secret name|scan/i);
  assert.deepEqual(page.console, []);

  await openFirst(page, "bills");
  assert.equal(await buttons(page), "Preview,Download,Replace,Remove");
  await press(page, "Preview");
  await expect(page, () => document.querySelector(".file img")?.naturalWidth, 2);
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

test("the end of an upload does not close a form that is open now", async () => {
  const page = await signIn("anna");
  await openPaper(page, "", "");
  await select(page, ".file input", "mine.txt", "mine");
  await page.wait(".question button");
  await page.run(() => {
    window.instead = (path, options) => {
      if (path !== "/api/file-change") return null;
      window.instead = null;
      return new Promise((go) => addEventListener("answer", go, { once: true })).then(() => fetch(path, options));
    };
  });
  await press(page, "Upload");
  await page.click("#edit");
  await page.wait("#field-title");
  await page.type("#field-title", "my edit");
  await page.run(() => dispatchEvent(new Event("answer")));
  for (let i = 0; i < 200 && await nameOf(page) !== "mine.txt"; i++) await sleep(25);
  assert.equal(await nameOf(page), "mine.txt");
  await sleep(500);
  assert.equal(await page.run(() => document.querySelector("#field-title")?.value), "my edit");
  await page.click("#save");
  await expect(page, () => /mine\.txt, 4 bytes/.test(document.querySelector(".file")?.textContent), true);
  assert.deepEqual(await rows(page, "papers | select title"), [["my edit"]]);
});

test("the end of a take back in the history of a record does not close a form that is open now", async () => {
  const page = await signIn("anna");
  const id = String(await openPaper(page, "", ""));
  await write(page, { op: "update", collection: "papers", id, record: { title: "two" } });
  await openFirst(page, "papers");
  await page.wait(".panel .last li button");
  await page.run(() => {
    // The page reads the collections again after the undo.
    window.instead = (path, options) => {
      if (path !== "/api/schema") return null;
      window.instead = null;
      window.isHeld = true;
      return new Promise((go) => addEventListener("answer", go, { once: true })).then(() => fetch(path, options));
    };
    document.querySelector(".panel .last li button").click();
  });
  await page.wait("dialog.ask");
  await page.click("dialog.ask .main");
  await expect(page, () => window.isHeld, true);
  await page.click("#edit");
  await page.wait("#field-title");
  await page.type("#field-title", "my edit");
  await page.run(() => dispatchEvent(new Event("answer")));
  await sleep(500);
  assert.equal(await page.run(() => document.querySelector("#field-title")?.value), "my edit");
  await page.click("#save");
  await expect(page, () => /my edit/.test(document.querySelector(".panel dl")?.textContent), true);
  assert.deepEqual(await rows(page, "papers | select title"), [["my edit"]]);
});

test("WEB-07, WEB-09: an upload without an answer counts as perhaps saved, without its name", async () => {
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
  assert.match(await page.text("#error"), /One change had no answer yet, so all or a part of it can be saved\./);
  assert.doesNotMatch(await page.text("body"), /mine|papers/);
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

test("WEB-21: the page shows and uses the smaller limit of the database server", async () => {
  const page = await signIn("anna");
  await answer(page, "/api/limits", 200, '{"file_bytes":2048}');
  await openPaper(page, "", "");
  await expect(page, () => /A file can have at most 2 KiB\./.test(document.querySelector(".file").textContent), true);
  await select(page, ".file input", "large.bin", Buffer.alloc(2049));
  await expect(page, () => document.querySelector(".file .problem").textContent, "large.bin is too large. A file can have at most 2 KiB.");
  await select(page, ".file input", "good.bin", Buffer.alloc(2048));
  await page.wait(".question button");
  assert.deepEqual(await page.run(() => window.asked), []);
  await page.click("#add");
  await page.wait("#field-scan");
  await expect(page, () => document.getElementById(document.querySelector("#field-scan").getAttribute("aria-describedby")).textContent,
    "A file can have at most 2 KiB.");
  await select(page, "#field-scan", "large.bin", Buffer.alloc(2049));
  await expect(page, () => /large\.bin is too large/.test(document.querySelector(".edit").textContent), true);
});

test("a collection with only json and file fields can add, change and delete", async () => {
  const page = await signIn("anna");
  const id = await write(page, { op: "insert", collection: "photos", record: { data: { page: 1 } } });
  await openFirst(page, "photos");
  await select(page, ".file input", "a.png", png());
  await page.wait(".question button");
  await press(page, "Upload");
  await expect(page, () => document.activeElement.textContent, "Preview");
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
  assert.match(await page.text("dialog"), /The JSON in this record can have changed since you opened it/);
  await press(page, "Delete");
  await expect(page, () => document.querySelector("dialog .problem:not([hidden])")?.textContent
    ?? document.querySelector(".panel").hidden, true);
  assert.deepEqual(await page.run(() => window.writes), [{ op: "delete", collection: "photos", id, expected: { scan: hash(png()) } }]);
  assert.deepEqual(await rows(page, "photos"), []);
});
