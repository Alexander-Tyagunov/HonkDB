// The end of a session in all tabs of a browser, with the real programs. See security.mjs.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";

import { chrome, end, PASSWORD, shop, sleep, web } from "./chrome.mjs";

const NEXT = "another shop sentence 8";
const ROWS = '[aria-label="Records of customers"] .grid-row:not(.waiting)';

let app;
let browser;

before(async () => {
  const data = await shop();
  [app, browser] = await Promise.all([web(data), chrome()]);
});
after(end);

/** Waits for the records. Chrome draws them only in the tab at the front. */
async function seesRows(page) {
  await page.send("Page.bringToFront");
  await page.wait(ROWS);
}

/** Two tabs of one browser with the same session, and records in both. */
async function twoTabs(name, password) {
  const context = await browser.newContext();
  const first = await browser.open(app.found, context);
  await first.signIn(name, password);
  await seesRows(first);
  const second = await browser.open(app.found, context);
  await seesRows(second);
  return [first, second];
}

/** The requests for data. A new page also loads its pictures. */
const asked = (page) => page.requests.filter((url) => url.includes("/api/")).length;

/** The page asks for a sign-in, and nothing of the database is in it. */
async function isEmpty(page, message) {
  await page.wait("#name");
  const seen = await page.run(() => ({
    data: document.querySelectorAll(".workspace, .grid-row, table, dialog, #who").length,
    text: document.querySelector("#error").textContent,
  }));
  assert.equal(seen.data, 0);
  assert.match(seen.text, message);
}

/** Changes the password as the page does it, without its window. */
const newPassword = (page, old, next) => page.run(async (old, next) => {
  const { call } = await import("/session.js");
  return (await call("/api/password", { old, new: next })).changed;
}, old, next);

test("WEB-07: a sign-out clears the other tabs at once", async () => {
  const [first, second] = await twoTabs("anna");
  await second.click("#add");
  await second.wait("#field-name");
  await second.type("#field-name", "Lia");
  const before = asked(second);
  await first.click("#sign-out");
  // Somebody else can sit here now, so the message has no name.
  await isEmpty(second, /^You signed out in another tab\. Some of your changes were not saved\.$/);
  assert.equal(asked(second), before, "the tab needs no request");
  // Without this, the browser would ask before the page loads again.
  assert.equal(await second.run(async () => (await import("/ui.js")).unsaved.size), 0);
  await isEmpty(first, /^$/);

  // A new person in one tab: the other one does not go on with the data of the last person.
  await first.signIn("anna");
  await seesRows(first);
  await second.reload();
  await seesRows(second);
  await first.run(async (password) => (await import("/session.js")).signIn("bo", password), PASSWORD);
  for (let i = 0; i < 200 && !/bo/.test(await second.text("#who")); i++) await sleep(25);
  assert.match(await second.text("#who"), /Signed in as bo/);
  await Promise.all([first.close(), second.close()]);
});

test("WEB-07: after a sign-out in another tab, no message has the name of a file or an edit", async () => {
  const page = await browser.open(app.found, await browser.newContext());
  await page.signIn("anna");
  await seesRows(page);
  const seen = await page.run(async () => {
    const { NO_ANSWER, openExports, unsaved } = await import("/ui.js");
    unsaved.add("The import of secret-1.csv").add(`The import of secret-2.csv (${NO_ANSWER})`);
    openExports.add("secret-3.xlsx");
    dispatchEvent(new CustomEvent("lobster-lost", { detail: { wasWrite: false } }));
    const before = document.querySelector("#lost").textContent;
    dispatchEvent(new CustomEvent("lobster-other-tab", { detail: "left" }));
    return { before, after: document.documentElement.textContent };
  });
  assert.equal(seen.before.match(/secret-\d/g).length, 3);
  assert.doesNotMatch(seen.after, /secret/);
  assert.match(seen.after, /were not saved\. A save had no answer yet, so look at the data.* An export did not finish\./);
  await page.close();
});

/** A tab with an edit, a save without an answer and an export. Each of them has a name. */
async function tabWithNames(context) {
  const page = await browser.open(app.found, context);
  await page.signIn("anna");
  await seesRows(page);
  await page.run(async () => {
    const { NO_ANSWER, openExports, unsaved } = await import("/ui.js");
    unsaved.add("The import of secret-1.csv").add(`The import of secret-2.csv (${NO_ANSWER})`);
    openExports.add("secret-3.xlsx");
  });
  return page;
}
const names = (page) => page.run(() => document.documentElement.textContent.match(/secret-\d/g)?.length ?? 0);

