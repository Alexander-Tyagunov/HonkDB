// WEB-07, WEB-09: after each end of a session, nothing of the data is on the page, in its title, its address or
// its memory. A file, a sheet, a collection and a record have names that are easy to find. See ends.mjs.

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { after, afterEach, before, test } from "node:test";

import { chrome, end, PASSWORD, shop, sleep, web } from "./chrome.mjs";
import { show as showRecords } from "./parts/charts.mjs";
import { answer, CLOCKS, move, until } from "./parts/covers.mjs";
import { memoryOf } from "./parts/memory.mjs";
import { png, put, write } from "./parts/papers.mjs";

// No command to a page that a test looks at can have a complete mark, because Chrome keeps the commands.
const [FILE, SHEET, PLACE, VALUE] = ["zqfile7", "zqsheet7", "zqplace7", "zqvalue7"];
const MARK = new RegExp([FILE, SHEET, PLACE, VALUE].join("|"), "gi");
const MINUTE = 60_000;
const ROW = ".grid-row:not(.waiting)";

let data;
let app;
let browser;
const pages = new Set();

before(async () => {
  data = await shop();
  for (const name of ["dora", "emil", "fred"]) {
    data.run(["web-account", "add", "shop.lobster", name, "--role", "write", "--from", "-"], PASSWORD);
  }
  // A sheet has the name of its collection.
  data.run(["new", "small.lobster"]);
  fs.writeFileSync(path.join(data.dir, "rows.csv"), `name\n${VALUE}\n`);
  data.run(["import", "small.lobster", "rows.csv", "--into", SHEET]);
  data.run(["export", "small.lobster", SHEET, "-o", `${FILE}.xlsx`]);
  [app, browser] = await Promise.all([web(data), chrome()]);
  const page = await open(app, await browser.newContext());
  await page.signIn("anna");
  await page.wait(ROW);
  await page.run(async (collection, name) => {
    const { call } = await import("/session.js");
    const fields = [{ name: "name", type: "string" }];
    // A chart needs two groups of different size.
    await call("/api/write", { changes: [{ op: "create_collection", collection: "tasks", fields }] });
    const tasks = [name, name, name, "other"].map((name) => ({ op: "insert", collection: "tasks", record: { name } }));
    await call("/api/write", { changes: tasks });
    await call("/api/write", { changes: [{ op: "create_collection", collection, fields }] });
    await call("/api/write", { changes: [{ op: "insert", collection, record: { name } }] });
  }, PLACE, VALUE);
  const fields = [{ name: "title", type: "string" }, { name: "scan", type: "file" }];
  await write(page, { op: "create_collection", collection: "papers", fields });
  const id = await write(page, { op: "insert", collection: "papers", record: { title: VALUE } });
  await put(page, "papers", id, `${FILE}.png`, png());
  await page.close();
});
after(end);
afterEach(async () => {
  for (const page of pages) await page.close().catch(() => {});
  pages.clear();
});

async function open(app, context) {
  const page = await browser.open("about:blank", context);
  pages.add(page);
  await page.send("Page.addScriptToEvaluateOnNewDocument", { source: CLOCKS });
  await page.goto(app.found);
  return Object.assign(page, { context });
}

/** Opens the record with a file. */
async function openPaper(page) {
  await page.click('[data-collection="papers"]');
  await page.wait(`[aria-label="Records of papers"] ${ROW}`);
  await page.run(() => document.querySelector(".grid-row:not(.waiting) > div").click());
  await page.wait(".file .tools button");
}

/** Selects a file, as a person does. */
async function choose(page, selector, file) {
  const { root } = await page.send("DOM.getDocument");
  const { nodeId } = await page.send("DOM.querySelector", { nodeId: root.nodeId, selector });
  await page.send("DOM.setFileInputFiles", { files: [path.join(data.dir, file)], nodeId });
}

