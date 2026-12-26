// WEB-07, WEB-24: the data of a page while nobody confirms its session: a hidden tab, a computer that
// slept, and a server without an answer. See security.mjs.

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { after, afterEach, before, test } from "node:test";

import { chrome, end, PASSWORD, shop, sleep, web } from "./chrome.mjs";
import {
  CLOCKS, covered, edit, hasEdit, hidesAll, hold, isCovered, isEmpty, move, ROWS, shown, until,
} from "./parts/covers.mjs";

const NEXT = "another shop sentence 8";
const HOUR = 60 * 60 * 1000;

let data;
let app;
let browser;
const pages = new Set();

before(async () => {
  data = await shop();
  [app, browser] = await Promise.all([web(data), chrome()]);
});
after(end);
afterEach(async () => {
  for (const page of pages) await page.close().catch(() => {});
  pages.clear();
});

async function tab(context) {
  const page = await browser.open("about:blank", context);
  pages.add(page);
  await page.send("Page.addScriptToEvaluateOnNewDocument", { source: CLOCKS });
  await page.goto(app.found);
  return page;
}

async function signIn(name = "anna", password = PASSWORD) {
  const context = await browser.newContext();
  const page = await tab(context);
  await page.signIn(name, password);
  await page.wait(ROWS);
  return Object.assign(page, { context });
}

/** Lets a request go on. The page can have given up on it. */
const release = (page, requestId) => page.send("Fetch.continueRequest", { requestId }).catch(() => {});

/** Puts another tab before the page. Without the emulation, Chrome hides the page as for a person. */
async function hide(page) {
  await page.send("Emulation.setFocusEmulationEnabled", { enabled: false });
  const other = await browser.open("about:blank", page.context);
  pages.add(other);
  await other.send("Page.bringToFront");
  await until(() => page.run(() => document.visibilityState === "hidden"), "a hidden page");
}

test("a hidden page covers its data, and a return waits for the server", async () => {
  const page = await signIn();
  await edit(page);
  await hide(page);
  assert.ok(await isCovered(page), "the cover is there before somebody returns");
  await hidesAll(page);
  const held = await hold(page);
  await page.send("Page.bringToFront");
  await until(() => held.length, "a question about the session");
  assert.equal(await page.run(() => document.visibilityState), "visible");
  await hidesAll(page);
  // A key goes nowhere.
  for (const key of ["Tab", "Escape", "Escape", "x"]) {
    await page.send("Input.dispatchKeyEvent", { type: "keyDown", key, code: key, text: key === "x" ? "x" : undefined });
  }
  await hidesAll(page);
  await page.send("Fetch.disable");
  await shown(page);
  await hasEdit(page);
  assert.deepEqual(page.console, []);
});

test("a question from before the return does not uncover the page", async () => {
  const page = await signIn();
  await edit(page);
  await hide(page);
  const held = await hold(page);
  await page.run(() => void dispatchEvent(new Event("focus")));
  await until(() => held.length === 1, "a question while nobody sees the page");
  await page.send("Page.bringToFront");
  await until(() => page.run(() => document.visibilityState === "visible"), "the return");
  await release(page, held[0]);
  await until(() => held.length === 2, "a question from after the return");
  await hidesAll(page);
  await release(page, held[1]);
  await shown(page);
  await hasEdit(page);
});

test("a question from before a key does not uncover a page that the browser calls hidden", async () => {
  const page = await signIn();
  await edit(page);
  await hide(page);
  const held = await hold(page);
  await page.run(() => void dispatchEvent(new Event("focus")));
  await until(() => held.length === 1, "a question while nobody sees the page");
  await page.run(() => addEventListener("keydown", (e) => (window.sawKey = e.isTrusted), true));
  await page.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Shift", code: "ShiftLeft" });
  await until(() => page.run(() => window.sawKey), "the key");
  await release(page, held[0]);
  await sleep(600);
  assert.ok(await isCovered(page), "only a question from after the key counts");
});

test("a frozen page covers its data and asks when it goes on", async () => {
  const page = await signIn();
  await edit(page);
  await hide(page);
  await page.send("Page.setWebLifecycleState", { state: "frozen" });
  await sleep(200);
  await page.send("Page.setWebLifecycleState", { state: "active" });
  assert.ok(await isCovered(page));
  await page.send("Page.bringToFront");
  await shown(page);
  await hasEdit(page);
});