/** Waits until the page has this number of names, and some text again. */
async function hasNames(page, expected, what) {
  let found;
  for (let i = 0; i < 200; i++) {
    found = await names(page);
    if (found === expected && await page.run(() => document.body.innerText.trim() !== "")) return;
    await sleep(25);
  }
  assert.equal(found, expected, what);
}

test("WEB-07: a person who signs in at another tab reads no name of the work of the last one", async () => {
  // The first tab has its data until the new person signs in.
  const context = await browser.newContext();
  const first = await tabWithNames(context);
  const second = await browser.open(app.found, context);
  await seesRows(second);
  // A page that shows the names for a moment would have them in one of these texts.
  await first.run(() => {
    window.texts = "";
    new MutationObserver(() => (window.texts += document.body.textContent)).observe(document, { childList: true, characterData: true, subtree: true });
  });
  const signIn = (page) => page.run(async (password) => {
    await (await import("/session.js")).signIn("bo", password);
  }, PASSWORD);
  await signIn(second);
  for (let i = 0; i < 200 && !/bo/.test(await first.text("#who").catch(() => "")); i++) await sleep(25);
  assert.equal(await names(first), 0);
  assert.match(await first.run(() => window.texts), /Another tab signed in\. Some of your changes were not saved\./);
  assert.doesNotMatch(await first.run(() => window.texts), /secret/);
  await Promise.all([first.close(), second.close()]);

  // The time was over first, so the names are there until somebody signs in, or another end comes.
  for (const next of ["started", "left", "ended"]) {
    const context = await browser.newContext();
    const page = await tabWithNames(context);
    await page.run(() => new BroadcastChannel("lobster-session").postMessage("expired"));
    await page.wait("#name");
    await hasNames(page, 3, "after the time, the person reads what is lost");
    if (next === "started") {
      const other = await browser.open(app.found, context);
      await signIn(other);
      await hasNames(page, 0, next);
      await other.close();
    } else {
      await page.run((next) => new BroadcastChannel("lobster-session").postMessage(next), next);
      await hasNames(page, 0, next);
    }
    assert.match(await page.text("#error"), /^Your session ended\. Sign in again\. Some of your changes were not saved\./);
    await page.close();
  }

  // The message comes later than the new person: the page still waits for the server.
  const late = await tabWithNames(await browser.newContext());
  await late.run(() => {
    window.fetch = (_, { signal }) => new Promise((_, fail) => {
      window.stopWaiting = () => fail(new TypeError("no connection"));
      signal?.addEventListener("abort", () => fail(signal.reason));
    });
    dispatchEvent(new CustomEvent("lobster-unconfirmed", { detail: { isByTime: true } }));
    dispatchEvent(new CustomEvent("lobster-other-tab", { detail: "started" }));
  });
  for (let i = 0; i < 200 && !(await late.run(() => Boolean(window.stopWaiting))); i++) await sleep(25);
  await late.run(() => window.stopWaiting?.());
  await sleep(300);
  assert.equal(await names(late), 0);
  await late.close();
});

test("WEB-07: a new password clears the other tabs at once", async () => {
  const [first, second] = await twoTabs("bo");
  await first.run(() => [...document.querySelectorAll(".foot button")].find((one) => /password/.test(one.textContent)).click());
  await first.wait("dialog.password");
  await first.type("#old-password", PASSWORD);
  await first.type("#new-password", NEXT);
  await first.type("#again-password", NEXT);
  const before = asked(second);
  await first.click("dialog.password .main");
  await isEmpty(first, /password is changed/);
  await isEmpty(second, /session ended/);
  assert.equal(asked(second), before, "the tab needs no request");
  await first.signIn("bo", NEXT);
  await seesRows(first);
  assert.equal(await newPassword(first, NEXT, PASSWORD), true);
  await Promise.all([first.close(), second.close()]);
});

