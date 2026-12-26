// Tests of the window for another name, in Chrome and with the real programs. See security.mjs.

import assert from "node:assert/strict";
import { after, afterEach, before, test } from "node:test";

import { chrome, end, shop, web } from "./chrome.mjs";
import { answer, until } from "./parts/covers.mjs";

let app;
let browser;
const pages = new Set();

before(async () => {
  [app, browser] = await Promise.all([web(await shop()), chrome()]);
});
after(end);
afterEach(async () => {
  for (const page of pages) await page.close();
  pages.clear();
});

async function open() {
  const page = await browser.open(app.found, await browser.newContext());
  pages.add(page);
  await page.send("Page.bringToFront");
  return page;
}

const listOf = (name) => `[aria-label="Records of ${name}"] .grid-row:not(.waiting)`;

async function signIn(name) {
  const page = await open();
  await page.signIn(name);
  await page.wait(listOf("customers"));
  return page;
}

const send = (page, changes, dry_run = false) => page.run(async (changes, dry_run) => {
  const { call } = await import("/session.js");
  return call("/api/write", { changes, dry_run }).then(() => "saved", ({ status, code }) => `${status} ${code ?? ""}`.trim());
}, changes, dry_run);

const schemaOf = (page) => page.run(async () => {
  const { call } = await import("/session.js");
  const { collections } = await call("/api/schema");
  return Object.fromEntries(collections.map(({ name, fields, computed }) => [name, [...fields, ...computed].map((one) => one.name)]));
});

/** Makes a collection with one record, and shows it. No role can use it. */
async function own(page, collection, more = []) {
  assert.equal(await send(page, [{ op: "create_collection", collection, fields: [{ name: "name", type: "string" }, { name: "size", type: "int" }] },
    { op: "insert", collection, record: { name: "one", size: 3 } }, ...more]), "saved");
  await page.reload();
  await page.wait(`[data-collection="${collection}"]`);
  await page.click(`[data-collection="${collection}"]`);
  await page.wait(listOf(collection));
}

async function ask(page, what, to) {
  await page.click("#rename");
  await page.wait("#rename-to");
  await page.run((what) => (document.querySelector("#rename-what").value = what), what);
  await page.type("#rename-to", to);
  await page.click("#rename-check");
}

const summary = async (page) => {
  await page.wait("#rename-save");
  return page.run(() => document.querySelector("dialog > div").innerText);
};
const problem = async (page) => {
  await page.wait("dialog .problem:not([hidden])");
  return page.text("dialog .problem");
};
const isClosed = (page) => until(() => page.run(() => !document.querySelector("dialog")), "the end of the window");
const cancel = async (page) => {
  await page.run(() => document.querySelector("dialog").close());
  await isClosed(page);
};

test("a field gets another name after the person saw what it changes", async () => {
  const page = await signIn("anna");
  await own(page, "plants", [{ op: "set_checks", collection: "plants", checks: [{ condition: "size > 0", message: "too small" }] },
    { op: "set_computed", collection: "plants", computed: [{ name: "twice", expression: "size * 2" }] }]);
  await page.run((row) => document.querySelector(row).click(), listOf("plants"));
  await page.type("#filter", "size > 1");
  await page.click(".filter button[type=submit], .filter button.quiet");
  await ask(page, "size", "height");
  const text = await summary(page);
  assert.match(text, /The field size of plants gets the name height\./);
  assert.match(text, /2 saved rules get the new name\./);
  assert.match(text, /Programs, import recipes, published frames and saved queries keep the old name/);
  assert.match(text, /This is the first old name in the file\./);
  assert.match(text, /Nothing is saved yet\./);
  assert.deepEqual((await schemaOf(page)).plants, ["name", "size", "twice"]);

  await page.click("#rename-save");
  await isClosed(page);
  assert.deepEqual((await schemaOf(page)).plants, ["name", "height", "twice"]);
  // The list has the new column, and no filter with the old name.
  await until(() => page.run(() => document.querySelector(".grid")?.textContent.includes("height")), "the new column");
  assert.equal(await page.run(() => document.querySelector("#filter").value), "");

  // Its computed field too. This is not the first old name any more.
  await ask(page, "twice", "double");
  assert.doesNotMatch(await summary(page), /first old name/);
  await page.click("#rename-save");
  await isClosed(page);
  assert.deepEqual((await schemaOf(page)).plants, ["name", "height", "double"]);
  assert.deepEqual(page.console, []);
});

test("a collection gets another name, and the open record stays open", async () => {
  const page = await signIn("anna");
  await own(page, "makers", [{ op: "create_collection", collection: "tools", fields: [{ name: "maker", type: "link makers" }] }]);
  await page.run((row) => document.querySelector(row).dispatchEvent(new MouseEvent("click", { bubbles: true })), listOf("makers"));
  await page.wait(".panel dl");
  await ask(page, "", "companies");
  const text = await summary(page);
  assert.match(text, /The collection makers gets the name companies\./);
  assert.match(text, /1 link field gets the new name\./);
  await page.click("#rename-save");
  await isClosed(page);
  await page.wait(listOf("companies"));
  await page.wait(".panel dl");
  assert.equal(await page.text("#title"), "companies");
  assert.match(await page.text(".panel h2"), /^companies 1$/);
  assert.equal(await page.run(() => document.querySelector(".side [aria-current]").dataset.collection), "companies");
  assert.equal(await page.run(() => document.querySelectorAll('[data-collection="makers"]').length), 0);
  assert.deepEqual(page.console, []);
});

