// WEB-07, WEB-24: the message at the end of a session has fixed texts and numbers. No value of a record and
// no name of a file is in the page after it. See exports.mjs for a new password and a new role.

import assert from "node:assert/strict";
import { after, afterEach, before, test } from "node:test";

import { chrome, end, PASSWORD, shop, sleep, web } from "./chrome.mjs";
import { asTable, catchFiles, expect, in3d, isOpen, saved, showCharts, showPlot } from "./parts/charts.mjs";
import { answer, CLOCKS, move, ROWS, until } from "./parts/covers.mjs";

/** It is in most of the records, so the headline of an automatic chart has it. */
const VALUE = "Zanzibar Quince";
const CHART = "One chart was not exported. Export it again.";
const RECORDS = "One list of records was not exported. Export it again.";
const EXPORT = '[title="Export this chart"]';
const READY = ".share footer .main:not([disabled])";
const MINUTE = 60_000;

let data;
let app;
let browser;
const pages = new Set();

before(async () => {
  data = await shop();
  data.run(["web-account", "add", "shop.lobster", "dora", "--role", "write", "--from", "-"], PASSWORD);
  [app, browser] = await Promise.all([web(data), chrome()]);
  const page = await signIn();
  await page.run(async (value) => {
    const fields = [{ name: "place", type: "string" }, { name: "day", type: "date" }, { name: "nights", type: "int" }];
    const visit = (place, month, day) => (
      { op: "insert", collection: "visits", record: { place, day: `2026-0${month}-0${day}`, nights: day } });
    const visits = [1, 2, 3, 4, 5, 6].flatMap((month) => [visit(value, month, 3), visit("Rome", month, 1)]);
    const { call } = await import("/session.js");
    await call("/api/write", { changes: [{ op: "create_collection", collection: "visits", fields }, ...visits] });
  }, VALUE);
});
after(end);
afterEach(async () => {
  for (const page of pages) await page.close().catch(() => {});
  pages.clear();
});

async function tab(context, address = app.found) {
  const page = await browser.open("about:blank", context);
  pages.add(page);
  await page.send("Page.addScriptToEvaluateOnNewDocument", { source: CLOCKS });
  await page.goto(address);
  return page;
}

async function signIn(name = "anna", address = app.found) {
  const context = await browser.newContext();
  const page = await tab(context, address);
  await page.send("Page.bringToFront");
  await page.signIn(name);
  await page.wait(ROWS);
  return Object.assign(page, { context });
}

/** Writes down each text of the page from the moment when its data is gone. */
const listen = (page) => page.run(() => {
  window.look?.disconnect();
  window.said = [];
  const look = (window.look = new MutationObserver(() => window.said.push(document.body.textContent)));
  const start = () => look.observe(document.body, { subtree: true, childList: true, characterData: true });
  addEventListener("lobster-cleared", start, { once: true });
});

/** Holds the answers for `path` just before the page. */
async function hold(page, path) {
  const held = [];
  page.paused = ({ requestId }) => held.push(requestId);
  await page.send("Fetch.enable", { patterns: [{ urlPattern: `*${path}`, requestStage: "Response" }] });
  return held;
}

/** Each opens a screen, and returns the button for the export. */
const screens = {
  "an automatic chart": async (page) => {
    await showCharts(page, "visits");
    return `.first ${EXPORT}`;
  },
  "a 3D view": async (page) => {
    await showCharts(page, "visits");
    await in3d(page);
    await expect(page, isOpen, true);
    return `.first ${EXPORT}`;
  },
  "a plot": async (page) => {
    await showPlot(page, "visits");
    return `.plotting ${EXPORT}`;
  },
};

/** Starts to save the web page of a chart, and holds it on its way. Returns the name of its file. */
async function exporting(page, open) {
  const button = await open(page);
  await catchFiles(page);
  await page.click(button);
  const { name } = await saved(page, "html");
  await page.click(button);
  await page.wait(READY);
  await listen(page);
  const held = await hold(page, "/api/plot");
  await page.click('.share [data-name="html"]');
  await page.click(READY);
  await until(() => held.length, "the file");
  assert.deepEqual(await page.run(async () => [...(await import("/ui.js")).openExports.values()]), ["chart"]);
  return name.replace(/\.html$/, "");
}