/** What a person does when the session ends. Each one has marks on the page and in the memory. */
const WORKS = {
  async preview(page) {
    await openPaper(page);
    await press(page, "Preview");
    await page.wait('.file img[src^="blob:"]');
  },
  async export(page) {
    let isHeld = false;
    page.paused = () => (isHeld = true);
    await page.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/export", requestStage: "Response" }] });
    await page.click('[title="Export these records as a file"]');
    await page.wait("#export-name");
    await page.run((...parts) => {
      document.querySelector("#export-name").value = parts.join("");
      document.querySelector("dialog.ask .main").click();
    }, FILE.slice(0, 2), FILE.slice(2));
    await until(() => isHeld, "the file of the export");
  },
  async import(page) {
    await page.run(() => [...document.querySelectorAll(".side button")].find((one) => /^Import/.test(one.textContent)).click());
    await page.wait("#file");
    await choose(page, "#file", `${FILE}.xlsx`);
    await page.wait(".sheet-table td");
    await page.send("DOM.disable");
  },
  async edit(page) {
    await page.click("#add");
    await page.wait("#field-name");
    await page.type("#field-name", VALUE);
  },
};
const LOST = {
  // Nothing is lost with a preview.
  preview: "",
  export: "One list of records was not exported. Export it again.",
  import: "One change was not saved.",
  edit: "One change was not saved.",
};

/** One page for each kind of work, in the middle of it. The list of records has a filter with a value. */
async function start(name = "anna", server = app) {
  const all = [];
  for (const [work, begin] of Object.entries(WORKS)) {
    const page = await open(server, await browser.newContext());
    await page.send("Page.bringToFront");
    await page.signIn(name);
    await page.wait(ROW);
    await page.click('[data-collection^="zq"]');
    await until(() => page.run(() => /^zq/.test(document.querySelector("#title").textContent)
      && document.querySelector(".grid-row:not(.waiting)")?.textContent.includes("zq")), "the records with a mark");
    await page.run(() => {
      const [text] = document.querySelector(".grid-row:not(.waiting)").textContent.match(/zq\w+/);
      const input = document.querySelector("#filter");
      input.value = `name = "${text}"`;
      input.form.requestSubmit();
    });
    await page.wait(ROW);
    await begin(page);
    // Without this, the search could look for something that it never finds.
    assert.ok(marksIn(await all_(page)).length, `the page has marks during the ${work}`);
    assert.ok(marksIn(await memoryOf(page)).length, `the memory has marks during the ${work}`);
    all.push({ work, page });
  }
  return all;
}

const marksIn = (text) => [...new Set(text.match(MARK))];

/** All that somebody can read, hear or find in this tab, also in hidden parts. */
async function all_(page) {
  const seen = await page.run(() => [document.documentElement.outerHTML, document.title, location.href,
    JSON.stringify(history.state), ...[...document.querySelectorAll("input, textarea, select")].map(({ value }) => value),
    ...Object.entries(localStorage).flat(), ...Object.entries(sessionStorage).flat()].join("\n"));
  const { nodes } = await page.send("Accessibility.getFullAXTree");
  const { entries } = await page.send("Page.getNavigationHistory");
  return [seen, JSON.stringify(nodes), JSON.stringify(entries), ...page.console].join("\n");
}

async function hasNoMark(page, what) {
  assert.deepEqual(marksIn(await all_(page)), [], `on the page: ${what}`);
}

async function forgets(page, what) {
  // Chrome can need a moment for the last picture of the page before.
  let found;
  for (let i = 0; i < 20; i++) {
    found = marksIn(await memoryOf(page));
    if (!found.length) return;
    await sleep(100);
  }
  assert.deepEqual(found, [], `in the memory: ${what}`);
}

/** The page has no data, and says only how much was lost. */
async function isEmpty({ page, work }, selector = "#name, #again") {
  await page.wait(selector);
  await until(() => page.run(() => !document.querySelector(".workspace, #who, dialog:not(#lost)")), "a page without data");
  await hasNoMark(page, work);
  const text = await page.run(() => document.body.textContent);
  assert.ok(text.includes(LOST[work]), `${work}: ${text}`);
}