test("WEB-07: a page that nobody touches finds the end of its session itself", async () => {
  const context = await browser.newContext();
  const page = await browser.open("about:blank", context);
  // One minute is too long for a test.
  const source = "const real = setInterval; window.setInterval = (work, time) => real(work, time === 5000 ? 100 : time);"
    + "const now = performance.now.bind(performance); window.minutes = 0; performance.now = () => now() + minutes * 61000;";
  await page.send("Page.addScriptToEvaluateOnNewDocument", { source });
  await page.goto(app.found);
  await page.signIn("cleo");
  await seesRows(page);
  const before = asked(page);
  await page.run(() => void (window.minutes = 1));
  for (let i = 0; i < 200 && asked(page) === before; i++) await sleep(25);
  await sleep(500);
  assert.equal(asked(page), before + 1, "one question each minute");
  assert.ok(await page.run(() => Boolean(document.querySelector("#who"))), "a living session stays");

  // Another browser changes the password, and this one hears nothing of it.
  const other = await browser.open(app.found, await browser.newContext());
  await other.signIn("cleo");
  await seesRows(other);
  assert.equal(await newPassword(other, PASSWORD, NEXT), true);
  await page.run(() => void (window.minutes = 2));
  await isEmpty(page, /session ended/);

  // A person who comes back to a tab does not wait for the clock.
  const back = await browser.open(app.found, await browser.newContext());
  await back.signIn("cleo", NEXT);
  await seesRows(back);
  const third = await browser.open(app.found, await browser.newContext());
  await third.signIn("cleo", NEXT);
  await seesRows(third);
  assert.equal(await newPassword(third, NEXT, PASSWORD), true);
  await back.run(() => document.dispatchEvent(new Event("visibilitychange")));
  await isEmpty(back, /session ended/);
  await Promise.all([page.close(), other.close(), back.close(), third.close()]);
});

test("WEB-07: a screen that is gone sends no later request", async () => {
  const button = (page, text) => page.run((text) => {
    [...document.querySelectorAll(".side button")].find((one) => one.textContent.startsWith(text)).click();
  }, text);
  // Each step starts a screen or a record that needs more than one request after another.
  const steps = [
    (page) => button(page, "items"),
    (page) => page.run((rows) => document.querySelector(rows).querySelector("div").click(), ROWS),
  ];
  const ends = [
    async (page) => {
      await button(page, "History");
      await page.wait("[data-change]");
    },
    async (page) => {
      await page.click("#sign-out");
      await page.wait("#name");
    },
  ];
  for (const step of steps) {
    for (const leave of ends) {
      const page = await browser.open(app.found, await browser.newContext());
      await page.send("Page.bringToFront");
      await page.signIn("anna");
      await page.wait(ROWS);
      const queries = [];
      page.paused = ({ requestId }) => queries.push(requestId);
      await page.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/query", requestStage: "Response" }] });
      await step(page);
      for (let i = 0; i < 400 && !queries.length; i++) await sleep(25);
      assert.equal(queries.length, 1, "the next requests wait for the first one");
      await leave(page);
      const before = asked(page);
      await page.send("Fetch.continueRequest", { requestId: queries[0] }).catch(() => {});
      await sleep(500);
      assert.equal(queries.length, 1);
      assert.equal(asked(page), before);
      assert.deepEqual(page.console, []);
      await page.close();
    }
  }
});

test("WEB-07, WEB-21, WEB-23: an answer after the end of its session goes nowhere", async () => {
  // The server works on one file for each person, so the preview and the export have own rounds.
  for (const kind of ["import", "export", "query"]) {
    for (const isHere of [true, false]) {
      const [first, second] = await twoTabs("anna");
      // The answer waits on its way to the page.
      let waiting = null;
      first.paused = (answer) => (waiting = answer);
      await first.send("Fetch.enable", { patterns: [{ urlPattern: `*/api/${kind}`, requestStage: "Response" }] });
      await first.run(async (kind) => {
        const { call } = await import("/session.js");
        const job = JSON.stringify({ act: "look", name: "a", extension: "csv", recipe: null });
        const body = {
          import: new Blob([job, "\n", "name\nsecret preview\n"]),
          export: { query: "customers", kind: "csv", name: "x" },
          query: { query: "customers | take 3" },
        }[kind];
        window.came = "nothing";
        call(`/api/${kind}`, body, undefined, kind === "export" ? "blob" : "json")
          .then(() => (window.came = "an answer"), (error) => (window.came = error.message));
      }, kind);
      for (let i = 0; i < 400 && !waiting; i++) await sleep(25);
      assert.equal(waiting?.responseStatusCode, 200, kind);

      await (isHere ? first : second).click("#sign-out");
      await first.wait("#name");
      await first.send("Fetch.continueRequest", { requestId: waiting.requestId }).catch(() => {});
      await sleep(300);
      assert.equal(await first.run(() => window.came), "This session is over.", kind);
      await isEmpty(first, isHere ? /^$/ : /signed out in another tab/);
      await Promise.all([first.close(), second.close()]);
    }
  }
});