/** Nobody finds one of the texts in the page, in what it said since the end, or in what it stored. */
async function hasNone(page, texts, about) {
  const places = await page.run(async () => {
    const { openExports, unsaved } = await import("/ui.js");
    return {
      page: document.documentElement.outerHTML,
      inputs: [...document.querySelectorAll("input, textarea, select")].map(({ value }) => value).join(),
      title: document.title,
      address: `${location.href} ${window.name} ${JSON.stringify(history.state)}`,
      storage: JSON.stringify([{ ...localStorage }, { ...sessionStorage }, await indexedDB.databases()]),
      lists: [...openExports.values(), ...unsaved].join(),
      said: (window.said ?? []).join("\n"),
    };
  });
  for (const [place, found] of Object.entries(places)) {
    for (const text of texts) assert.ok(!found.toLowerCase().includes(text.toLowerCase()), `${about}: ${text} is in ${place}`);
  }
  assert.equal(places.lists, "", about);
}

const has = (page, text) => page.run((text) => (window.said ?? []).some((said) => said.includes(text)), text);
const isWithoutData = (page) => until(() => page.run(() => !document.querySelector(".workspace")), "a page without data");

/** Each ends the session of a page, and returns the start of its message, or `null` for an end without one. */
const ways = {
  async "a sign-out at another tab"(page) {
    const other = await tab(page.context);
    await other.wait(ROWS);
    await other.click("#sign-out");
    await page.wait("#name");
    return "You signed out in another tab.";
  },
  async "another person at another tab"(page) {
    const other = await tab(page.context);
    await other.wait(ROWS);
    await other.run(async (password) => (await import("/session.js")).signIn("bo", password), PASSWORD);
    await until(async () => /bo$/.test((await page.text("#who")) ?? ""), "the page of the other person");
    await page.wait(ROWS);
    return "Another tab signed in.";
  },
  async "the end of the time"(page) {
    await answer(page, "/api/challenge", 401, '{"error":{"code":"unauthorized","message":"Sign in."}}');
    await move(page, { day: 31 * MINUTE });
    await page.wait("#name");
    return "Your session ended. Sign in again.";
  },
  async "no confirmation"(page) {
    await answer(page, "/api/challenge", 503, '{"error":{"code":"x","message":"x"}}');
    await move(page, { steady: 6 * MINUTE, day: 6 * MINUTE });
    await page.wait("#again");
    return "The server did not confirm your session, so the data left this page.";
  },
  async "a sign-out here"(page) {
    await page.click("#sign-out");
    await page.wait("#name");
    return null;
  },
  async "a new load of the page"(page) {
    await page.reload();
    await page.wait(ROWS);
    return null;
  },
};

/** The next person at this page sees nothing of it. After a new try, the same one is back at the chart. */
async function goOn(page, texts, about) {
  await page.send("Fetch.disable");
  if (await page.run(() => Boolean(document.querySelector("#again")))) {
    await page.click("#again");
    await page.wait('[aria-label="Records of visits"], .charts');
    // The data is there again for the same person, so only the texts after the next end count.
    await listen(page);
  } else {
    if (await page.run(() => Boolean(document.querySelector("#name")))) await page.signIn("cleo");
    await page.wait(ROWS);
    await hasNone(page, texts, `${about}, later`);
  }
  await page.click("#sign-out");
  await page.wait("#name");
  await hasNone(page, texts, `${about}, after the next sign-out`);
}

async function check(page, name, way, about) {
  const start = await way(page);
  if (start) await until(() => has(page, `${start} ${CHART}`), `the message: ${about}`);
  else assert.equal(await has(page, "not exported"), false, about);
  await hasNone(page, [VALUE, name], about);
  await goOn(page, [VALUE, name], about);
}