/** Another person, who cannot see the collection with the mark, signs in at this browser. */
async function signInElsewhere(page) {
  const other = await open(app, page.context);
  // The tab goes on with the last session by itself. owners.mjs has the sign-in during that.
  await other.wait("#who, #name, #again");
  await other.run(async (password) => {
    await (await import("/session.js")).signIn("cleo", password);
  }, PASSWORD);
  return other;
}

const newPassword = (page, old, next) => page.run(async (old, next) => {
  await (await import("/session.js")).call("/api/password", { old, new: next });
}, old, next);

test("a sign-out leaves nothing", async () => {
  for (const { work, page } of await start()) {
    await page.click("#sign-out");
    if (LOST[work].includes("not saved")) {
      await page.wait("#leave");
      await page.click("#leave footer button");
    }
    await page.wait("#name");
    await hasNoMark(page, work);
    await forgets(page, work);
  }
});

test("a sign-out in another tab leaves only a number", async () => {
  for (const one of await start()) {
    const other = await open(app, one.page.context);
    await other.wait("#who");
    await other.click("#sign-out");
    await isEmpty(one);
    await forgets(one.page, one.work);
  }
});

test("another person who signs in at another tab finds nothing", async () => {
  for (const { work, page } of await start()) {
    await signInElsewhere(page);
    await until(async () => /cleo/.test((await page.text("#who")) ?? ""), "the page of Cleo");
    await page.wait(ROW);
    await hasNoMark(page, work);
    await forgets(page, work);
  }
});

test("a removed account, a new password and another role leave only a number", async () => {
  const tokens = path.join(data.dir, "shop.lobster.tokens");
  const ways = {
    dora: () => data.run(["web-account", "remove", "shop.lobster", "dora"]),
    async emil() {
      const other = await open(app, await browser.newContext());
      await other.signIn("emil");
      await other.wait("#who");
      await newPassword(other, PASSWORD, `${PASSWORD} and more`);
    },
    fred() {
      const text = fs.readFileSync(tokens, "utf8");
      const next = text.replace(/("name":\s*"fred",\s*"role":\s*)"write"/, '$1"read"');
      assert.notEqual(next, text);
      fs.writeFileSync(`${tokens}.next`, next, { mode: 0o600 });
      fs.renameSync(`${tokens}.next`, tokens);
    },
  };
  for (const [name, change] of Object.entries(ways)) {
    const all = await start(name);
    await change();
    // The server looks at the account and its token at most every five seconds.
    await sleep(5100);
    for (const one of all) {
      await move(one.page, { day: 61_000 });
      await isEmpty(one);
      await forgets(one.page, `${name}, ${one.work}`);
    }
  }
});

/** Ends that keep the place of the person in the memory, for the same account only. */
const KEEPING = {
  "the end by time": async (page) => {
    await page.run(async (time) => {
      await (await import("/session.js")).call("/api/sign-out");
      window.moved.day += time;
    }, 31 * MINUTE);
  },
  "five minutes without a yes": async (page) => {
    await answer(page, "/api/challenge", 503, "{}");
    await move(page, { day: 6 * MINUTE });
  },
};
for (const [name, finish] of Object.entries(KEEPING)) {
  test(`after ${name}, only the same account comes back to its place`, async () => {
    for (const one of await start()) {
      const { page, work } = one;
      await finish(page);
      await isEmpty(one);
      await page.send("Fetch.disable");
      if (await page.run(() => Boolean(document.querySelector("#again")))) await page.click("#again");
      else await page.signIn("anna");
      await page.wait("#title");
      const place = { import: "Import a file", preview: "papers" }[work] ?? PLACE;
      await until(async () => (await page.text("#title")) === place, `the place of the ${work}`);
      await page.close();
    }
    for (const one of await start()) {
      const { page, work } = one;
      await finish(page);
      await isEmpty(one);
      await page.send("Fetch.disable");
      if (await page.run(() => Boolean(document.querySelector("#again")))) {
        await signInElsewhere(page);
        await page.click("#again");
      } else {
        await page.signIn("cleo");
      }
      await page.wait("#who");
      await page.wait(ROW);
      assert.match(await page.text("#who"), /cleo/);
      await hasNoMark(page, work);
      await forgets(page, work);
    }
  });
}

