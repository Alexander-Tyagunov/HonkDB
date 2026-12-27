// Tests of the window for a new collection, in Chrome and with the real programs. See security.mjs.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";

import { chrome, end, shop, web } from "./chrome.mjs";

let app;
let browser;

before(async () => {
  const data = await shop();
  [app, browser] = await Promise.all([web(data), chrome()]);
});
after(end);

async function signIn(name) {
  const page = await browser.open(app.found, await browser.newContext());
  await page.send("Page.bringToFront");
  await page.signIn(name);
  await page.wait('[aria-label="Records of customers"] .grid-row:not(.waiting)');
  return page;
}

/** Fills one line of the form, and adds it first when it is not there. */
const fill = (page, at, name, type, detail = "", rules = []) => page.run((at, name, type, detail, rules) => {
  const lines = document.querySelectorAll(".fields > li");
  if (!lines[at]) [...document.querySelectorAll("dialog button")].find((one) => one.textContent === "Add a field").click();
  const line = document.querySelectorAll(".fields > li")[at];
  line.querySelector("input").value = name;
  const select = line.querySelector("select");
  select.value = type;
  select.dispatchEvent(new Event("change"));
  if (detail) line.querySelector(".detail input").value = detail;
  for (const rule of rules) line.querySelectorAll("[type=checkbox]")[rule].click();
}, at, name, type, detail, rules);

const exists = (page, name) => page.run((name) => Boolean(document.querySelector(`[data-collection="${name}"]`)), name);

test("a new collection is there only after the person saw it and said yes", async () => {
  const page = await signIn("anna");
  await page.click("#new-collection");
  await page.wait("#collection-name");
  await page.type("#collection-name", "repairs");
  await fill(page, 0, "number", "auto");
  await fill(page, 1, "customer", "link customers", "", [0]);
  await fill(page, 2, "status", "choice", "open, done", [2]);
  await fill(page, 3, "2 bad", "money");

  await page.click("#collection-check");
  await page.wait("dialog .problem:not([hidden])");
  assert.match(await page.text("dialog .problem"), /not a valid name/);

  await fill(page, 3, "price", "money");
  await page.click("#collection-check");
  await page.wait("#collection-save");
  const shown = await page.run(() => [...document.querySelectorAll(".wide dd")].map((one) => one.textContent));
  assert.deepEqual(shown, ["Automatic number (INV-{year}-{0000})", "Link to customers, Required", "Choice (open, done), Index", "Money (EUR)"]);
  const known = () => page.run(async () => {
    const { call } = await import("/session.js");
    const { collections } = await call("/api/schema");
    return collections.find(({ name }) => name === "repairs")?.fields.map(({ name, type }) => `${name}: ${type}`) ?? null;
  });
  assert.equal(await known(), null);

  await page.click("#collection-save");
  await page.wait('[aria-label="Records of repairs"]');
  assert.ok(await exists(page, "repairs"));
  assert.deepEqual(await known(), ["number: string", "customer: link customers", "status: choice", "price: money EUR"]);
  assert.deepEqual(page.console, []);
});

test("each field of the form has its button on the same line", async () => {
  const page = await signIn("anna");
  await page.send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
  await page.click("#new-collection");
  await page.wait("#collection-name");
  await fill(page, 1, "customer", "link customers");
  const middles = await page.run(() => [...document.querySelectorAll(".fields > li")].map((line) =>
    [...line.querySelectorAll(":scope > input, :scope > select, :scope > button")].map((part) => {
      const { top, height } = part.getBoundingClientRect();
      return Math.round(top + height / 2);
    })));
  assert.equal(middles.length, 2);
  for (const [first, ...others] of middles) assert.ok(others.every((one) => Math.abs(one - first) <= 1), String(middles));
});

test("WEB-17: a database without collections offers a new one only to a person who can make it", async () => {
  for (const [name, expected] of [["anna", ["Import a file", "New collection"]], ["bo", []], ["cleo", []]]) {
    const page = await browser.open(app.found, await browser.newContext());
    await page.send("Page.bringToFront");
    await page.wait("#name");
    // The real answer about the person, without the collections.
    await page.run(() => {
      const real = window.fetch;
      window.fetch = async (path, options) => {
        const answer = await real(path, options);
        if (path !== "/api/schema") return answer;
        return new Response(JSON.stringify({ ...await answer.json(), collections: [] }), { status: answer.status });
      };
    });
    await page.signIn(name);
    await page.wait(".empty p");
    const offered = await page.run(() => [...document.querySelectorAll(".empty button")].map(({ textContent }) => textContent));
    assert.deepEqual(offered, expected);
    if (name !== "anna") continue;
    await page.run(() => document.querySelector(".empty button:last-child").click());
    await page.wait("#collection-name");
  }
});

test("WEB-17: a person who can only read gets no button and no collection", async () => {
  const page = await signIn("bo");
  const isHidden = (one) => one.run(() => ["New collection", "Import a file"].map((text) =>
    [...document.querySelectorAll(".side button")].find(({ textContent, title }) => [textContent, title].includes(text)).hidden));
  assert.deepEqual(await isHidden(page), [true, true]);
  assert.deepEqual(await isHidden(await signIn("anna")), [false, false]);
  const status = await page.run(async () => {
    const { call } = await import("/session.js");
    const changes = [{ op: "create_collection", collection: "stolen", fields: [] }];
    return call("/api/write", { changes }).then(() => "saved", (error) => error.status);
  });
  assert.equal(status, 403);
});

test("WEB-17: a role of the database gets no window for the structure, also not by a direct request", async () => {
  const page = await signIn("cleo");
  // The person can change records, so this is not only the case of a reader.
  await page.wait("#add");
  const found = await page.run(() => ({ make: document.querySelector("#new-collection").hidden, fields: document.querySelectorAll("#fields").length }));
  assert.deepEqual(found, { make: true, fields: 0 });
  const answers = await page.run(async () => {
    const { call } = await import("/session.js");
    const list = [
      { op: "create_collection", collection: "stolen", fields: [{ name: "a", type: "string" }] },
      { op: "set_choices", collection: "customers", field: "name", choices: ["one"] },
      { op: "set_currency", collection: "orders", field: "total", currency: "EUR" },
    ];
    const answers = [];
    for (const change of list) {
      for (const dry_run of [true, false]) {
        answers.push(await call("/api/write", { changes: [change], dry_run }).then(() => "saved", (error) => error.status));
      }
    }
    return answers;
  });
  assert.deepEqual(answers, Array(6).fill(403));
});

test("WEB-15: a name with script text stays a text", async () => {
  const page = await signIn("anna");
  await page.click("#new-collection");
  await page.wait("#collection-name");
  await page.type("#collection-name", "<img src=x onerror=alert(1)>");
  await page.click("#collection-check");
  await page.wait("dialog .problem:not([hidden])");
  assert.match(await page.text("dialog .problem"), /<img src=x/);
  assert.equal(await page.run(() => document.querySelectorAll("dialog img").length), 0);
});
