// Tests of the linked records, the suggestions and the window for one field. See security.mjs.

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

const ask = (page, query) => page.run(async (query) => {
  const { call } = await import("/session.js");
  return (await call("/api/query", { query })).rows;
}, query);

const write = (page, changes) => page.run(async (changes) => {
  const { call } = await import("/session.js");
  return call("/api/write", { changes }).then(() => "saved", (error) => error.status);
}, changes);

test("a record shows how many records link to it, and opens them", async () => {
  const page = await signIn("anna");
  const [[count]] = await ask(page, "orders | where customer = 1 | agg count()");
  await page.run(async () => {
    [...document.querySelectorAll(".grid-row")].find((row) => row.textContent.startsWith("1")).click();
  });
  await page.wait(".linked button");
  assert.equal(await page.text(".linked button"), `orders: ${count}`);
  await page.click(".linked button");
  await page.wait('[aria-label="Records of orders"]');
  assert.equal(await page.run(() => document.querySelector("#filter").value), "customer = 1");
  await page.wait("#count");
  await expect(page, () => document.querySelector("#count").textContent !== "", true);
  assert.match(await page.text("#count"), new RegExp(`^${count} record`));
});

test("the editor suggests the words that fit, and the keyboard takes one", async () => {
  const page = await signIn("anna");
  const words = (text) => page.run(async (text) => {
    const { suggest } = await import("/suggest.js");
    const { call } = await import("/session.js");
    return suggest(text, (await call("/api/schema")).collections);
  }, text);
  assert.deepEqual(await words("cust"), ["customers"]);
  assert.deepEqual(await words("orders | wh"), ["where"]);
  assert.deepEqual(await words("orders | where customer.na"), ["customer.name"]);
  assert.deepEqual(await words('orders | where status = "wh'), []);
  assert.deepEqual(await words("nothing | where a"), []);

  await page.run(() => [...document.querySelectorAll("button")].find((one) => one.textContent === "Ask a query").click());
  await page.wait("#query");
  await page.type("#query", "cust");
  await page.wait("#suggestions:not([hidden]) li");
  const key = (name) => page.run((name) => {
    document.querySelector("#query").dispatchEvent(new KeyboardEvent("keydown", { key: name, bubbles: true, cancelable: true }));
  }, name);
  await key("ArrowDown");
  assert.equal(await page.run(() => document.querySelector("#query").getAttribute("aria-activedescendant")), "suggestion-0");
  await key("Enter");
  assert.equal(await page.run(() => document.querySelector("#query").value), "customers");
  assert.equal(await page.run(() => document.querySelector("#suggestions").hidden), true);
});

test("the result of a query keeps its rows in a low window", async () => {
  const page = await signIn("anna");
  await page.run(() => [...document.querySelectorAll("button")].find((one) => one.textContent === "Ask a query").click());
  await page.wait("#query");
  await page.type("#query", "orders | take 20");
  await page.click(".records .main");
  await page.wait('[aria-label="Result of the query"] .grid-row:not(.waiting)');
  for (const [width, height] of [[1280, 437], [900, 437], [1280, 300], [1280, 800]]) {
    await page.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
    const found = await page.run(() => {
      const [screen, grid] = [".records", ".records > .grid"].map((name) => document.querySelector(name));
      screen.scrollTop = screen.scrollHeight;
      const [area, box] = [screen, grid].map((part) => part.getBoundingClientRect());
      // The head has 38 pixels, and a row has 34.
      return { hasRows: box.height >= 38 + 3 * 34, isInside: box.bottom <= area.bottom + 1,
        isWide: screen.scrollWidth > screen.clientWidth };
    });
    assert.deepEqual(found, { hasRows: true, isInside: true, isWide: false }, `${width} ${height}`);
  }
});

