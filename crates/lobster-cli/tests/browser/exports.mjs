// WEB-07, WEB-09, WEB-23: when the browser gets the file of an export. The file is on its way here while
// the session ends or while nobody looks at the page. See ends.mjs.

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { after, afterEach, before, test } from "node:test";

import { chrome, end, PASSWORD, shop, sleep, web } from "./chrome.mjs";
import { answer, CLOCKS, covered, isEmpty, move, ROWS, shown, until } from "./parts/covers.mjs";
import { filesIn, hasNoFiles } from "./parts/memory.mjs";

/** The page notes each file that it gives to the browser. A test can stop its timer, so that the file is
 * there before the page looks at a clock, and it can hold a question for longer. */
const FILES = `
  window.saved = [];
  window.addresses = 0;
  HTMLAnchorElement.prototype.click = function () { window.saved.push(this.download); };
  const makeAddress = URL.createObjectURL.bind(URL);
  URL.createObjectURL = (file) => (window.addresses++, makeAddress(file));
  const tick = window.setInterval;
  window.setInterval = (work, time) => tick(() => window.isStill || work(), time);
  AbortSignal.timeout = (time) => limit(time);`;
const ENDED = /^Your session ended\. Sign in again\. One list of records was not exported\. Export it again\.$/;

let data;
let app;
let browser;
const pages = new Set();

before(async () => {
  data = await shop();
  for (const name of ["dora", "emil", "fred"]) {
    data.run(["web-account", "add", "shop.lobster", name, "--role", "write", "--from", "-"], PASSWORD);
  }
  [app, browser] = await Promise.all([web(data), chrome()]);
});
after(end);
afterEach(async () => {
  for (const page of pages) await page.close().catch(() => {});
  pages.clear();
});

async function signIn(name = "anna") {
  const context = await browser.newContext();
  const page = await browser.open("about:blank", context);
  pages.add(page);
  await page.send("Page.addScriptToEvaluateOnNewDocument", { source: CLOCKS + FILES });
  await page.goto(app.found);
  await page.signIn(name);
  await page.wait(ROWS);
  return Object.assign(page, { context });
}

/** Starts an export, and holds its file and the answers for `others` just before the page. */
async function startExport(page, ...others) {
  const held = [];
  page.paused = ({ requestId, request }) => held.push({ requestId, path: new URL(request.url).pathname });
  const patterns = ["/api/export", ...others].map((path) => ({ urlPattern: `*${path}`, requestStage: "Response" }));
  await page.send("Fetch.enable", { patterns });
  await page.run(async () => {
    (await import("/export.js")).askExport("customers | take 3", "x");
    document.querySelector("dialog.ask .main").click();
  });
  const next = async (path) => {
    await until(() => held.some((one) => one.path === path), path);
    const [one] = held.splice(held.findIndex((one) => one.path === path), 1);
    return () => page.send("Fetch.continueRequest", { requestId: one.requestId });
  };
  return { held, next, file: await next("/api/export") };
}

const isReady = (page) => until(
  () => page.run(() => /^The file is ready/.test(document.querySelector("dialog.ask form [role=status]")?.textContent)),
  "the file",
);

/** The browser got no file, and the page never made an address for it. */
async function hasNoFile(page) {
  await sleep(300);
  assert.deepEqual(await page.run(() => [window.saved, window.addresses]), [[], 0]);
}

/** Puts another tab before the page. */
async function hide(page) {
  await page.send("Emulation.setFocusEmulationEnabled", { enabled: false });
  const other = await browser.open("about:blank", page.context);
  pages.add(other);
  await other.send("Page.bringToFront");
  await until(() => page.run(() => document.visibilityState === "hidden"), "a hidden page");
  await covered(page);
}

test("the browser gets a file after a yes that is newer than the file", async () => {
  const page = await signIn();
  const { held, next, file } = await startExport(page, "/api/challenge");
  // This question goes out before the file is there.
  await move(page, { day: 61_000 });
  const early = await next("/api/challenge");
  await file();
  await isReady(page);
  await early();
  await until(() => held.length, "another question");
  await hasNoFile(page);
  await (await next("/api/challenge"))();
  await until(() => page.run(() => window.saved.length), "a file");
  assert.deepEqual(await page.run(() => [window.saved, window.addresses]), [["x.xlsx"], 1]);
  await until(() => page.run(() => !document.querySelector("dialog")), "the end of the window");
});