/** Presses the button that starts with a text. */
const press = (page, text) => page.run((text) => {
  [...document.querySelectorAll("button")].find((one) => one.textContent.startsWith(text)).click();
}, text);

/** Waits until a part of the page shows a mark. The list of collections beside it always has one. */
const showsMark = (page, part) => until(() => page.run((part) => (
  /zq/i.test(document.querySelector(part)?.textContent ?? "")), part), `a mark in ${part}`);

/** Opens an automatic chart whose largest group has a mark as its name. */
async function showChart(page) {
  await showRecords(page, "tasks");
  await page.click(".stage > header .tabs button:nth-of-type(2)");
  await showsMark(page, ".charts article");
}

/** Windows and screens that have data without an open change. */
const WINDOWS = {
  async "a file before its upload"(page) {
    await openPaper(page);
    await choose(page, ".file input", `${FILE}.xlsx`);
    await page.wait(".file .question button");
    await page.send("DOM.disable");
  },
  async "a file for a new record"(page) {
    await openPaper(page);
    await page.click("#add");
    await page.wait("#field-scan");
    await choose(page, "#field-scan", `${FILE}.xlsx`);
    // The page looks into the file, and then writes a note under the input.
    await page.wait("#field-scan ~ div .note");
    await page.send("DOM.disable");
  },
  async "the rules"(page) {
    await page.click("#rules");
    await page.wait("#rules-check");
  },
  async "a new collection"(page) {
    await page.click("#new-collection");
    await page.wait("#collection-name");
    await page.type("#collection-name", PLACE);
  },
  async "new fields"(page) {
    await page.click("#add-field");
    await page.wait("#new-fields-check");
    await page.run((...parts) => {
      document.querySelector("dialog .fields input").value = parts.join("");
      [...document.querySelectorAll("dialog .detail input")].at(-1).value = parts.join("");
    }, VALUE.slice(0, 2), VALUE.slice(2));
  },
  async "the test of a pattern"(page) {
    await press(page, "Ask a query");
    await page.wait("#test-pattern");
    await page.type("#query", PLACE);
    await page.click("#test-pattern");
    await page.wait("#pattern-window[open]");
    await page.type("#pattern-values", VALUE);
  },
  async "a deletion"(page) {
    await page.run(() => document.querySelector(".grid-row:not(.waiting) > div").click());
    await page.wait("#edit");
    await page.click("#edit");
    await page.wait("#delete");
    await page.click("#delete");
    await page.wait("dialog.ask");
  },
  async "an undo"(page) {
    await press(page, "History");
    await page.wait(".changes li[data-change]");
    await press(page, "Take back");
    await page.wait("dialog.ask");
  },
  async "the list of collections"(page) {
    await press(page, "Go to");
    await page.wait("dialog.find li");
  },
  async "an automatic chart"(page) {
    await showChart(page);
    await page.run(() => (document.querySelector(".charts details").open = true));
    await showsMark(page, ".charts details table");
  },
  async "the export of an automatic chart"(page) {
    await showChart(page);
    await page.click('.charts article [title="Export this chart"]');
    await page.wait(".share footer .main:not([disabled])");
    await showsMark(page, ".share .preview");
  },
  async "a plot"(page) {
    await showChart(page);
    await page.click('.charts article [title="Open as a plot"]');
    await page.wait(".plotting:not([aria-busy]) .plot");
    await showsMark(page, ".plotting .plot");
  },
};

test("no window and no screen leaves a name after a sign-out in another tab", async () => {
  for (const [name, show] of Object.entries(WINDOWS)) {
    const page = await open(app, await browser.newContext());
    await page.send("Page.bringToFront");
    await page.signIn("anna");
    await page.wait(ROW);
    await page.click('[data-collection^="zq"]');
    await until(() => page.run(() => document.querySelector(".grid-row:not(.waiting)")?.textContent.includes("zq")), "the record");
    await show(page);
    assert.ok(marksIn(await all_(page)).length, name);
    const other = await open(app, page.context);
    await other.wait("#who");
    await other.click("#sign-out");
    await page.wait("#name");
    await hasNoMark(page, name);
    await forgets(page, name);
  }
});