test("the server's refusals come in plain sentences", async () => {
  const page = await signIn("anna");
  await own(page, "parts");
  assert.equal(await send(page, [{ op: "rename_field", collection: "parts", field: "size", to: "length" }]), "saved");
  await page.reload();
  await page.wait('[data-collection="parts"]');
  await page.click('[data-collection="parts"]');
  await page.wait(listOf("parts"));
  for (const [what, to, expected] of [
    ["name", "size", /^The name size was used before, and programs can still use it\..*Choose another name\./],
    ["name", "name", /^name has this name already\./],
    ["", "parts", /^parts has this name already\./],
    ["name", "length", /length/],
    ["", "customers", /customers/],
    ["name", "2 bad", /not a valid name/],
  ]) {
    await ask(page, what, to);
    assert.match(await problem(page), expected);
    await cancel(page);
  }
  // It can have its own old name again.
  await ask(page, "length", "size");
  await summary(page);
  await page.click("#rename-save");
  await isClosed(page);
  assert.deepEqual((await schemaOf(page)).parts, ["name", "size"]);
});

test("WEB-17: a name in the rule of a role is for the owner, and the page does not name the role", async () => {
  const page = await signIn("anna");
  await ask(page, "", "clients");
  const text = await problem(page);
  assert.match(text, /^Only the owner can do this rename.*The owner can rename it with the lobster command or in the desktop app\./);
  assert.ok(!text.includes("sales"), text);
  assert.ok("customers" in await schemaOf(page));
});

test("WEB-17: a person who can only read and a role get no button, also not by a direct request", async () => {
  for (const name of ["bo", "cleo"]) {
    const page = await signIn(name);
    assert.equal(await page.run(() => document.querySelectorAll("#rename").length), 0);
    for (const change of [{ op: "rename_field", collection: "customers", field: "name", to: "stolen" }, { op: "rename_collection", collection: "customers", to: "stolen" }]) {
      for (const isDry of [true, false]) assert.match(await send(page, [change], isDry), /^403/);
    }
  }
});

test("the button is there only when the database server can rename both", async () => {
  for (const [names, count] of [[[], 0], [["add_fields"], 0], [["rename_field"], 0], [["rename_field", "rename_collection"], 1]]) {
    const page = await open();
    await answer(page, "/api/schema-changes", 200, JSON.stringify({ schema_changes: names }));
    await page.signIn("anna");
    await page.wait("#rules");
    assert.equal(await page.run(() => document.querySelectorAll("#rename").length), count, names.join());
  }
});

test("a rule that comes after the summary is shown before anything is saved", async () => {
  const page = await signIn("anna");
  await own(page, "seeds");
  await ask(page, "size", "weight");
  assert.doesNotMatch(await summary(page), /saved rule/);
  assert.equal(await send(page, [{ op: "set_checks", collection: "seeds", checks: [{ condition: "size > 0", message: "too small" }] }]), "saved");
  await page.click("#rename-save");
  assert.match(await problem(page), /changed in the meantime\. Nothing was saved\./);
  assert.match(await summary(page), /1 saved rule gets the new name\./);
  assert.deepEqual((await schemaOf(page)).seeds, ["name", "size"]);
  await page.click("#rename-save");
  await isClosed(page);
  assert.deepEqual((await schemaOf(page)).seeds, ["name", "weight"]);
});

test("a name that went to another collection in the meantime renames nothing", async () => {
  const page = await signIn("anna");
  await own(page, "boxes");
  await ask(page, "name", "label");
  await summary(page);
  assert.equal(await send(page, [{ op: "rename_collection", collection: "boxes", to: "crates" }]), "saved");
  await page.click("#rename-save");
  assert.match(await problem(page), /^The collection boxes is not there any more\. It can have another name now\. Nothing was saved\./);
  assert.deepEqual((await schemaOf(page)).crates, ["name", "size"]);
});

test("a text field that exists gets automatic numbers", async () => {
  const page = await signIn("anna");
  await own(page, "bills");
  await page.click("#fields");
  await page.wait("#field-kind");
  await page.run(() => {
    const kind = document.querySelector("#field-kind");
    kind.value = "numbers";
    kind.dispatchEvent(new Event("change"));
    document.querySelector("#field-text").value = "B-{0000}";
  });
  await page.click("#field-check");
  await page.wait("#field-save");
  const text = await page.run(() => document.querySelector("dialog > div").innerText);
  assert.match(text, /Each new record gets the next number in name, in the form B-\{0000\}\./);
  assert.match(text, /Every record that has a text there cannot be deleted, also the records that are there now\./);
  assert.match(text, /This page cannot stop the numbers later\./);
  await page.click("#field-save");
  await isClosed(page);
  assert.equal(await send(page, [{ op: "insert", collection: "bills", record: { size: 1 } }]), "saved");
  const rows = await page.run(async () => {
    const { call } = await import("/session.js");
    return (await call("/api/query", { query: "bills | sort id | select name" })).rows;
  });
  assert.deepEqual(rows, [["one"], ["B-0001"]]);
  assert.match(await send(page, [{ op: "set_numbers", collection: "bills", field: "name" }]), /^403/);
  // A field with numbers can have no list, so the button goes, and a new text field brings it back.
  await until(() => page.run(() => document.querySelector("#fields").hidden), "a page without a field to change");
  assert.equal(await send(page, [{ op: "add_fields", collection: "bills", fields: [{ name: "note", type: "string" }] }]), "saved");
  await ask(page, "size", "total");
  await summary(page);
  await page.click("#rename-save");
  await isClosed(page);
  await until(() => page.run(() => !document.querySelector("#fields").hidden), "the button for the new field");
});
