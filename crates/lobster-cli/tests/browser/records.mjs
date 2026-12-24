// Tests of the screens with records, in Chrome and with the real programs. See security.mjs.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";

import { chrome, end, shop, sleep, web } from "./chrome.mjs";

let app;
let browser;

before(async () => {
  const data = await shop();
  [app, browser] = await Promise.all([web(data), chrome()]);
});
after(end);

/** Opens the page as anna, and waits for the records. */
async function open(collection) {
  const page = await browser.open(app.found, await browser.newContext());
  await page.signIn("anna");
  await page.wait(".grid-row:not(.waiting)");
  await show(page, collection);
  return page;
}

async function show(page, collection) {
  await page.click(`[data-collection="${collection}"]`);
  await page.wait(`[aria-label="Records of ${collection}"] .grid-row:not(.waiting)`);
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

const filter = (page, text) => page.run((value) => {
  const input = document.querySelector("#filter");
  input.value = value;
  input.form.requestSubmit();
}, text);

test("WEB-15: values of the database are only text", async () => {
  const page = await open("customers");
  const hostile = `<img src=x onerror="window.attacked=1"><script>window.attacked=1</script>`;
  const id = await page.run(async (name) => {
    const { call } = await import("/session.js");
    const record = { name, email: "javascript:window.attacked=1", country: "DE" };
    const changes = [{ op: "insert", collection: "customers", record }];
    return (await call("/api/write", { changes })).inserted_ids[0];
  }, hostile);
  await filter(page, `id = ${id}`);
  await expect(page, () => document.querySelector("#count").textContent, "1 record");
  await page.run(() => document.querySelector(".grid-row > div").click());
  await page.wait(".panel dl");
  for (const place of [".grid", ".panel"]) assert.ok((await page.text(place)).includes(hostile), place);
  const inside = () => document.querySelectorAll(":is(.grid, .panel) :is(img, script, a, iframe)").length;
  assert.equal(await page.run(inside), 0);

  // The query screen and the errors use the same texts.
  await page.run(() => document.querySelectorAll(".side button")[1].click());
  await page.wait("#query");
  await page.type("#query", `customers | where id = ${id}`);
  await page.click(".records .main");
  await page.wait(".grid-row");
  assert.ok((await page.text(".grid")).includes(hostile));
  await page.type("#query", `customers | where name = <img src=x onerror="window.attacked=1">`);
  await page.click(".records .main");
  await page.wait(".problem:not([hidden])");
  assert.equal(await page.run(inside), 0);
  assert.equal(await page.run(() => window.attacked), undefined);
  // WEB-24: neither the address nor the storage has a value.
  const places = () => [location.href, localStorage.length, sessionStorage.length].join(" ");
  assert.equal(await page.run(places), `${app.found} 0 0`);
  await page.close();
});

test("a large table has few elements and shows the correct rows", async () => {
  const page = await open("orders");
  const total = await page.run(() => Number(document.querySelector(".grid").getAttribute("aria-rowcount")) - 1);
  assert.equal(total, 31_500);
  const rows = () => document.querySelectorAll(".grid-row").length;
  assert.ok((await page.run(rows)) < 100);
  // The ids go from 1 to 31,500 without a gap, so each row must have the id of its place.
  const isCorrect = () => [...document.querySelectorAll(".grid-row")]
    .every((row) => row.firstChild.textContent === String(Number(row.dataset.index) + 1));
  for (const part of [0.5, 0.9, 1, 0.1, 0]) {
    await page.run((at) => {
      const grid = document.querySelector(".grid");
      grid.scrollTop = at * grid.scrollHeight;
    }, part);
    await sleep(50);
    await expect(page, isCorrect, true);
  }
  assert.ok((await page.run(rows)) < 100);
  // The last row is complete on the screen after the key End.
  await page.run(() => {
    const grid = document.querySelector(".grid");
    grid.dispatchEvent(new KeyboardEvent("keydown", { key: "End" }));
  });
  await expect(page, () => {
    const row = document.querySelector('.grid-row[aria-selected="true"]');
    const edge = document.querySelector(".grid").getBoundingClientRect().bottom;
    return row?.firstChild.textContent === "31500" && row.getBoundingClientRect().bottom <= edge + 1;
  }, true);
  await page.close();
});

test("a wrong filter shows its reason and keeps the list", async () => {
  const page = await open("orders");
  await filter(page, "total > 300");
  await expect(page, () => document.querySelector("#count").textContent !== "31,500 records", true);
  const count = await page.text("#count");
  await filter(page, "totl > 3");
  await page.wait(".problem:not([hidden])");
  assert.match(await page.text(".problem"), /totl.*total/);
  assert.equal(await page.text("#count"), count);
  assert.ok(await page.run(() => document.querySelector(".grid-row:not(.waiting)") !== null));
  // The next sort uses the filter of the list, and not the wrong one.
  await page.run(() => document.querySelector(".grid-title").click());
  await expect(page, () => document.querySelector('[aria-sort="ascending"]')?.textContent, "id");
  assert.equal(await page.text("#count"), count);
  await page.close();
});

test("a link opens its record", async () => {
  const page = await open("orders");
  const name = await page.text(".grid-row .link");
  await page.click(".grid-row .link");
  await page.wait(".panel dl");
  assert.equal(await page.text("#title"), "customers");
  assert.ok((await page.text(".panel")).includes(name));
  await page.close();
});

test("a person can take a change back after a preview", async () => {
  const page = await open("orders");
  const status = () => page.run(async () => {
    const { call } = await import("/session.js");
    return (await call("/api/query", { query: "orders | where id = 7 | select status" })).rows[0][0];
  });
  const before = await status();
  const after = before === "paid" ? "open" : "paid";
  await page.run(async (value) => {
    const { call } = await import("/session.js");
    const changes = [{ op: "update", collection: "orders", id: 7, record: { status: value } }];
    await call("/api/write", { reason: "the <b>bank</b> confirmed it", changes });
  }, after);
  await page.click(".side button:nth-of-type(3)");
  await page.wait(".changes li");
  assert.match(await page.text(".changes li"), /Changed 1 record.*Reason: the <b>bank<\/b> confirmed it/s);
  await page.click(".changes li .tools button");
  await page.wait(".changes li .difference");
  assert.equal(await page.text(".changes li .difference dd"), `${before} ${after}`);
  // The first click only asks. Cancel changes nothing.
  await page.click(".changes li .tools button:last-child");
  await page.wait("dialog.ask");
  assert.equal(await page.text("dialog .difference dd"), `${after} ${before}`);
  await page.click("dialog footer button");
  await expect(page, () => document.querySelector("dialog") === null, true);
  assert.equal(await status(), after);
  await page.click(".changes li .tools button:last-child");
  await page.wait("dialog.ask");
  await page.click("dialog footer .main");
  await expect(page, () => /^Took back change/.test(document.querySelector(".changes li")?.textContent), true);
  assert.equal(await status(), before);
  await page.close();
});

test("a person who can only read sees records without the history", async () => {
  const page = await browser.open(app.found, await browser.newContext());
  await page.signIn("bo");
  await page.wait(".grid-row:not(.waiting)");
  await page.run(() => document.querySelector(".grid-row > div").click());
  await page.wait(".panel dl");
  await page.click(".side button:nth-of-type(3)");
  await page.wait(".history .problem:not([hidden])");
  assert.equal(await page.run(() => document.querySelectorAll(".tools button").length), 0);
  await page.close();
});
