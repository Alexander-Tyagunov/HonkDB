// Tests of the window for rules and indexes, in Chrome and with the real programs. See security.mjs.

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

const write = (page, changes, dry_run = false) => page.run(async (changes, dry_run) => {
  const { call } = await import("/session.js");
  return call("/api/write", { changes, dry_run }).then(() => "saved", (error) => error.status);
}, changes, dry_run);

/** The structure of a collection as the server has it now. */
const known = (page, name) => page.run(async (name) => {
  const { call } = await import("/session.js");
  return (await call("/api/schema")).collections.find((one) => one.name === name);
}, name);

const box = (page, field, at) => page.run((field, at) => {
  document.querySelectorAll(`[data-field="${field}"] [type=checkbox]`)[at].click();
}, field, at);

const setDefault = (page, field, text) => page.run((field, text) => {
  document.querySelector(`[aria-label="Default of ${field}"]`).value = text;
}, field, text);

/** Adds a line to one of the lists, with its texts. */
const addLine = (page, id, texts) => page.run((id, texts) => {
  document.querySelector(`#add-${id}`).click();
  const inputs = document.querySelectorAll(`#${id} li:last-child input`);
  texts.forEach((text, i) => (inputs[i].value = text));
}, id, texts);

const problem = async (page) => {
  await page.wait("dialog .problem:not([hidden])");
  return page.text("dialog .problem");
};

/** Makes a collection of its own for a test, and opens its rules. */
async function openRules(page, name, records = []) {
  const fields = [{ name: "code", type: "string" }, { name: "total", type: "decimal" }, { name: "issued", type: "date" }, { name: "due", type: "date" }];
  const inserts = records.map((record) => ({ op: "insert", collection: name, record }));
  assert.equal(await write(page, [{ op: "create_collection", collection: name, fields }, ...inserts]), "saved");
  await page.goto(app.found);
  await page.wait(`[data-collection="${name}"]`);
  await page.click(`[data-collection="${name}"]`);
  await page.wait(`[aria-label="Records of ${name}"]`);
  await page.click("#rules");
  await page.wait("#rules-check");
}

test("rules and indexes are there only after the person saw them and said yes", async () => {
  const page = await signIn("anna");
  await openRules(page, "bills", [{ code: "a", total: "10.50", issued: "2026-01-02" }]);
  const before = await known(page, "bills");

  await page.click("#rules-check");
  assert.match(await problem(page), /There is no change yet/);
  await box(page, "code", 0);
  await box(page, "code", 1);
  await box(page, "issued", 2);
  await setDefault(page, "total", "12345678901234567.89");
  await setDefault(page, "due", "= issued + 14");
  await addLine(page, "checks", ["total >= 0", "The total cannot be negative"]);
  await addLine(page, "together", ["code, issued"]);
  await addLine(page, "computed", ["late", "due < today()"]);
  await page.click("#rules-check");
  await page.wait("#rules-save");
  const shown = await page.run(() => [...document.querySelectorAll("dialog div:not([hidden]) > ul:not(.fields) li")].map((line) => line.textContent));
  assert.deepEqual(shown, [
    "code: required, unique, no default.",
    "total: not required, not unique, default 12345678901234567.89.",
    "issued gets an index.",
    "due: not required, not unique, default = issued + 14.",
    "Computed fields: late = due < today().",
    "Checks: total >= 0.",
    "Unique together: code and issued.",
  ]);
  assert.deepEqual(await known(page, "bills"), before);

  await page.click("#rules-save");
  await expect(page, () => document.querySelector("dialog") === null, true);
  const { fields: [code, total, issued, due], checks, unique_together: together, computed } = await known(page, "bills");
  assert.ok(code.required && code.unique && code.indexed && issued.indexed && !issued.unique);
  // The page never makes a number from an exact number.
  assert.equal(total.default, "12345678901234567.89");
  assert.equal(due.default_expression, "issued + 14");
  assert.deepEqual(checks, [{ condition: "total >= 0", message: "The total cannot be negative" }]);
  assert.deepEqual(together, [["code", "issued"]]);
  assert.deepEqual(computed.map(({ name }) => name), ["late"]);
  assert.equal(await write(page, [{ op: "insert", collection: "bills", record: { code: "b", total: "-1", issued: "2026-01-02" } }]), 422);
  assert.deepEqual(page.console, []);
});

