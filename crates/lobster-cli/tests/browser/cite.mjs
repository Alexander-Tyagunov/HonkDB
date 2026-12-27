// Citations of records in Chrome, with the real programs: what a person sees after a click or a paste, and
// what an account without a right learns. See security.mjs.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import path from "node:path";
import { after, afterEach, before, test } from "node:test";

import { chrome, end, newDir, shop, sleep, web } from "./chrome.mjs";
import { CLOCKS, edit, hasEdit, move, until } from "./parts/covers.mjs";

const LOBSTER = path.resolve(import.meta.dirname, "../../../../target", process.env.BUILD ?? "debug", "lobster");
const FIRST = ".workspace .grid-row:not(.waiting)";
const WRONG = "This is no citation of a record that you can see in this database.";
const MISSING = "This record does not exist, or your role does not show it.";

let app;
let browser;
const pages = new Set();

before(async () => {
  const data = await shop([["dan", "few", "read orders where id < 100; read customers"]]);
  [app, browser] = await Promise.all([web(data), chrome()]);
});
after(end);
afterEach(async () => {
  for (const page of pages) await page.close();
  pages.clear();
});

async function open(address = app.found) {
  const page = await browser.open(address, await browser.newContext());
  pages.add(page);
  await page.send("Page.bringToFront");
  return page;
}

async function signIn(name) {
  const page = await open();
  await page.signIn(name);
  await page.wait(FIRST);
  // The bodies of the requests show each query.
  await page.run(() => {
    const real = window.fetch;
    window.asked = [];
    window.fetch = (path, options) => {
      window.asked.push([path, typeof options?.body === "string" ? options.body : ""]);
      return real(path, options);
    };
  });
  return page;
}

const go = (page, hash) => page.run((hash) => void (location.hash = hash), hash);
const ask = (page, path, body) => page.run(async (path, body) => (await import("/session.js")).call(path, body), path, body);
const asked = (page) => page.run(() => window.asked.splice(0));
const now = () => new Date().toISOString();
const link = (id, { collection = "orders", fields = "&fields=customer,total", at = now(), more = "" } = {}) => (
  `#record/${collection}/${id}?at=${at}${fields}${more}`);

/** Opens a citation, and waits for its end. */
async function follow(page, hash) {
  await page.run(() => document.querySelector(".panel")?.replaceChildren());
  await go(page, hash);
  await until(async () => (await page.run(() => location.hash)) === "", "the address without the citation");
  await until(() => page.run(() => document.querySelector(".panel:not([hidden]) h2")
    && !/^Comparing/.test(document.querySelector(".cited p:last-child")?.textContent ?? "")), "the record");
  return page.run(() => ({
    title: document.querySelector(".panel h2").textContent,
    text: document.querySelector(".panel > :nth-child(2)").textContent,
    answer: document.querySelector(".cited p:last-child")?.textContent,
    marked: [...document.querySelectorAll(".is-cited")].map((one) => one.textContent),
  }));
}

/** The last change of the database. */
const change = async (page) => (await ask(page, "/api/history", { limit: 1 })).changes[0]?.change ?? 0;

test("a click opens the record, and says if the cited fields changed", async () => {
  const page = await signIn("anna");
  await page.send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
  const at = now();
  const first = await follow(page, link(17, { at }));
  assert.equal(first.title, "orders 17");
  assert.match(first.text, /^These fields were cited: customer, total\. The answer is from /);
  assert.deepEqual([first.answer, first.marked], ["They have the same values now.", ["customer", "total"]]);

  const write = (record) => ask(page, "/api/write", { changes: [{ op: "update", collection: "orders", id: 17, record }] });
  await sleep(5);
  await write({ note: "new" });
  assert.equal((await follow(page, link(17, { at }))).answer, "They have the same values now.", "another field changed");
  const before = await change(page);
  await write({ total: "1.23" });
  const { answer, text } = await follow(page, link(17, { at }));
  assert.equal(answer, "They changed since then.");
  assert.ok(!text.includes("1.23"), "the answer has no value");
  if (process.env.SHOTS) await page.screenshot(path.join(process.env.SHOTS, "cited.png"));
  assert.equal((await follow(page, link(17, { at, more: `&change=${before}` }))).answer, "They changed since then.");
  assert.equal((await follow(page, link(17, { more: `&change=${before + 1}` }))).answer, "They have the same values now.");
  assert.equal((await follow(page, link(17, { at, fields: "" }))).answer, "They changed since then.");
  // The page shows the time, so a number that says something else gives no answer, and neither does a time to come.
  const mixed = [{ at, more: `&change=${before + 1}` }, { at: "1999-01-01T00:00:00.000Z", more: `&change=${before + 1}` },
    { more: `&change=${before}` }, { at: "2099-01-01T00:00:00.000Z" }, { at: "2099-01-01T00:00:00.000Z", more: `&change=${before + 1}` }];
  for (const wrong of [...mixed, { at: "2020-01-31T00:00:00.000Z" }, { more: "&change=999999" }, { fields: "&fields=total,nothing" }]) {
    assert.equal((await follow(page, link(17, wrong))).answer, "The history does not say if they changed since then.", JSON.stringify(wrong));
  }
  assert.deepEqual(page.console, []);
});

