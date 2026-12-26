// Tests of the window for new fields, in Chrome and with the real programs. See security.mjs.
//
// Some answers are hard to get from the real server, for example a role that comes at the wrong moment.
// `pretend` gives them in its place.

import assert from "node:assert/strict";
import fs from "node:fs";
import https from "node:https";
import path from "node:path";
import { after, afterEach, before, test } from "node:test";

import { chrome, end, shop, sleep, web } from "./chrome.mjs";
import { answer, until } from "./parts/covers.mjs";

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
  for (const page of pages) await page.close();
  pages.clear();
});

const ROW = '[aria-label="Records of customers"] .grid-row:not(.waiting)';

async function open() {
  const page = await browser.open(app.found, await browser.newContext());
  pages.add(page);
  await page.send("Page.bringToFront");
  return page;
}

async function signIn(name) {
  const page = await open();
  await page.signIn(name);
  await page.wait(ROW);
  return page;
}

const send = (page, changes, dry_run = false) => page.run(async (changes, dry_run) => {
  const { call } = await import("/session.js");
  return call("/api/write", { changes, dry_run }).then(() => "saved", ({ status, code }) => `${status} ${code ?? ""}`.trim());
}, changes, dry_run);

const rows = (page, query) => page.run(async (query) => {
  const { call } = await import("/session.js");
  return (await call("/api/query", { query })).rows;
}, query);

const fieldsOf = (page, name) => page.run(async (name) => {
  const { call } = await import("/session.js");
  return (await call("/api/schema")).collections.find((one) => one.name === name).fields;
}, name);
const names = async (page, name) => (await fieldsOf(page, name)).map((field) => field.name);

/** Makes a collection of its own with two records, and shows it. No role can use it. */
async function own(page, collection) {
  await send(page, [{ op: "create_collection", collection, fields: [{ name: "name", type: "string" }] },
    { op: "insert", collection, record: { name: "one" } }, { op: "insert", collection, record: { name: "two" } }]);
  await page.reload();
  await page.wait(`[data-collection="${collection}"]`);
  await page.click(`[data-collection="${collection}"]`);
  await page.wait(`[aria-label="Records of ${collection}"] .grid-row:not(.waiting)`);
}

async function openWindow(page) {
  await page.click("#add-field");
  await page.wait("#new-fields-check");
}

/** Fills one line of the form, and adds it first when it is not there. */
const fill = (page, at, { name, type = "string", rules = [], start = "", value = "" }) => page.run((at, name, type, rules, start, value) => {
  const line = () => document.querySelectorAll("dialog .fields > li")[at];
  if (!line()) [...document.querySelectorAll("dialog button")].find((one) => one.textContent === "Add another field").click();
  line().querySelector("input").value = name;
  const select = line().querySelector("select");
  select.value = type;
  select.dispatchEvent(new Event("change"));
  for (const rule of rules) line().querySelectorAll("[type=checkbox]")[rule].click();
  const [first, second] = [...line().querySelectorAll(".detail input")].slice(-2);
  first.value = start;
  second.value = value;
}, at, name, type, rules, start, value);

const next = async (page) => {
  await page.click("#new-fields-check");
  await page.wait("#new-fields-save");
};
const problem = async (page) => {
  await page.wait("dialog .problem:not([hidden])");
  return page.text("dialog .problem");
};
const summary = (page) => page.run(() => document.querySelector("dialog > div").innerText);
const isOff = (page) => page.run(() => document.querySelector("#new-fields-save").disabled);
const isClosed = (page) => until(() => page.run(() => !document.querySelector("dialog")), "the end of the window");

const NO_ROLES = { visible_to_roles: false, writable_by_roles: false };
const dry = (parts, more = {}) => ({ committed: false, dry_run: true, added_fields: [{ collection: "customers", field: "country", filled: 0, ...NO_ROLES, ...parts }],
  types: {}, records: [], more: 0, ...more });
const refusal = (code, message, hint) => ({ error: { code, message, hint } });

/**
 * Answers each request for new fields. `answers` are pairs of a status and a body, in their order. A
 * status 0 stands for a lost connection. The last one stays. Returns what the page sent.
 */