test("a jump of one clock covers a page that somebody looks at", async () => {
  for (const by of [{ day: HOUR / 3 }, { steady: HOUR / 3 }, { day: -HOUR }]) {
    const page = await signIn();
    await edit(page);
    const held = await hold(page);
    await sleep(500);
    assert.deepEqual([await isCovered(page), held.length], [false, 0], "nothing happens without a reason");
    await move(page, by);
    await covered(page);
    await until(() => held.length, "a question about the session");
    await hidesAll(page);
    await page.send("Fetch.disable");
    await shown(page);
    await hasEdit(page);
    await page.close();
  }
});

test("an answer from before the sleep does not count", async () => {
  const page = await signIn();
  await page.run(() => (AbortSignal.timeout = () => new AbortController().signal));
  const held = await hold(page);
  await move(page, { day: 2 * 60 * 1000 });
  await until(() => held.length === 1, "a question");
  await move(page, { day: HOUR / 4 });
  await release(page, held[0]);
  await until(() => held.length === 2, "a second question");
  await hidesAll(page);
  await release(page, held[1]);
  await shown(page);
});

test("a sleep during the last question means no answer, on each clock", async () => {
  for (const clock of ["day", "steady"]) {
    const page = await signIn();
    await page.run(() => (AbortSignal.timeout = () => new AbortController().signal));
    await edit(page);
    const held = await hold(page);
    await move(page, { [clock]: 6 * 60 * 1000 });
    await until(() => held.length === 1, "the last question");
    await hidesAll(page);
    await sleep(500);
    assert.equal(held.length, 1);
    await hidesAll(page);
    await move(page, { [clock]: 6 * 60 * 1000 + 6000 });
    await isEmpty(page, /did not confirm your session.*One change was not saved\./);
    await release(page, held[0]);
    await sleep(300);
    await isEmpty(page, /did not confirm your session/);
    await page.close();
  }
});

test("a covered page stays covered when the connection is refused", async () => {
  const page = await signIn();
  await edit(page);
  const held = await hold(page);
  await move(page, { day: 71_000 });
  await until(() => held.length, "a question");
  await hidesAll(page);
  // Writes down each moment in which somebody could see the data.
  await page.run(() => {
    window.leaks = 0;
    const look = () => {
      const isHidden = document.documentElement.classList.contains("covered");
      if (document.querySelector(".workspace") && !isHidden) window.leaks++;
    };
    new MutationObserver(look).observe(document, { subtree: true, childList: true, attributes: true });
  });
  await page.send("Fetch.failRequest", { requestId: held.at(-1), errorReason: "ConnectionRefused" });
  await page.wait("#lost[open]");
  const seen = await page.run(() => ({
    data: document.querySelectorAll(".workspace, .grid-row, .behind, #cover").length,
    text: document.body.textContent,
    leaks: window.leaks,
  }));
  assert.deepEqual([seen.data, seen.leaks], [0, 0]);
  assert.match(seen.text, /One change was not saved\./);
  assert.ok(!seen.text.includes("Lia"));
});

test("without an answer, the data stays hidden and then leaves the page", async () => {
  const page = await signIn();
  await edit(page);
  const held = await hold(page);
  await move(page, { day: 2 * 60 * 1000 });
  await until(() => held.length > 2, "more questions");
  await hidesAll(page);
  // A short failure loses nothing.
  await page.send("Fetch.disable");
  await shown(page);
  await hasEdit(page);

  const again = await hold(page);
  await move(page, { day: 4 * 60 * 1000 });
  await until(() => again.length > 2, "more questions");
  await move(page, { day: 10 * 60 * 1000 });
  await isEmpty(page, /did not confirm your session.*One change was not saved\./);
  await page.send("Fetch.disable");
  await page.click("#again");
  await page.wait(ROWS);
});

test("a sleep of some minutes loses no edit when the server confirms the session", async () => {
  const page = await signIn();
  await edit(page);
  const held = await hold(page);
  await move(page, { day: 20 * 60 * 1000 });
  await until(() => held.length, "a question");
  await hidesAll(page);
  await page.send("Fetch.disable");
  await shown(page);
  await hasEdit(page);
});

