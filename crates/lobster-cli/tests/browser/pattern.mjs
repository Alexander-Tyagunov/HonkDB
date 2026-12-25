// Tests of the window for a pattern, in Chrome and with the real programs. See security.mjs.
//
// STAND-IN: the database server has no `/v1/pattern` yet, so `standIn` answers `/api/pattern` in the
// page, in the form of the contract. These tests show what the page does with an answer. They show
// nothing about the real patterns. The condition of the stand-in is one that the server knows today.

import assert from "node:assert/strict";
import { after, afterEach, before, test } from "node:test";

import { chrome, end, shop, sleep, web } from "./chrome.mjs";

let app;
let browser;
const pages = new Set();

before(async () => {
  const data = await shop();
  [app, browser] = await Promise.all([web(data), chrome()]);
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
  await page.run(standIn);
  return page;
}

/** Runs in the page. `window.column` is the next answer about a column. */
function standIn() {
  const real = window.fetch;
  window.sent = [];
  window.column = { fits: 5, breaks: 0, empty: 2, examples: [], condition: 'name != "nobody"' };
  const size = (text) => new TextEncoder().encode(text).length;
  window.fetch = async (path, options) => {
    if (path !== "/api/pattern") return real(path, options);
    const { pattern, values = [], column } = JSON.parse(options.body);
    window.sent.push({ pattern, values, column, hasProof: options.headers["X-Lobster-Proof"].length > 20 });
    if (window.isSlow) {
      await new Promise((done, fail) => {
        setTimeout(done, 500);
        options.signal.addEventListener("abort", () => fail(options.signal.reason));
      });
    }
    const open = pattern.indexOf("(");
    if (open >= 0) {
      const start = size(pattern.slice(0, open));
      const error = { code: "invalid_input", message: "This group has no end.", start, end: start + 1 };
      return new Response(JSON.stringify({ error }), { status: 400 });
    }
    // Each character is a part. A value fits when it starts with the pattern and has no more.
    let at = 0;
    const parts = [...pattern].map((one, i) => ({ start: at, end: (at += size(one)), level: i % 2, text: `the character ${one}` }));
    const answers = values.map((value) => {
      if (value === pattern) return { fits: true };
      if (pattern.startsWith(value)) return { fits: false };
      let same = 0;
      while (pattern[same] === value[same]) same++;
      return { fits: false, stops_at: size(value.slice(0, same)) };
    });
    return new Response(JSON.stringify({ parts, values: answers, ...(column && { column: window.column }) }));
  };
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

/** Opens the window from the query screen. */
async function open(page) {
  await page.run(() => [...document.querySelectorAll("button")].find((one) => one.textContent === "Ask a query").click());
  await page.wait("#test-pattern");
  await page.click("#test-pattern");
  await page.wait("#pattern-window[open]");
}

const marks = (page, selector) => page.run((selector) => [...document.querySelectorAll(`${selector} mark`)].map((one) => one.textContent), selector);

const checksOf = (page, name) => page.run(async (name) => {
  const { call } = await import("/session.js");
  return (await call("/api/schema")).collections.find((one) => one.name === name).checks;
}, name);

test("the places in a pattern and in a value are right after accents and emoji", async () => {
  const page = await signIn("anna");
  await open(page);
  await page.type("#pattern-values", "é🦞x\né🦞\né🦞y!");
  await page.type("#pattern", "é🦞x");
  await expect(page, () => document.querySelectorAll("#pattern-tried li").length, 3);
  const pieces = await page.run(() => [...document.querySelectorAll("#pattern-parts code")].map((one) => one.textContent));
  assert.deepEqual(pieces, ["é", "🦞", "x"]);
  assert.deepEqual(await marks(page, "#pattern-tried"), ["y!"]);
  const tried = await page.run(() => [...document.querySelectorAll("#pattern-tried li")].map((one) => one.lastChild.textContent));
  assert.deepEqual(tried, ["fits", "ends too early", "stops at the mark"]);
  await page.run(() => document.querySelectorAll("#pattern-parts li")[1].focus());
  assert.deepEqual(await marks(page, ".pattern"), ["🦞"]);

  await page.type("#pattern", "é(");
  await expect(page, () => document.querySelector("#pattern-window .problem mark")?.textContent, "(");
  assert.equal(await page.run(() => document.querySelectorAll("#pattern-parts li, #pattern-tried li").length), 0);
  assert.deepEqual(page.console, []);
});

test("the page asks after a pause, drops an old answer, and sends nothing after the window closes", async () => {
  const page = await signIn("anna");
  await open(page);
  await page.run(() => {
    window.isSlow = true;
    const input = document.querySelector("#pattern");
    for (const text of ["a", "ab", "abc"]) {
      input.value = text;
      input.dispatchEvent(new Event("input"));
    }
  });
  await expect(page, () => window.sent.length, 1);
  await page.run(() => {
    const input = document.querySelector("#pattern");
    input.value = "xy";
    input.dispatchEvent(new Event("input"));
  });
  await expect(page, () => document.querySelectorAll("#pattern-parts li").length, 2);
  assert.deepEqual(await page.run(() => window.sent.map(({ pattern }) => pattern)), ["abc", "xy"]);
  assert.ok(await page.run(() => window.sent.every(({ hasProof }) => hasProof)));

  await page.run(() => {
    const input = document.querySelector("#pattern");
    input.value = "late";
    input.dispatchEvent(new Event("input"));
    document.querySelector("#pattern-window").close();
  });
  await sleep(500);
  assert.equal(await page.run(() => window.sent.length), 2);
});

test("a rule starts only when all values fit and the person said yes", async () => {
  const page = await signIn("anna");
  await open(page);
  await page.type("#pattern", "abc");
  await page.run(() => {
    window.column = { fits: 1200, breaks: 25, empty: 1, condition: "x",
      examples: [{ id: "7", value: "é?", stops_at: 2 }, { id: "9", value: "long", cut: true, stops_at: 4 }] };
  });
  await page.click("#pattern-test");
  await page.wait("#pattern-result li");
  assert.match(await page.text("#pattern-result"), /1,200 values fit, 25 values do not, 1 record has no value/);
  assert.match(await page.text("#pattern-result"), /Record 7é\?stops at the mark/);
  assert.match(await page.text("#pattern-result"), /first 2 that do not fit/);
  assert.equal((await marks(page, "#pattern-result"))[0], "?");
  assert.equal(await page.run(() => document.querySelector("#pattern-rule")), null);

  await page.run(() => (window.column = { fits: 5, breaks: 0, empty: 2, examples: [], condition: 'name != "nobody"' }));
  await page.click("#pattern-test");
  await page.wait("#pattern-rule");
  assert.match(await page.text("#pattern-result"), /can read the pattern of a rule/);
  // The result is about the old pattern after a change.
  await page.type("#pattern", "abcd");
  assert.equal(await page.run(() => document.querySelector("#pattern-rule")), null);
  await page.click("#pattern-test");
  await page.wait("#pattern-rule");
  await page.click("#pattern-rule");
  await page.wait("#turn-on-check");
  await page.click("#turn-on-check");
  await page.wait("#turn-on-save");
  assert.deepEqual(await checksOf(page, "customers"), []);
  await page.click("#turn-on-save");
  await expect(page, () => document.querySelector("dialog") === null, true);
  assert.deepEqual(await checksOf(page, "customers"), [{ condition: 'name != "nobody"', message: "This is not a valid name" }]);
});

test("a rule that the server refuses in the end is not there, and the page says why", async () => {
  const page = await signIn("anna");
  await open(page);
  await page.run(() => {
    document.querySelector("#pattern-collection").value = "products";
    document.querySelector("#pattern-collection").dispatchEvent(new Event("change"));
    // The stand-in says that all values fit. A wrong record came after the test.
    window.column = { fits: 5, breaks: 0, empty: 0, examples: [], condition: "id < 0" };
  });
  await page.type("#pattern", "abc");
  await page.click("#pattern-test");
  await page.wait("#pattern-rule");
  await page.click("#pattern-rule");
  await page.wait("#turn-on-check");
  await page.click("#turn-on-check");
  await page.wait("dialog:not(#pattern-window) .problem:not([hidden])");
  assert.match(await page.text("dialog:not(#pattern-window) .problem"), /500 records of products break the check/);
  assert.equal(await page.run(() => document.querySelector("#turn-on-save")), null);
  assert.deepEqual(await checksOf(page, "products"), []);
});

test("the rules of a field take a good pattern as a new check", async () => {
  const page = await signIn("anna");
  await page.click("#rules");
  await page.wait('[title="Test a pattern for name"]');
  await page.click('[title="Test a pattern for name"]');
  await page.wait("#pattern-window[open]");
  const chosen = await page.run(() => ["collection", "field"].map((one) => document.querySelector(`#pattern-${one}`).value));
  assert.deepEqual(chosen, ["customers", "name"]);
  await page.run(() => (window.column.condition = 'name != "somebody"'));
  await page.type("#pattern", "abc");
  await page.click("#pattern-test");
  await page.wait("#pattern-rule");
  await page.click("#pattern-rule");
  await expect(page, () => document.querySelector("#pattern-window") === null, true);
  const line = await page.run(() => [...document.querySelectorAll("#checks li:last-child input")].map(({ value }) => value));
  assert.deepEqual(line, ['name != "somebody"', "This is not a valid name"]);
  assert.ok(!(await checksOf(page, "customers")).some(({ condition }) => condition === line[0]));
});

test("WEB-15, WEB-17: a reader and a role can test a pattern, but get no rule, and script text stays a text", async () => {
  const hostile = "<img src=x onerror=window.attacked=1>";
  for (const name of ["bo", "cleo"]) {
    const page = await signIn(name);
    await open(page);
    await page.type("#pattern-values", hostile);
    await page.type("#pattern", hostile);
    await expect(page, () => document.querySelectorAll("#pattern-tried li").length, 1);
    await page.click("#pattern-test");
    await page.wait("#pattern-result p");
    await expect(page, () => /fit/.test(document.querySelector("#pattern-result").textContent), true);
    assert.equal(/Of the records you can see/.test(await page.text("#pattern-result")), name === "cleo");
    assert.equal(await page.run(() => document.querySelector("#pattern-rule")), null);
    assert.equal(await page.run(() => document.querySelectorAll("dialog img").length), 0);
    assert.equal(await page.run(() => window.attacked), undefined);
  }
});