/** A page with the records of a collection. */
async function list(collection) {
  const page = await open(app, await browser.newContext());
  await page.send("Page.bringToFront");
  await page.signIn("anna");
  await page.wait(ROW);
  await page.click(`[data-collection="${collection}"]`);
  await page.wait(`[aria-label="Records of ${collection}"] ${ROW}`);
  return page;
}

test("a drawing of the table that waits at the end of a session does not run", async () => {
  // The table reads each time with a pattern.
  const times = Array.from({ length: 100 }, (_, i) => new Date(Date.UTC(2026, 0, 1, 0, i)).toISOString());
  const maker = await list("orders");
  await maker.run(async (times) => {
    const { call } = await import("/session.js");
    await call("/api/write", { changes: [{ op: "create_collection", collection: "visits", fields: [{ name: "at", type: "timestamp" }] }] });
    await call("/api/write", { changes: times.map((at) => ({ op: "insert", collection: "visits", record: { at } })) });
  }, times);
  const page = await list("visits");
  // `RegExp.input` is the last text that a pattern of the page fitted.
  const [before, after] = await page.run(async () => {
    const frames = () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
    const grid = document.querySelector(".grid");
    grid.scrollTop = 1000;
    await frames();
    const before = RegExp.input;
    grid.scrollTop = 2000;
    grid.dispatchEvent(new Event("scroll"));
    dispatchEvent(new CustomEvent("lobster-other-tab", { detail: "left" }));
    await frames();
    return [before, RegExp.input];
  });
  assert.match(before, /^2026-01-01T/);
  assert.equal(after, "");
});

test("the input of a link does not look at its text after the end of a session", async () => {
  const page = await list("orders");
  await page.click("#add");
  await page.wait("#field-customer");
  const look = (isEnd) => page.run(async (isEnd) => {
    const input = document.querySelector("#field-customer");
    input.value = "4711";
    input.dispatchEvent(new Event("input"));
    if (isEnd) dispatchEvent(new CustomEvent("lobster-other-tab", { detail: "left" }));
    // Only the steps that need no new task run here.
    for (let i = 0; i < 50; i++) await null;
    return RegExp.input;
  }, isEnd);
  // The first look can wait for the server.
  await until(async () => (await look(false)) === "4711", "the text of the link");
  assert.equal(await look(true), "");
});

test("the page of the sign-in does not quote an answer that it cannot read", async () => {
  const page = await open(app, await browser.newContext());
  await answer(page, "/api/me", 200, `{"name": ${PLACE}`);
  await page.signIn("anna");
  await until(async () => (await page.text("#error")) === "This page had an error. Try again.", "the message");
  await hasNoMark(page, "a broken answer");
});

test("a text of the database server is not on the page of the sign-in", async () => {
  const page = await open(app, await browser.newContext());
  const body = JSON.stringify({ error: { code: "forbidden", message: `no right to ${PLACE}`, hint: VALUE } });
  for (const status of [400, 403, 404, 409, 422]) {
    await answer(page, "/api/me", status, body);
    await page.signIn("anna");
    await until(async () => (await page.text("#error")) === "The server refused the request.", `the message for ${status}`);
    await hasNoMark(page, String(status));
  }
});

test("a stopped server and an answer that is not a yes leave only a number", async () => {
  const own = await web(data);
  const all = await start("anna", own);
  await own.stop();
  for (const { work, page } of all) {
    await page.send("Fetch.disable");
    await move(page, { day: 61_000 });
    await page.wait("#lost[open]");
    // The page behind this window is still there for a person who copies an edit.
    const text = await page.text("#lost");
    assert.ok(text.includes(LOST[work]), text);
    assert.deepEqual(marksIn(text), []);
    await move(page, { day: 31 * MINUTE });
    await isEmpty({ work, page }, "#lost");
    await forgets(page, work);
  }
  for (const one of await start()) {
    await answer(one.page, "/api/challenge", 200, "{}");
    await move(one.page, { day: 61_000 });
    await isEmpty(one, "#lost[open]");
    await forgets(one.page, one.work);
  }
});