test("WEB-07: after a sleep of 31 minutes, the browser gets no file", async () => {
  for (const by of [{ day: 31 * 60 * 1000 }, { steady: 31 * 60 * 1000 }]) {
    const page = await signIn();
    const { held, file } = await startExport(page, "/api/challenge");
    await page.run(() => void (window.isStill = true));
    await move(page, by);
    await file();
    await until(() => page.run(() => !document.querySelector(".workspace")), "a page without data");
    await hasNoFile(page);
    // The clock of the server did not move, so the test gives its answer.
    await until(() => held.length, "a question");
    const body = Buffer.from('{"error":{"code":"unauthorized","message":"Sign in."}}').toString("base64");
    await page.send("Fetch.fulfillRequest", { requestId: held[0].requestId, responseCode: 401, body });
    await isEmpty(page, ENDED);
    await hasNoFile(page);
  }
});

test("WEB-09: after a change of the account, the browser gets no file", async () => {
  const tokens = path.join(data.dir, "shop.lobster.tokens");
  const ways = {
    dora: () => data.run(["web-account", "remove", "shop.lobster", "dora"]),
    async emil() {
      const other = await signIn("emil");
      await other.run(async (old) => {
        await (await import("/session.js")).call("/api/password", { old, new: `${old} and more` });
      }, PASSWORD);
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
    const page = await signIn(name);
    const { file } = await startExport(page);
    await page.run(() => void (window.isStill = true));
    await change();
    // The server looks at the account and its token at most every five seconds.
    await sleep(5100);
    assert.ok(await page.run(() => Boolean(document.querySelector(".workspace"))), "the page knows nothing yet");
    await file();
    await isEmpty(page, ENDED);
    await hasNoFile(page);
  }
});

test("a covered page keeps the file until somebody comes back and the server says yes", async () => {
  const page = await signIn();
  const { held, next, file } = await startExport(page, "/api/challenge");
  await hide(page);
  await file();
  await isReady(page);
  // The first yes comes while nobody looks at the page.
  await (await next("/api/challenge"))();
  await hasNoFile(page);
  await page.send("Page.bringToFront");
  const answer = await next("/api/challenge");
  await hasNoFile(page);
  await answer();
  // That question can be from before the return. Then the page asks again.
  await until(async () => {
    if (held.length) await (await next("/api/challenge"))();
    return page.run(() => window.saved.length);
  }, "a file");
  assert.deepEqual(await page.run(() => [window.saved, window.addresses]), [["x.xlsx"], 1]);
});

test("a covered page without a yes drops the file and says so", async () => {
  const page = await signIn();
  const { file } = await startExport(page);
  await hide(page);
  await file();
  await isReady(page);
  await answer(page, "/api/challenge", 503, "{}");
  await move(page, { day: 4 * 60 * 1000 });
  await hasNoFile(page);
  assert.ok(await page.run(() => Boolean(document.querySelector(".workspace"))), "the file still waits");
  await move(page, { day: 6 * 60 * 1000 });
  await isEmpty(page, /did not confirm your session.* One list of records was not exported\. Export it again\.$/);
  await hasNoFile(page);
});

test("a server that stops before its yes, or a person who cancels, gets no file out", async () => {
  const page = await signIn();
  const first = await startExport(page, "/api/challenge");
  await first.file();
  const yes = await first.next("/api/challenge");
  await page.run(() => [...document.querySelectorAll("dialog.ask button")].find((one) => one.textContent === "Cancel").click());
  await yes();
  await hasNoFile(page);
  assert.ok(await page.run(() => Boolean(document.querySelector(".workspace"))));

  const second = await startExport(page);
  page.paused = ({ requestId }) => page.send("Fetch.failRequest", { requestId, errorReason: "ConnectionRefused" });
  await page.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/export", requestStage: "Response" }, { urlPattern: "*/api/challenge" }] });
  await second.file();
  await page.wait("#lost[open]");
  assert.equal(await page.text("#records"), "One list of records was not exported. Export it again.");
  await hasNoFile(page);
});

const cancel = (page) => page.run(() => {
  [...document.querySelectorAll("dialog.ask button")].find((one) => one.textContent === "Cancel").click();
});
const ENDS = {
  "after a save": async (page, yes) => {
    await yes();
    await until(() => page.run(() => window.saved.length), "a file");
  },
  "after Cancel": async (page, yes) => {
    await cancel(page);
    await yes();
  },
  // A page out of sight gets no event for the closed window, so here the file goes after 5 minutes.
  "after Cancel on a page out of sight": async (page, yes) => {
    await hide(page);
    await cancel(page);
    await yes();
    await page.send("Fetch.disable");
    await move(page, { day: 6 * 60 * 1000 });
  },
  "after the end of the session on a page out of sight": async (page, yes) => {
    await hide(page);
    await yes();
    await move(page, { day: 31 * 60 * 1000 });
    await until(() => page.run(() => !document.querySelector(".workspace")), "a page without data");
  },
};
for (const [name, finish] of Object.entries(ENDS)) {
  test(`WEB-07: the page keeps no file in memory ${name}`, async () => {
    const page = await signIn();
    const { next, file } = await startExport(page, "/api/challenge");
    await file();
    await isReady(page);
    assert.equal(await filesIn(page), 1, "the page holds the file before");
    await finish(page, await next("/api/challenge"));
    await hasNoFiles(page, name);
  });
}

/** The window says that the file is gone, and nothing gave it to the browser. */
async function saysTooOld(page) {
  await shown(page);
  assert.match(await page.text("dialog.ask"), /The file waited for more than 5 minutes, so the page threw it away\. Export it again\./);
  await hasNoFile(page);
  assert.ok(await page.run(() => Boolean(document.querySelector(".workspace"))), "the session goes on");
}

/** What a test says about a page that does not do what it must. */
const state = (page) => page.run(() => JSON.stringify({
  visibility: document.visibilityState,
  isCovered: Boolean(document.querySelector("#cover[open]")),
  cover: document.querySelector("#cover")?.textContent,
  isStoppedServer: Boolean(document.querySelector("#lost")),
  isSignedOut: Boolean(document.querySelector("#name")),
  moved: window.moved,
}));

test("WEB-07: a covered page drops the file after 5 minutes, also with a yes each minute", async () => {
  const page = await signIn();
  const { file } = await startExport(page);
  await hide(page);
  await file();
  await isReady(page);
  const asked = () => page.requests.filter((url) => url.endsWith("/api/challenge")).length;
  for (let minute = 1; minute <= 6; minute++) {
    const before = asked();
    await move(page, { day: minute * 61_000, steady: minute * 61_000 });
    // After 5 minutes, Chrome runs the timers of a page that nobody sees only once a minute.
    const from = Date.now();
    while (asked() === before && Date.now() - from < 90_000) await sleep(25);
    if (asked() === before) assert.fail(`no question in minute ${minute}: ${await state(page)}`);
    await sleep(200);
    if (minute === 4) assert.equal(await filesIn(page), 1, "the file still waits");
  }
  await hasNoFiles(page, "after 6 minutes");
  await page.send("Page.bringToFront");
  await saysTooOld(page);
});

test("WEB-07: a covered page gives no file to the browser after a sleep of 6 minutes", async () => {
  for (const by of [{ day: 6 * 60 * 1000 }, { steady: 6 * 60 * 1000 }]) {
    const page = await signIn();
    const { file } = await startExport(page);
    await hide(page);
    await file();
    await isReady(page);
    // The person is back before the page looks at a clock.
    await page.run(() => void (window.isStill = true));
    await move(page, by);
    await page.send("Page.bringToFront");
    await saysTooOld(page);
    await hasNoFiles(page, "after the sleep");
  }
});

test("only the note about a dropped file stays, and it goes with the window, a sign-out or a new export", async () => {
  const notes = (page) => page.run(async () => [...(await import("/ui.js")).openExports.values()]);
  const press = (page, text) => page.run((text) => {
    [...document.querySelectorAll("dialog.ask button")].find((one) => one.textContent === text).click();
  }, text);
  const ways = {
    window: (page) => press(page, "Cancel"),
    async "sign-out"(page) {
      await page.click("#sign-out");
      await page.wait("#name");
      assert.deepEqual(await notes(page), []);
      await page.signIn("cleo");
      await page.wait(".workspace");
    },
    async export(page) {
      await page.send("Fetch.disable");
      await page.run(() => void (document.querySelector("#export-name").value = "y"));
      await press(page, "Export");
      await until(() => page.run(() => window.saved.length), "the new file");
      assert.deepEqual(await page.run(() => window.saved), ["y.xlsx"]);
    },
  };
  for (const [name, leave] of Object.entries(ways)) {
    const page = await signIn();
    const { next, file } = await startExport(page, "/api/challenge");
    await file();
    await isReady(page);
    // The answer to the question comes too late.
    await page.run(() => void (window.isStill = true));
    await move(page, { day: 6 * 60 * 1000 });
    await (await next("/api/challenge"))();
    await page.run(() => void (window.isStill = false));
    await until(async () => /more than 5 minutes/.test(await page.text("dialog.ask")), `the message before: ${name}`);
    assert.deepEqual(await notes(page), ["records"]);
    await hasNoFiles(page, `before: ${name}`);
    await leave(page);
    await until(async () => (await notes(page)).length === 0, `no note after: ${name}`);
  }
});