async function pretend(page, ...answers) {
  const sent = [];
  page.paused = ({ requestId, request }) => {
    const { changes, dry_run = false } = JSON.parse(request.postData);
    if (changes[0].op !== "add_fields") return page.send("Fetch.continueRequest", { requestId });
    const [responseCode, body] = answers[Math.min(sent.length, answers.length - 1)];
    sent.push({ dry_run, change: changes[0] });
    if (!responseCode) return page.send("Fetch.failRequest", { requestId, errorReason: "ConnectionReset" });
    return page.send("Fetch.fulfillRequest", { requestId, responseCode, body: Buffer.from(JSON.stringify(body)).toString("base64") });
  };
  await page.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/write" }] });
  return sent;
}

test("new fields are there only after the person saw them and said yes", async () => {
  const page = await signIn("anna");
  await own(page, "plants");
  await openWindow(page);
  await fill(page, 0, { name: "country", rules: [0], start: "DE", value: "FR" });
  await fill(page, 1, { name: "note" });
  await next(page);
  const text = await summary(page);
  assert.match(text, /Adds 2 fields to plants/);
  assert.match(text, /2 records get the value FR\./);
  assert.match(text, /The existing records get no value\./);
  assert.match(text, /No role of the database can read or write this collection\./);
  assert.match(text, /Nothing is saved yet\./);
  assert.equal(await page.run(() => document.querySelector("#new-fields-roles")), null);
  assert.deepEqual(await names(page, "plants"), ["name"]);

  await page.click("#new-fields-save");
  await isClosed(page);
  assert.deepEqual(await names(page, "plants"), ["name", "country", "note"]);
  assert.deepEqual(await rows(page, "plants | sort id | select name, country, note"), [["one", "FR", null], ["two", "FR", null]]);
  // The list of the page has the new columns without a reload.
  await until(() => page.run(() => document.querySelector(".grid").textContent.includes("country")), "the new column");
  assert.deepEqual(page.console, []);
});

test("WEB-17: a role can use a new field only after the person agreed", async () => {
  const page = await signIn("anna");
  const change = (name) => ({ op: "add_fields", collection: "customers", fields: [{ name, type: "string" }] });
  // The web server does not agree in the place of the person.
  assert.equal(await send(page, [change("secret")], true), "saved");
  assert.equal(await send(page, [change("secret")]), "409 roles_can_use");
  assert.ok(!(await names(page, "customers")).includes("secret"));

  await openWindow(page);
  await fill(page, 0, { name: "region" });
  await next(page);
  const text = await summary(page);
  assert.match(text, /At least one role of the database can read it\./);
  assert.match(text, /At least one role of the database can write it\./);
  assert.ok(!text.includes("sales"), "only the owner sees the name of a role");
  assert.deepEqual([await isOff(page), await page.run(() => document.querySelector("#new-fields-roles").checked)], [true, false]);
  await page.click("#new-fields-roles");
  assert.equal(await isOff(page), false);
  await page.click("#new-fields-roles");
  assert.equal(await isOff(page), true);
  await page.click("#new-fields-roles");
  await page.click("#new-fields-save");
  await isClosed(page);
  assert.ok((await names(page, "customers")).includes("region"));
});

test("WEB-17: a person who can only read and a role get no button, also not by a direct request", async () => {
  for (const name of ["bo", "cleo"]) {
    const page = await signIn(name);
    assert.equal(await page.run(() => document.querySelectorAll("#add-field").length), 0);
    const change = { op: "add_fields", collection: "customers", roles_can_use: true, fields: [{ name: "stolen", type: "string" }] };
    for (const isDry of [true, false]) assert.match(await send(page, [change], isDry), /^403/);
  }
});

test("the button is there only when the database server can add fields", async () => {
  for (const [status, text, count] of [[404, "{}", 0], [200, "{}", 0], [200, '{"schema_changes":["other"]}', 0], [200, '{"schema_changes":["add_fields"]}', 1]]) {
    const page = await open();
    await answer(page, "/api/schema-changes", status, text);
    await page.signIn("anna");
    await page.wait("#rules");
    assert.equal(await page.run(() => document.querySelectorAll("#add-field").length), count, `${status} ${text}`);
  }
});