test("records that break a new rule stop it, and Cancel saves nothing", async () => {
  const page = await signIn("anna");
  await openRules(page, "broken", [{ code: "a", total: "1" }, { code: "a", total: "-1" }, { total: "2" }]);
  const before = await known(page, "broken");
  await box(page, "code", 0);
  await page.click("#rules-check");
  assert.match(await problem(page), /code/);
  await box(page, "code", 0);
  await box(page, "code", 1);
  await page.click("#rules-check");
  await expect(page, () => document.querySelector("#rules-check").disabled, false);
  assert.match(await problem(page), /code/);
  assert.equal(await page.run(() => document.querySelector("#rules-save")), null);
  await page.run(() => [...document.querySelectorAll("dialog button")].find((one) => one.textContent === "Cancel").click());
  await expect(page, () => document.querySelector("dialog") === null, true);
  assert.deepEqual(await known(page, "broken"), before);
});

test("a change of one rule keeps the others, and a newer change of another person stays", async () => {
  const page = await signIn("anna");
  await openRules(page, "kept");
  assert.equal(await write(page, [{ op: "set_rules", collection: "kept", field: "code", required: true, unique: false, default: "=1" }]), "saved");
  // The window still shows the state from before this change.
  await box(page, "total", 0);
  await page.click("#rules-check");
  assert.match(await problem(page), /changed in the meantime\. Nothing was saved/);
  await page.run(() => document.querySelector("dialog").close());
  await expect(page, async () => {
    document.querySelector("#rules").click();
    await new Promise((done) => setTimeout(done, 50));
    const isNew = document.querySelector('[data-field="code"] [type=checkbox]')?.checked ?? false;
    if (!isNew) document.querySelector("dialog")?.close();
    return isNew;
  }, true);
  // The old default is a text that starts with =, so the page must not read it as a calculation.
  await box(page, "code", 0);
  await page.click("#rules-check");
  await page.wait("#rules-save");
  await page.click("#rules-save");
  await expect(page, () => document.querySelector("dialog") === null, true);
  const [code] = (await known(page, "kept")).fields;
  assert.deepEqual([code.required, code.default, code.default_expression], [false, "=1", undefined]);
});

test("WEB-15: script text in a rule stays a text", async () => {
  const page = await signIn("anna");
  await openRules(page, "hostile");
  const hostile = "<img src=x onerror=window.attacked=1>";
  await setDefault(page, "code", hostile);
  await addLine(page, "checks", ["total >= 0", hostile]);
  await page.click("#rules-check");
  await page.wait("#rules-save");
  assert.ok((await page.text("dialog")).includes(hostile));
  await page.click("#rules-save");
  await expect(page, () => document.querySelector("dialog") === null, true);
  assert.equal(await page.run(() => document.querySelectorAll("dialog img, .records img").length), 0);
  assert.equal(await page.run(() => window.attacked), undefined);
});

test("WEB-17: only an account that can change the structure gets the window or the change", async () => {
  const changes = [
    { op: "create_index", collection: "customers", field: "name" },
    { op: "set_rules", collection: "customers", field: "name", required: false, unique: false },
    { op: "set_checks", collection: "customers", checks: [] },
    { op: "set_unique_together", collection: "customers", unique_together: [] },
    { op: "set_computed", collection: "customers", computed: [] },
  ];
  for (const name of ["bo", "cleo"]) {
    const page = await signIn(name);
    assert.equal(await page.run(() => document.querySelector("#rules")), null);
    for (const change of changes) {
      for (const isDry of [true, false]) assert.equal(await write(page, [change], isDry), 403, `${name} ${change.op}`);
    }
  }
});