test("a removed choice needs a new one, and nothing changes before the yes", async () => {
  const page = await signIn("anna");
  const made = await write(page, [
    { op: "create_collection", collection: "bills", fields: [{ name: "status", type: "choice [draft, sent, paid]" }, { name: "total", type: "decimal" }] },
    { op: "insert", collection: "bills", record: { status: "draft", total: "10.50" } },
    { op: "insert", collection: "bills", record: { status: "paid", total: "7" } },
  ]);
  assert.equal(made, "saved");
  await page.goto(app.found);
  await page.wait('[data-collection="bills"]');
  await page.click('[data-collection="bills"]');
  await page.wait('[aria-label="Records of bills"] .grid-row:not(.waiting)');

  await page.click("#fields");
  await page.wait("#field-text");
  await page.run(() => {
    const input = document.querySelector("#field-text");
    input.value = "open\nsent\npaid";
    input.dispatchEvent(new Event("input"));
  });
  // The form stays until the person says what the drafts get.
  await page.click("#field-check");
  assert.equal(await page.run(() => document.querySelector("#field-save")), null);
  await page.run(() => (document.querySelector('[aria-label="Records with draft get"]').value = "= open"));
  await page.click("#field-check");
  await page.wait("#field-save");
  assert.match(await page.text("dialog"), /1 record with "draft" gets "open"/);
  assert.deepEqual(await ask(page, "bills | sort id | select status"), [["draft"], ["paid"]]);
  await page.click("#field-save");
  await expect(page, () => document.querySelector("dialog") === null, true);
  assert.deepEqual(await ask(page, "bills | sort id | select status"), [["open"], ["paid"]]);

  await page.wait('[aria-label="Records of bills"] .grid-row:not(.waiting)');
  await page.click("#fields");
  await page.wait("#field-text");
  await page.run(() => {
    const field = document.querySelector("#field");
    field.value = "total";
    field.dispatchEvent(new Event("change"));
    document.querySelector("#field-text").value = "eur";
  });
  await page.click("#field-check");
  await page.wait("#field-save");
  await page.click("#field-save");
  await expect(page, () => document.querySelector("dialog") === null, true);
  const type = await page.run(async () => {
    const { call } = await import("/session.js");
    return (await call("/api/schema")).collections.find(({ name }) => name === "bills").fields[1].type;
  });
  assert.equal(type, "money EUR");
});

test("a change of the choices never replaces a newer one of another person", async () => {
  const page = await signIn("anna");
  const list = (choices) => ({ op: "set_choices", collection: "seats", field: "kind", choices });
  assert.equal(await write(page, [{ op: "create_collection", collection: "seats", fields: [{ name: "kind", type: "choice [a, b]" }] }]), "saved");
  await page.goto(app.found);
  await page.wait('[data-collection="seats"]');
  await page.click('[data-collection="seats"]');
  await page.wait('[aria-label="Records of seats"]');
  await page.click("#fields");
  await page.wait("#field-text");
  const type = (text) => page.run((text) => {
    const input = document.querySelector("#field-text");
    input.value = text;
    input.dispatchEvent(new Event("input"));
  }, text);
  await type("a\nb\nmine");
  await page.click("#field-check");
  await page.wait("#field-save");
  // The other person saves between the check and the save.
  assert.equal(await write(page, [list(["a", "b", "theirs"])]), "saved");
  await page.click("#field-save");
  await page.wait("dialog .problem:not([hidden])");
  assert.match(await page.text("dialog .problem"), /changed in the meantime\. Nothing was saved/);
  const choices = await page.run(async () => {
    const { call } = await import("/session.js");
    return (await call("/api/schema")).collections.find(({ name }) => name === "seats").fields[0].choices;
  });
  assert.deepEqual(choices, ["a", "b", "theirs"]);
});

test("a very long name in an error leaves the reason readable", async () => {
  const page = await signIn("anna");
  const show = (message, hint) => page.run(async (message, hint) => {
    const { makeProblem, showError } = await import("/ui.js");
    const place = makeProblem();
    showError(place, { message, hint });
    return [...place.children].map((one) => one.textContent);
  }, message, hint);
  const usual = "there is no field 'naem' in customers";
  assert.deepEqual(await show(usual, "did you mean 'name'?"), [usual, "did you mean 'name'?"]);
  // Each emoji has two parts in JavaScript, and a cut between them makes a broken character.
  const [message, hint] = await show(`there is no field '${"🦞".repeat(5000)}' in customers`, "x".repeat(5000));
  assert.match(message, /^there is no field '🦞{39}…🦞{9}' in customers$/u);
  assert.equal(hint.length, 51);
  const [spaces] = await show(`the tab '${"a b ".repeat(5000)}' is there twice`);
  assert.equal(spaces.length, 601);
  assert.match(spaces, /^the tab 'a b .*…[ab ]*' is there twice$/);
});

test("WEB-17: a person who can only read cannot change a field", async () => {
  const page = await signIn("bo");
  assert.equal(await page.run(() => document.querySelector("#fields")), null);
  const change = { op: "set_choices", collection: "customers", field: "country", choices: ["DE"] };
  assert.equal(await write(page, [change]), 403);
});