test("an account that cannot read the history learns nothing about earlier values", async () => {
  const anna = await signIn("anna");
  const at = now();
  await sleep(5);
  await ask(anna, "/api/write", { changes: [{ op: "update", collection: "orders", id: 18, record: { total: "2.34" } }] });
  for (const name of ["bo", "cleo", "dan"]) {
    const page = await signIn(name);
    const [changed, same] = [await follow(page, link(18, { at })), await follow(page, link(19, { at }))];
    assert.equal(changed.answer, "This account cannot see if they changed since then.", name);
    assert.equal(same.answer, changed.answer, name);
    const bodies = (await asked(page)).map(([, body]) => body);
    assert.ok(bodies.some((body) => body.includes("where id = $id")), "the test sees the queries");
    assert.ok(!bodies.some((body) => body.includes(" as of ")), name);
  }
});

test("a hidden record and a missing one are the same, and so are hidden and unknown names", async () => {
  const dan = await signIn("dan");
  const seen = [];
  await follow(dan, link(5));
  await sleep(300);
  for (const id of ["500", "900000"]) {
    await asked(dan);
    const { text, answer } = await follow(dan, link(id));
    await sleep(300);
    const requests = JSON.stringify(await asked(dan)).replaceAll(id, "ID");
    seen.push({ text, answer, requests });
  }
  assert.equal(seen[0].text, MISSING);
  assert.deepEqual(seen[0], seen[1]);

  const texts = [];
  for (const collection of ["items", "nothing", "constructor", "%3Cimg%20src=x%3E"]) {
    await go(dan, link(1, { collection }));
    await dan.wait(".no-citation");
    texts.push([await dan.text(".no-citation"), JSON.stringify(await asked(dan).then((all) => all.filter(([, body]) => /items|nothing/.test(body))))]);
    await dan.run(() => document.querySelector(".no-citation").remove());
  }
  assert.deepEqual(new Set(texts.map(String)).size, 1);
  assert.equal(texts[0][0], WRONG);
});

test("a text that is no citation opens nothing, and no part of it goes into a query or on the page", async () => {
  const page = await signIn("anna");
  const at = now();
  const wrong = [
    "#record/", "#record/orders", "#record/orders/17", "#record/orders/17?fields=total", "#record/orders/017?at=" + at,
    "#record/orders/-1?at=" + at, "#record/orders/9223372036854775807?at=" + at, "#record/orders/1e3?at=" + at,
    "#record/orders/17?at=2026-02-31T00:00:00.000Z", "#record/orders/17?at=EVIL", `#record/orders/17?at=${at}&at=${at}`,
    `#record/orders/17?at=${at}&change=1%20|%20EVIL`, `#record/orders/17?at=${at}&EVIL=1`, `#record/%E0%A4%A/17?at=${at}`,
    `#record/orders/17?at=${at}&fields=${"EVIL,".repeat(200)}`,
  ];
  for (const hash of wrong) {
    await go(page, hash);
    await page.wait(".no-citation");
    assert.equal(await page.text(".no-citation"), WRONG, hash);
    assert.equal(await page.run(() => location.hash), "", hash);
    await page.run(() => document.querySelector(".no-citation").remove());
  }
  const { text } = await follow(page, link(17, { fields: "&fields=total,EVIL%22%20%7C,%3Cb%3EEVIL" }));
  assert.match(text, /^These fields were cited: total\./);
  assert.ok(!JSON.stringify(await asked(page)).includes("EVIL"));
  assert.equal(await page.run(() => /EVIL/.test(document.body.innerHTML)), false);
});