test("a second link to the same collection comes with a warning", async () => {
  const page = await signIn("anna");
  await page.click('[data-collection="orders"]');
  await page.wait('[aria-label="Records of orders"] .grid-row:not(.waiting)');
  await openWindow(page);
  await fill(page, 0, { name: "billed_to", type: "link customers" });
  await next(page);
  assert.match(await summary(page), /Queries with has\(orders\) stop working\. Write has\(orders\.customer\) in them\./);
});

test("the server's refusals come in plain sentences", async () => {
  const page = await signIn("anna");
  await own(page, "tools");
  const cases = [
    [{ name: "country", rules: [0] }, /^country is required, but the existing records of tools would have no value\..*Write a value/],
    [{ name: "code", rules: [0, 1] }, /^code is required.*Take away Required and add the field/],
    [{ name: "code", rules: [1], value: "a" }, /^code is unique, so the existing records cannot all get the same value\./],
    [{ name: "size", type: "int", value: "big" }, /^The value for the existing records of size does not fit: /],
    [{ name: "day", type: "date", value: "= today()" }, /^The value for the existing records of day cannot be a calculation\./],
    [{ name: "2 bad" }, /not a valid name/],
    [{ name: "name" }, /name/],
    [{ name: "data", type: "json", start: "12345678901234567" }, /cannot send exactly/],
  ];
  for (const [field, expected] of cases) {
    await openWindow(page);
    await fill(page, 0, field);
    await page.click("#new-fields-check");
    assert.match(await problem(page), expected);
    await page.run(() => document.querySelector("dialog footer button").click());
    await isClosed(page);
  }
  assert.deepEqual(await names(page, "tools"), ["name"]);
});

test("errors that need a large collection or a saved rule say what the person can do", async () => {
  const page = await signIn("anna");
  for (const [status, body, expected] of [
    [422, refusal("write_too_large", "the write is too large"), /too much for one save\..*without this value and without Required/],
    [400, refusal("invalid_input", "a saved rule does not work with the new fields"), /A saved rule of the database does not work with the new field\..*owner/],
    [400, refusal("invalid_input", "a saved rule adds records to customers without 'country', which is required"), /without the new field, which is required\..*Give the field a default/],
    [422, refusal("required", "'country' is required, and customers has 120 records"), /^country is required, but the existing records of customers would have no value\./],
  ]) {
    await pretend(page, [status, body]);
    await openWindow(page);
    await fill(page, 0, { name: "country", rules: [0], value: "DE" });
    await page.click("#new-fields-check");
    assert.match(await problem(page), expected);
    await page.run(() => document.querySelector("dialog footer button").click());
    await isClosed(page);
  }
});

test("an owner sees the names of the roles, and a required field without a default has a warning", async () => {
  const page = await signIn("anna");
  await pretend(page, [200, dry({ filled: 1, visible_to_roles: ["sales", "support"], writable_by_roles: [] },
    { second_links: [{ collection: "orders", field: "billed_to", target: "customers", use: "has(orders.customer)" }] })]);
  await openWindow(page);
  await fill(page, 0, { name: "country", rules: [0], value: "DE" });
  await next(page);
  const text = await summary(page);
  assert.match(text, /1 record gets the value DE\./);
  assert.match(text, /These roles can read it: sales, support\./);
  assert.match(text, /No role of the database can write it\./);
  assert.match(text, /Programs that add records to customers without country are going to fail\./);
  assert.match(text, /Write has\(orders\.customer\) in them\./);
  assert.equal(await isOff(page), true);
});

test("a change after the dry run comes back to the person, and a yes does not count again", async () => {
  const page = await signIn("anna");
  const [before, later] = [dry({ filled: 2, visible_to_roles: true }), dry({ filled: 3, visible_to_roles: true, writable_by_roles: true })];
  const sent = await pretend(page, [200, before], [200, later], [200, later], [200, { committed: true, inserted_ids: [] }]);
  await openWindow(page);
  await fill(page, 0, { name: "country", value: "DE" });
  await next(page);
  assert.match(await summary(page), /2 records get/);
  await page.click("#new-fields-roles");
  await page.click("#new-fields-save");
  assert.match(await problem(page), /changed in the meantime\. Nothing was saved\./);
  assert.match(await summary(page), /3 records get/);
  assert.deepEqual([await isOff(page), await page.run(() => document.querySelector("#new-fields-roles").checked)], [true, false]);
  assert.deepEqual(sent.map(({ dry_run }) => dry_run), [true, true]);

  await page.click("#new-fields-roles");
  await page.click("#new-fields-save");
  await isClosed(page);
  assert.deepEqual(sent.map(({ dry_run, change }) => [dry_run, change.roles_can_use]), [[true, undefined], [true, undefined], [true, undefined], [false, true]]);
});