test("when the time of a session is over, the data goes before any answer", async () => {
  for (const by of [{ day: 31 * 60 * 1000 }, { steady: 31 * 60 * 1000 }]) {
    const page = await signIn();
    await edit(page);
    const held = await hold(page);
    await move(page, by);
    await until(() => page.run(() => !document.querySelector(".workspace")), "a page without data");
    await until(() => held.length, "a question");
    const text = await page.run(() => document.body.textContent);
    assert.ok(!/Lia|anna|customers/.test(text), text);
    await page.close();
  }
  // Each request is a use, so only the longest time ends this session.
  const page = await signIn();
  const hours = () => page.run(async () => {
    const { call } = await import("/session.js");
    let count = 0;
    // The clock of the server does not move, so it confirms the session, and the page then shows the data
    // again. This looks at the moment of the end.
    let end = null;
    addEventListener("lobster-unconfirmed", ({ detail }) => {
      end ??= { isByTime: detail.isByTime, data: document.querySelectorAll(".workspace, .grid-row").length };
    });
    while (!end && count < 30) {
      window.moved.day += 29 * 60 * 1000;
      await call("/api/describe", {}, undefined, "text").catch(() => {});
      await new Promise((done) => setTimeout(done, 250));
      count++;
    }
    return { ...end, hours: (count * 29) / 60 };
  });
  const end = await hours();
  assert.ok(end.hours >= 12 && end.hours < 12.5, `${end.hours} hours`);
  assert.deepEqual([end.isByTime, end.data], [true, 0]);
});

test("without a refused connection, a stopped server leaves no data on the page", async () => {
  const ways = {
    "another start": (page, requestId) => page.send("Fetch.fulfillRequest", { requestId, responseCode: 421 }),
    "another program": (page, requestId) => page.send("Fetch.fulfillRequest", {
      requestId, responseCode: 302, responseHeaders: [{ name: "Location", value: "/other" }],
    }),
    "a connection that breaks": async (page, requestId) => {
      await sleep(1200);
      await page.send("Fetch.failRequest", { requestId, errorReason: "ConnectionReset" });
    },
  };
  for (const [name, way] of Object.entries(ways)) {
    const page = await signIn();
    await edit(page);
    page.paused = ({ requestId }) => way(page, requestId).catch(() => {});
    await page.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/me" }] });
    await page.run(async () => (await import("/session.js")).call("/api/me").catch(() => {}));
    await page.wait("#lost[open]");
    const seen = await page.run(() => ({
      data: document.querySelectorAll(".workspace, .grid-row, .behind, #who, #cover").length,
      text: document.body.textContent,
    }));
    assert.equal(seen.data, 0, name);
    assert.match(seen.text, /One change was not saved\./, name);
    assert.ok(!seen.text.includes("Lia"), name);
    await page.close();
  }
});

test("a new account with an old name does not get the text of the last one", async () => {
  const add = () => data.run(["web-account", "add", "shop.lobster", "gina", "--role", "read", "--from", "-"], PASSWORD);
  const remove = () => data.run(["web-account", "remove", "shop.lobster", "gina"]);
  add();
  const page = await signIn("gina");
  await page.click(".side button:nth-of-type(2)");
  await page.type("#query", "orders | take 3");
  remove();
  add();
  await move(page, { day: 31 * 60 * 1000 });
  await isEmpty(page, /^Your session ended/);
  assert.equal(await page.run(() => document.querySelector("#name").value), "");
  await page.signIn("gina");
  await page.wait(ROWS);
  assert.equal(await page.text("#title"), "customers");
});

test("a kept text goes away after twelve hours", async () => {
  for (const [hours, title] of [[11, "Ask a query"], [12, "customers"]]) {
    const page = await signIn();
    await page.click(".side button:nth-of-type(2)");
    await page.type("#query", "orders | take 3");
    await page.run(async () => {
      const { call } = await import("/session.js");
      await call("/api/sign-out");
      window.moved.day += 31 * 60 * 1000;
    });
    await isEmpty(page, /^Your session ended/);
    await page.run((by) => void (window.moved.day += by), hours * HOUR);
    await page.signIn("anna");
    await until(() => page.run(() => Boolean(document.querySelector("#query, .grid-row:not(.waiting)"))), "a screen");
    assert.equal(await page.text("#title"), title, `${hours} hours`);
    await page.close();
  }
});

test("an error of the server is not a yes", async () => {
  const page = await signIn();
  await edit(page);
  for (const responseCode of [429, 500, 502, 503]) {
    let count = 0;
    page.paused = ({ requestId }) => {
      count++;
      const body = Buffer.from('{"error":{"code":"x","message":"x"}}').toString("base64");
      page.send("Fetch.fulfillRequest", { requestId, responseCode, body }).catch(() => {});
    };
    await page.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/challenge" }] });
    const day = await page.run(() => window.moved.day);
    await move(page, { day: day + 61_000 });
    await until(() => count > 2, "more questions");
    await hidesAll(page);
    await page.send("Fetch.disable");
    await shown(page);
    await hasEdit(page);
  }
});