test("each end of a session during the export of an automatic chart names nothing", async () => {
  for (const [about, way] of Object.entries(ways)) {
    const page = await signIn();
    const name = await exporting(page, screens["an automatic chart"]);
    assert.ok(name.includes(VALUE), name);
    await check(page, name, way, about);
    assert.deepEqual(page.console, [], about);
  }
});

test("the end of a session during the export of a 3D view or a plot names nothing", async () => {
  for (const about of ["a 3D view", "a plot"]) {
    const page = await signIn();
    const name = await exporting(page, screens[about]);
    await check(page, name, ways["a sign-out at another tab"], about);
  }
});

test("the end of a session before the file of a live frame is out names nothing", async () => {
  const page = await signIn();
  const button = await screens["a plot"](page);
  await asTable(page);
  await page.click(button);
  await page.wait(READY);
  await page.click('.share [data-name="frame"]');
  await page.wait(".frame-form");
  await listen(page);
  // The file waits for this answer.
  const held = await hold(page, "/api/challenge");
  await page.run((value) => {
    document.querySelector('.frame-form input[type="text"]').value = value;
    document.querySelector('.frame-form input[type="url"]').value = "https://shop.example";
    document.querySelector(".frame-form .main").click();
  }, VALUE);
  await until(() => held.length, "a question about the session");
  await check(page, "lobster-frame-", ways["a sign-out at another tab"], "a live frame");
});

test("after somebody removed the account, the message names no chart", async () => {
  const page = await signIn("dora");
  const name = await exporting(page, screens["an automatic chart"]);
  await check(page, name, async () => {
    data.run(["web-account", "remove", "shop.lobster", "dora"]);
    // The server looks at the account at most every five seconds.
    await sleep(5100);
    await move(page, { day: 61_000 });
    await page.wait("#name");
    return "Your session ended. Sign in again.";
  }, "a removed account");
});

test("the message about a stopped server names no chart, also after the data is gone", async () => {
  const own = await web(data);
  const page = await signIn("anna", own.found);
  const name = await exporting(page, screens["an automatic chart"]);
  await own.stop();
  await move(page, { day: 61_000 });
  await page.wait("#lost[open]");
  assert.equal(await page.text("#chart"), CHART);
  const lost = await page.text("#lost");
  for (const text of [VALUE, name]) assert.ok(!lost.includes(text), lost);
  await move(page, { day: 31 * MINUTE });
  await isWithoutData(page);
  await until(() => has(page, `This page has no data any more. ${CHART}`), "the message");
  await hasNone(page, [VALUE, name], "a stopped server");
});

test("the end of a session during an export of records names no file and no query", async () => {
  const page = await signIn();
  await listen(page);
  const held = await hold(page, "/api/export");
  await page.run(async (value) => {
    (await import("/export.js")).askExport(`visits | where place = "${value}"`, `${value} list`);
    document.querySelector("dialog.ask .main").click();
  }, VALUE);
  await until(() => held.length, "the file");
  const start = await ways["a sign-out at another tab"](page);
  await until(() => has(page, `${start} ${RECORDS}`), "the message");
  await hasNone(page, [VALUE], "records");
  await goOn(page, [VALUE], "records");
});

test("the message counts the open edits, imports and exports", async () => {
  const page = await signIn();
  await page.run(async (value) => {
    const { HALF_SAVED, NO_ANSWER, openExports, unsaved } = await import("/ui.js");
    for (const state of ["", "a new record", NO_ANSWER, HALF_SAVED]) unsaved.add(`The import of ${value}.csv (${state})`);
    for (let i = 0; i < 3; i++) openExports.set(new AbortController().signal, "chart");
    openExports.set(new AbortController().signal, "records");
    new BroadcastChannel("lobster-session").postMessage("ended");
  }, VALUE);
  await page.wait("#name");
  assert.equal(await page.text("#error"), "Your session ended. Sign in again. 2 changes were not saved. "
    + "One import stopped after its first step: its new collections are saved, and perhaps not its records. "
    + "Look at them before you import the file again. "
    + "One change had no answer yet, so all or a part of it can be saved. Look at the data before you make it again. "
    + `3 charts were not exported. Export them again. ${RECORDS}`);
  await hasNone(page, [VALUE], "numbers");
});