test("a role that comes just before the save needs a new yes", async () => {
  const page = await signIn("anna");
  const conflict = [409, refusal("roles_can_use", "a role can use the new fields")];
  const sent = await pretend(page, [200, dry()], [200, dry()], conflict, [200, dry({ visible_to_roles: true })]);
  await openWindow(page);
  await fill(page, 0, { name: "country" });
  await next(page);
  assert.equal(await isOff(page), false);
  await page.click("#new-fields-save");
  assert.match(await problem(page), /changed in the meantime\. Nothing was saved\./);
  assert.equal(await isOff(page), true);
  await sleep(300);
  assert.deepEqual(sent.map(({ dry_run }) => dry_run), [true, true, false, true]);
  assert.ok(sent.every(({ change }) => !("roles_can_use" in change)), "the page agreed in the place of the person");
});

test("a save without an answer is perhaps saved, and does not go out again", async () => {
  const page = await signIn("anna");
  const sent = await pretend(page, [200, dry()], [200, dry()], [0]);
  await openWindow(page);
  await fill(page, 0, { name: "country" });
  await next(page);
  await page.click("#new-fields-save");
  assert.match(await problem(page), /the change can be saved/);
  assert.equal(await isOff(page), true);
  const open = await page.run(async () => [...(await import("/ui.js")).unsaved]);
  assert.deepEqual(open, ["The new field country in customers (its save had no answer yet, so it can be saved)"]);
  assert.equal(sent.length, 3);
});

/** Another program changes the structure over the API. The web app itself cannot rename. */
function program() {
  const token = data.run(["token", "add", "shop.lobster", "program", "--role", "write"]).toString().match(/lob_\S+/)[0];
  const ca = fs.readFileSync(path.join(data.dir, "server-cert"));
  // The certificate itself is the only one that counts here, and not its name.
  const options = { method: "POST", ca, checkServerIdentity: () => undefined,
    headers: { authorization: `Bearer ${token}`, "content-type": "application/json" } };
  return (change) => new Promise((done, fail) => {
    const request = https.request(`https://${data.address}/v1/write`, options, (answer) => {
      let text = "";
      answer.on("data", (part) => (text += part));
      answer.on("end", () => (answer.statusCode === 200 ? done() : fail(new Error(text))));
    });
    request.on("error", fail);
    request.end(JSON.stringify({ changes: [change] }));
  });
}

test("a rename by another program: no old name comes back, and no field goes to the wrong place", async () => {
  const change = program();
  const page = await signIn("anna");
  await own(page, "parts");
  await change({ op: "rename_field", collection: "parts", field: "name", to: "label" });
  await page.reload();
  await page.wait('[data-collection="parts"]');
  await page.click('[data-collection="parts"]');
  await page.wait('[aria-label="Records of parts"] .grid-row:not(.waiting)');
  await openWindow(page);
  await fill(page, 0, { name: "name" });
  await page.click("#new-fields-check");
  assert.match(await problem(page), /^Another field had the name name before, and programs can still use it\..*Choose another name\./);
  await fill(page, 0, { name: "size" });
  await next(page);
  // The name goes to another collection now, between the summary and the save.
  await change({ op: "rename_collection", collection: "parts", to: "pieces" });
  await page.click("#new-fields-save");
  assert.match(await problem(page), /^The collection parts is not there any more\. It can have another name now\. Nothing was saved\./);
  assert.deepEqual(await names(page, "pieces"), ["label"]);
});

test("a name that now belongs to another collection gets no field", async () => {
  const page = await signIn("anna");
  const sent = await pretend(page, [200, dry()]);
  await openWindow(page);
  await fill(page, 0, { name: "country" });
  await next(page);
  await page.run(() => {
    const real = window.fetch;
    window.fetch = async (path, options) => {
      const answer = await real(path, options);
      if (path !== "/api/schema") return answer;
      const schema = await answer.json();
      const [customers, orders] = ["customers", "orders"].map((name) => schema.collections.find((one) => one.name === name));
      [customers.name, orders.name] = ["orders", "customers"];
      return new Response(JSON.stringify(schema), { status: answer.status, headers: answer.headers });
    };
  });
  await page.click("#new-fields-save");
  assert.match(await problem(page), /^The fields of customers changed in the meantime\. Nothing was saved\./);
  assert.equal(sent.length, 1);
});