test("a citation waits for the sign-in, only once, only 10 minutes, and not after a sign-out", async () => {
  const start = async (hash) => {
    const page = await open("about:blank");
    await page.send("Page.addScriptToEvaluateOnNewDocument", { source: CLOCKS });
    await page.goto(app.found + hash);
    await page.wait("#name");
    assert.equal(await page.run(() => location.hash), "");
    // The page without a session says nothing about it.
    assert.doesNotMatch(await page.text("body main"), /orders|17|citation/);
    return page;
  };
  const isOpen = (page) => page.run(() => document.querySelector(".panel:not([hidden]) h2")?.textContent);
  const page = await start(link(17));
  await page.signIn("bo");
  await until(async () => (await isOpen(page)) === "orders 17", "the record after the sign-in");
  assert.equal(await page.run(async () => [localStorage.length, sessionStorage.length].join()), "0,0");
  await page.click("#sign-out");
  await page.wait("#name");
  await page.signIn("anna");
  await page.wait(FIRST);
  assert.equal(await page.text("#title"), "customers", "it works one time");

  const late = await start(link(17));
  await move(late, { steady: 11 * 60_000, day: 11 * 60_000 });
  await late.signIn("bo");
  await late.wait(FIRST);
  assert.equal(await late.text("#title"), "customers");

  // Another tab of the same browser signs in and out.
  const context = await browser.newContext();
  const [one, two] = [await browser.open(app.found, context), await browser.open(app.found + link(17), context)];
  pages.add(one).add(two);
  await one.signIn("anna");
  await one.wait(FIRST);
  await one.click("#sign-out");
  await one.wait("#name");
  await two.signIn("bo");
  await two.wait(FIRST);
  assert.equal(await two.text("#title"), "customers");
});

test("a citation does not take an edit away", async () => {
  const page = await signIn("anna");
  await edit(page);
  await go(page, link(17));
  await page.wait("#leave[open]");
  await page.run(() => [...document.querySelectorAll("#leave button")].find((one) => one.textContent === "Stay here").click());
  await hasEdit(page);
});

test("a person pastes what the tool of an agent gave", async () => {
  const dir = newDir();
  const run = (args, input = "") => execFileSync(LOBSTER, args, { cwd: dir, env: {}, input, encoding: "utf8", stdio: ["pipe", "pipe", "ignore"] });
  run(["demo", "a.lobster"]);
  const query = "orders | where id = 17 | select id, total";
  const total = "orders | where note = $s | agg n = count()";
  const line = (id, method, params) => `${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`;
  const out = run(["mcp", "a.lobster", "--web-address", "https://localhost:7700"], [
    line(1, "initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "test", version: "1" } }),
    `${JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" })}\n`,
    line(2, "tools/call", { name: "query", arguments: { query, cite: true } }),
    line(3, "tools/call", { name: "query", arguments: { query: total, params: { s: "a```\u200b\nb" }, cite: true } }),
  ].join(""));
  const answers = new Map(out.trim().split("\n").map((text) => JSON.parse(text)).map(({ id, result }) => [id, result]));
  const cite = (id) => JSON.parse(answers.get(id).content[0].text).cite;

  const page = await signIn("anna");
  // In the help.
  await page.click("#help");
  await page.wait(".help-text .here");
  await page.type("#help-search", `Order 17 is about 5 euros ${cite(2)[0]}`);
  await page.click("#open-cited");
  await until(async () => (await page.text(".panel h2")) === "orders 17", "the record");
  await until(async () => /same values/.test(await page.text(".cited")), "the answer");
  // In the window that goes to a collection.
  await page.run(() => [...document.querySelectorAll(".side button")].find((one) => one.textContent.startsWith("Go to")).click());
  await page.type("dialog.find input", cite(2)[0].replace("/17?", "/16?"));
  await page.click("#found-0");
  await until(async () => (await page.text(".panel h2")) === "orders 16", "the other record");

  // The citation of a total goes into the editor, and does not run.
  await page.run(() => [...document.querySelectorAll(".side button")].find((one) => one.textContent === "Ask a query").click());
  await page.wait("#query");
  await asked(page);
  const paste = (text) => page.run((text) => {
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", text);
    document.querySelector("#query").dispatchEvent(new ClipboardEvent("paste", { clipboardData, cancelable: true, bubbles: true }));
  }, text);
  await paste(cite(3));
  assert.equal(await page.run(() => document.querySelector("#query").value), total);
  const values = () => page.run(() => JSON.parse(document.querySelector("#query-values").value || null));
  assert.deepEqual(await values(), { s: "a```\u200b\nb" });
  assert.ok(await page.run(() => document.querySelector("#query-more").open), "the person sees the values");
  assert.match(await page.text("#hidden-signs"), /signs that nobody can see.*a```\\u\{200b\}/);
  await paste(cite(3).replace(total, "orders | where note = \"\u202eab\" | take 1").replace(/\nwith the params[^]*$/, ""));
  assert.match(await page.text("#hidden-signs"), /signs that nobody can see.*\\u\{202e\}ab/);
  assert.equal(await values(), null, "the values of the earlier citation are gone");
  await sleep(300);
  assert.deepEqual((await asked(page)).filter(([path]) => path === "/api/query" ), []);
  // A long text that looks like a citation does not stop the tab.
  const start = performance.now();
  await paste(`Query of x:\n\`\`\`lobsterquery\n${"\n```".repeat(250_000)}x`);
  assert.ok(performance.now() - start < 3000, "the tab answers");
  assert.match(await page.run(() => document.querySelector("#query").value), /take 1$/);
});