test("a page without its server shows the data only until somebody leaves it, or until the time is over", async () => {
  for (const isLeft of [true, false]) {
    const own = await web(data);
    const context = await browser.newContext();
    const page = Object.assign(await browser.open("about:blank", context), { context });
    pages.add(page);
    await page.send("Page.addScriptToEvaluateOnNewDocument", { source: CLOCKS });
    await page.goto(own.found);
    await page.signIn("anna");
    await page.wait(ROWS);
    await edit(page);
    await own.stop();
    await move(page, { day: 61_000 });
    await page.wait("#lost");
    await page.click("#lost button");
    await hasEdit(page);
    if (isLeft) await hide(page);
    else await move(page, { day: 31 * 60 * 1000 });
    await until(() => page.run(() => !document.querySelector(".workspace")), "a page without data");
    const left = await page.run(() => ({ all: document.body.textContent, isCovered: Boolean(document.querySelector("#cover")) }));
    assert.match(left.all, /One change was not saved\./);
    assert.ok(!left.all.includes("Lia") && !left.isCovered);
  }
});

test("a session that ended while the page was away: the way back shows no data", async () => {
  const context = await browser.newContext();
  const page = await tab(context);
  await page.signIn("cleo");
  await page.wait(ROWS);
  await page.goto("about:blank");
  const other = await signIn("cleo");
  await other.run(async (old, next) => (await import("/session.js")).call("/api/password", { old, new: next }), PASSWORD, NEXT);
  const { entries, currentIndex } = await page.send("Page.getNavigationHistory");
  await page.send("Page.navigateToHistoryEntry", { entryId: entries[currentIndex - 1].id });
  await page.wait("#name");
  assert.ok(!(await page.run(() => document.documentElement.outerHTML)).includes("Signed in as"));
  await other.wait("#name, #who");
});

test("WEB-23: a file for a download leaves the page with the session", async () => {
  const page = await signIn();
  await page.run(async () => {
    const [make, forget] = [URL.createObjectURL, URL.revokeObjectURL];
    window.files = new Set();
    URL.createObjectURL = (file) => {
      const address = make.call(URL, file);
      window.files.add(address);
      return address;
    };
    URL.revokeObjectURL = (address) => {
      window.files.delete(address);
      forget.call(URL, address);
    };
    (await import("/export.js")).askExport("customers | take 3", "x");
    document.querySelector("dialog.ask .main").click();
  });
  await until(() => page.run(() => window.files.size === 1), "a file");
  await page.click("#sign-out");
  await page.wait("#name");
  assert.equal(await page.run(() => window.files.size), 0);
});

test("WEB-09: a page that nobody touches finds a changed account", async () => {
  const add = (name) => data.run(["web-account", "add", "shop.lobster", name, "--role", "write", "--from", "-"], PASSWORD);
  const tokens = path.join(data.dir, "shop.lobster.tokens");
  const ways = {
    dora: () => data.run(["web-account", "remove", "shop.lobster", "dora"]),
    emil: () => data.run(["token", "remove", "shop.lobster", "emil"]),
    fred: () => {
      const text = fs.readFileSync(tokens, "utf8");
      const next = text.replace(/("name":\s*"fred",\s*"role":\s*)"write"/, '$1"read"');
      assert.notEqual(next, text);
      fs.writeFileSync(`${tokens}.next`, next, { mode: 0o600 });
      fs.renameSync(`${tokens}.next`, tokens);
    },
  };
  for (const [name, change] of Object.entries(ways)) {
    add(name);
    // In the first tab nothing happens, and the second one is hidden.
    const page = await signIn(name);
    const hidden = await tab(page.context);
    await hidden.wait(ROWS);
    await hidden.send("Emulation.setFocusEmulationEnabled", { enabled: false });
    await page.send("Page.bringToFront");
    await until(() => hidden.run(() => document.visibilityState === "hidden"), "a hidden page");
    // The server asks about the token at most every five seconds.
    await sleep(5100);
    const before = page.requests.length;
    change();
    await move(page, { day: 61_000 });
    await isEmpty(page, /^Your session ended\. Sign in again\.$/);
    await isEmpty(hidden, /^Your session ended\. Sign in again\.$/);
    const asked = page.requests.slice(before).filter((url) => url.includes("/api/") && !url.endsWith("/api/challenge"));
    assert.deepEqual(asked, [], `${name}: the page asked only about its session`);
    await hidden.close();
    await page.close();
  }
});