test("closing the window ends its work", async () => {
  const page = await signIn("anna");
  const held = [];
  const sent = await pretend(page, [200, dry()]);
  const reply = page.paused;
  await openWindow(page);
  await fill(page, 0, { name: "country" });
  await next(page);
  page.paused = (request) => held.push(request);
  await page.click("#new-fields-save");
  await until(() => held.length === 1, "the second dry run");
  // As with Escape: nothing is on its way that could be saved.
  assert.ok(await page.run(() => document.querySelector("dialog").dispatchEvent(new Event("cancel", { cancelable: true }))));
  await page.run(() => document.querySelector("dialog").close());
  page.paused = reply;
  await Promise.resolve(reply(held[0])).catch(() => {});
  await sleep(300);
  assert.ok(sent.every(({ dry_run }) => dry_run), "a closed window saved something");
  assert.deepEqual(await page.run(async () => [...(await import("/ui.js")).unsaved]), []);
});

test("the browser keeps no text of the window", async () => {
  const page = await signIn("anna");
  await openWindow(page);
  const kept = await page.run(() => [...document.querySelectorAll("dialog input[type=text]")].filter((one) => one.autocomplete !== "off").length);
  assert.equal(kept, 0);
});

test("an open form keeps its texts and gets the new fields", async () => {
  const page = await signIn("anna");
  await own(page, "seeds");
  const other = await signIn("anna");
  await other.click('[data-collection="seeds"]');
  await other.wait('[aria-label="Records of seeds"] .grid-row:not(.waiting)');
  for (const one of [page, other]) {
    await one.click("#add");
    await one.wait("#field-name");
    await one.type("#field-name", "typed before");
  }
  await openWindow(page);
  await fill(page, 0, { name: "country", rules: [0], value: "DE" });
  await next(page);
  await page.click("#new-fields-save");
  await isClosed(page);
  await page.wait("#field-country");
  assert.equal(await page.run(() => document.querySelector("#field-name").value), "typed before");

  // The other page still has the old structure.
  assert.equal(await other.run(() => document.querySelector("#field-country")), null);
  await other.click("#save");
  await other.wait("#field-country");
  assert.match(await other.text("form.edit > .problem"), /This form has them now: country\./);
  assert.equal(await other.run(() => document.querySelector("#field-name").value), "typed before");
  await other.type("#field-country", "FR");
  await other.click("#save");
  await until(() => other.run(() => !document.querySelector("form.edit")), "the saved record");
  assert.deepEqual(await rows(other, 'seeds | where country = "FR" | select name'), [["typed before"]]);
});

test("a page with the old structure gets a new required field with the refusal of the server", async () => {
  const page = await signIn("anna");
  await page.click("#add");
  await page.wait("#field-name");
  await page.type("#field-name", "typed before");
  // The server has the field from now on, and this page does not know it.
  await page.run(() => {
    const real = window.fetch;
    window.fetch = async (path, options) => {
      if (path === "/api/write") {
        const error = { code: "required", message: "'planet' is required" };
        return new Response(JSON.stringify({ error }), { status: 422 });
      }
      const answer = await real(path, options);
      if (path !== "/api/schema") return answer;
      const schema = await answer.json();
      schema.collections.find(({ name }) => name === "customers").fields.push({ name: "planet", type: "string", required: true, unique: false, indexed: false });
      return new Response(JSON.stringify(schema), { status: 200 });
    };
  });
  await page.click("#save");
  await page.wait("#field-planet");
  assert.match(await page.text("form.edit > .problem"), /'planet' is required.*This form has them now: planet\./);
  const state = await page.run(() => ({ text: document.querySelector("#field-name").value, isOff: document.querySelector("#save").disabled,
    last: [...document.querySelectorAll("form.edit .field")].at(-1).querySelector("label").textContent }));
  assert.deepEqual(state, { text: "typed before", isOff: false, last: "planet" });
});
