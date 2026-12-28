// The users of a database on the start page of `honk web-view`, in Chrome.

import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { after, afterEach, before, test } from "node:test";
import { pathToFileURL } from "node:url";

import { chrome, end, shop, webView } from "./chrome.mjs";
import { until } from "./parts/covers.mjs";

let data;
let browser;
const programs = [];

before(async () => {
  data = await shop();
  await data.server.stop();
  data.run(["demo", "office.honk"]);
  data.run(["demo", "third.honk"]);
  data.run(["memory", "create", "office.honk"]);
  data.run(["user", "add", "office.honk", "chief", "--role", "admin"]);
  browser = await chrome();
});
after(end);
afterEach(async () => {
  for (const program of programs.splice(0)) await program.stop();
});

/** Opens the users of the second database. */
async function open(...files) {
  const program = await webView(data.dir, ...files);
  programs.push(program);
  const page = await browser.open("about:blank", await browser.newContext());
  await page.goto(pathToFileURL(program.found.start).href);
  await page.wait(".home-list");
  await page.click(".home-list li:nth-child(2) button.link");
  await page.wait("#add");
  return page;
}

const names = (page) => page.run(() => [...document.querySelectorAll(".user-list b")].map((one) => one.textContent));
const list = (file = "office.honk") => data.run(["user", "list", file]).toString();
const heading = (page) => page.text("h1");
/** Selects a value, as a person does it. */
const choose = (page, id, value) => page.run((id, value) => {
  const list = document.getElementById(id);
  list.value = value;
  if (list.value !== value) throw new Error(`${id} has no ${value}`);
  list.dispatchEvent(new Event("change", { bubbles: true }));
}, id, value);
const fill = (page, id, text) => page.run((id, text) => (document.getElementById(id).value = text), id, text);
const press = (page, name, text) => page.run((name, text) => {
  const entry = [...document.querySelectorAll(".user-list details")].find((one) => one.querySelector("b").textContent === name);
  entry.open = true;
  [...entry.querySelectorAll("button")].find((one) => one.textContent === text).click();
}, name, text);

/** Sends the form and waits for the list. */
async function save(page) {
  await page.click("form .main");
  await page.wait("#add");
}

test("a person makes an app that reads some collections, changes it and removes it", async () => {
  const page = await open("shop.honk", "office.honk");
  assert.equal(await heading(page), "Users of office");
  assert.deepEqual(await names(page), ["chief"]);

  await page.click("#add");
  await fill(page, "name", "report");
  await choose(page, "role", "some collections");
  // Without a collection, nothing goes out.
  await page.click("form .main");
  await until(async () => /at least one collection/.test(await page.text("#error")), "the error");
  await choose(page, "right-customers", "read");
  await choose(page, "right-orders", "write");
  await choose(page, "right-memories", "read");
  await page.click("form .main");
  await page.wait("#secret");
  const token = await page.text("#secret");
  assert.match(token, /^hnk_[0-9a-f]+$/);
  await page.click("#done");
  await page.wait("#add");
  assert.deepEqual(await names(page), ["chief", "report"]);
  assert.match(list(), /report {2}report_access/);
  assert.match(await page.text(".user-list"), /read customers, memories; write orders/);

  await press(page, "report", "Change");
  await choose(page, "role", "write");
  await choose(page, "knowledge", "use");
  await choose(page, "days", "");
  await save(page);
  assert.match(list(), /report {2}write {2}no end.*can use notes/);

  await press(page, "report", "New token");
  await page.click("form .main");
  await page.wait("#secret");
  assert.notEqual(await page.text("#secret"), token);
  await page.click("#done");
  await page.wait("#add");

  await press(page, "report", "Remove");
  await save(page);
  assert.deepEqual(await names(page), ["chief"]);
  // The name is not free by mistake.
  await page.click("#add");
  await fill(page, "name", "report");
  await page.click("form .main");
  await until(async () => /removed had this name/.test(await page.text("#error")), "the question");
  await page.click("#again");
  await page.click("form .main");
  await page.wait("#secret");
  assert.equal(list("shop.honk").includes("report"), false);
});

test("a person gets a one-time password, and an admin is only for the command", async () => {
  const page = await open("shop.honk", "third.honk");
  await page.click("#add");
  await fill(page, "name", "ben");
  await choose(page, "kind", "person");
  await page.click("form .main");
  await page.wait("#secret");
  assert.match(await page.text("h1"), /One-time password/);
  assert.match(list("third.honk"), /ben {2}read {2}person {2}no end/);

  data.run(["user", "add", "third.honk", "chief", "--role", "admin"]);
  const tries = await page.run(async () => {
    const { call } = await import("/session.js");
    const orders = [
      { op: "add", name: "x", role: "admin", days: 1 },
      { op: "change", name: "ben", role: "Admin" },
      { op: "change", name: "ben", role: "admin" },
      { op: "remove", name: "chief" },
      { op: "token", name: "CHIEF" },
      { op: "add", name: "x", role: "nothing", days: 1 },
    ];
    const sent = [];
    for (const order of orders) sent.push(await call("/api/change-user", { database: 1, order }).then(() => "done", (error) => error.message));
    return sent;
  });
  assert.ok(tries.every((text) => /Only the command honk user|no such role/.test(text)), tries.join("\n"));
  assert.match(list("third.honk"), /chief {2}admin/);
});

test("a change of one thing does not give back another right", async () => {
  data.run(["user", "add", "office.honk", "app", "--role", "write", "--knowledge", "use"]);
  data.run(["role", "office.honk", "app_access", "read orders"]);
  data.run(["user", "add", "office.honk", "old", "--role", "app_access"]);
  const page = await open("shop.honk", "office.honk");

  // Somebody takes the rights away while the form is open.
  await press(page, "app", "Change");
  data.run(["user", "change", "office.honk", "app", "--role", "read", "--knowledge", "none"]);
  await choose(page, "days", "30");
  await save(page);
  assert.match(list(), /app {2}read {2}/);
  assert.doesNotMatch(list(), /app {2}.*can use notes/);

  // A user whose role is missing has no access, and keeps none.
  const users = `${data.dir}/office.honk.users`;
  writeFileSync(users, readFileSync(users, "utf8").replace('"app_access"', '"app_access_2"'));
  await page.click("#back");
  await page.wait(".home-list");
  await page.click(".home-list li:nth-child(2) button.link");
  await page.wait("#add");
  await press(page, "old", "Change");
  assert.match(await page.run(() => document.querySelector("#role option:checked").textContent), /^As now/);
  await choose(page, "days", "30");
  await save(page);
  assert.match(list(), /old {2}app_access_2 {2}/);

  // A new role takes neither the name of a role nor the one that a user still has.
  await press(page, "app", "Change");
  await choose(page, "role", "some collections");
  await choose(page, "right-orders", "read");
  await save(page);
  assert.match(list(), /app {2}app_access_3 {2}/);
});

test("the page of a database leads to its users, and cannot change them", async () => {
  const page = await open("shop.honk", "office.honk");
  await page.click("#back");
  await page.wait(".home-list");
  await page.click(".home-list li:nth-child(1) button");
  await page.wait("#users");
  const status = await page.run(async () => (await fetch("/api/change-user", { method: "POST", headers: { "content-type": "application/json" }, body: "{}" })).status);
  assert.ok(status >= 400, String(status));
  await page.click("#users");
  await until(async () => (await heading(page).catch(() => "")) === "Users of shop", "the users");
  // No name of a user or of the database can add an element.
  assert.equal(await page.run(() => document.querySelectorAll(".user-list script, .user-list img").length), 0);
});
