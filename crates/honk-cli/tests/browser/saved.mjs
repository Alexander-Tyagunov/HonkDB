// The start page of `honk web-view` without a database: a person writes a connection one time, and opens it again after
// a new start. The secrets are in a private file here, because the test has no Secret Service. On a Mac and on Windows
// they would go to the store of the person who runs the test, so it runs only on Linux.

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { after, afterEach, before, test } from "node:test";
import { pathToFileURL } from "node:url";

import { chrome, end, shop, webView } from "./chrome.mjs";
import { until } from "./parts/covers.mjs";

const skip = process.platform !== "linux";
let data;
let browser;
let token;
const programs = [];

before(async () => {
  if (skip) return;
  data = await shop();
  // The program looks only at the first line.
  const keys = path.join(data.dir, ".ssh");
  fs.mkdirSync(keys, { mode: 0o700 });
  fs.writeFileSync(path.join(keys, "work"), "-----BEGIN OPENSSH PRIVATE KEY-----\n", { mode: 0o600 });
  token = data.run(["user", "add", "shop.honk", "web", "--role", "admin"]).toString().match(/hnk_\w+/)[0];
  browser = await chrome();
});
after(end);
afterEach(async () => {
  for (const program of programs.splice(0)) await program.stop();
});

const config = (name) => path.join(data.dir, ".config/HonkDB", name);
const read = (name) => fs.readFileSync(config(name), "utf8");

/** Starts the command, and opens its start page in a new browser. */
async function enter() {
  const program = await webView(data.dir);
  programs.push(program);
  const page = await browser.open("about:blank", await browser.newContext());
  await page.goto(pathToFileURL(program.found.start).href);
  await page.wait("#add");
  return { page, program };
}

const fill = (page, values) => page.run((values) => {
  for (const [id, value] of Object.entries(values)) document.getElementById(id).value = value;
}, values);
const isOpen = (page) => until(async () => /Signed in as web-view/.test((await page.text("#who").catch(() => "")) ?? ""), "the database");
const names = (page) => page.run(() => [...document.querySelectorAll(".saved b")].map((one) => one.textContent));

test("a connection is written one time and opens after a new start", { skip }, async () => {
  const [host, port] = data.address.split(":");
  const first = await enter();
  const { page } = first;
  await page.click("#add");
  await page.wait("#host");
  // The page offers the keys of this computer, and an address that is there already goes to SSH.
  await fill(page, { host: "db.example.com" });
  await page.click("#has-ssh");
  const fields = () => page.run(() => ["host", "ssh-host"].map((id) => document.getElementById(id).value));
  assert.deepEqual(await fields(), ["localhost", "db.example.com"]);
  assert.deepEqual(await page.run(() => [...document.querySelectorAll("#keys option")].map(({ value }) => value)), [path.join(data.dir, ".ssh/work")]);
  await page.click("#has-ssh");
  // An address with a mistake stays in the form.
  await fill(page, { host: `me@${host}`, port, token, "connection-name": "my website" });
  await page.click("#connect");
  await until(async () => /has no user/.test(await page.text("#error").catch(() => "")), "the reason");
  assert.equal(await page.run(() => document.querySelector("#token").value), token);
  await fill(page, { host });
  await page.click("#connect");
  // The server has a certificate of its own, so the person decides one time.
  await page.wait("#trust");
  assert.match(await page.text("#secret"), /^[0-9a-f]{64}$/);
  assert.ok(!fs.existsSync(config("connections.json")), "nothing is saved before the first good answer");
  await page.click("#trust");
  await isOpen(page);
  for (const name of ["databases.json", "connections.json", "labels.json"]) assert.ok(!read(name).includes("hnk_"), name);
  assert.equal(fs.statSync(config("credentials.json")).mode & 0o777, 0o600);
  assert.ok(!page.requests.some((url) => url.includes("hnk_")));
  await first.program.stop();

  const second = await enter();
  assert.deepEqual(await names(second.page), ["my website"]);
  await second.page.click(".saved li button");
  await isOpen(second.page);

  // The page of the database has no way to the list and its secrets.
  const answers = await second.page.run(async (home) => {
    const own = await fetch("/api/saved", { method: "POST", headers: { "content-type": "application/json" }, body: "{}" }).then(({ status }) => status, () => "refused");
    const other = await fetch(`${home}api/saved`, { method: "POST", body: "{}" }).then(({ status }) => status, () => "refused");
    return [own, other];
  }, second.program.found.link);
  assert.deepEqual(answers, [404, "refused"]);
});

test("a person changes and removes a connection", { skip }, async () => {
  const { page } = await enter();
  await page.click(".saved .more button");
  await page.wait("#host");
  // The page gets no secret back.
  assert.ok(!(await page.run(() => document.body.outerHTML)).includes(token));
  assert.equal(await page.run(() => document.querySelector("#token").value), "");
  await fill(page, { "connection-name": "<b>shop" });
  await page.click("#save");
  await until(async () => (await names(page).catch(() => []))[0] === "<b>shop", "the new name");
  // A saved token does not go to another address.
  await page.click(".saved .more button");
  await page.wait("#host");
  await fill(page, { host: "localhost.example" });
  await page.click("#connect");
  await until(async () => /paste the token again/.test(await page.text("#error").catch(() => "")), "the reason");
  await page.click("#cancel");
  await page.wait(".saved");
  await page.click(".saved .more button:last-child");
  await page.click("#forget");
  await until(async () => /no connection yet/.test(await page.text("#app")), "the empty list");
  assert.deepEqual(JSON.parse(read("databases.json")).databases, []);
  assert.ok(!read("credentials.json").includes("cloud") && read("credentials.json").trim() === "{}");
});

test("a person can cancel a connection that does not come", { skip }, async () => {
  const { page, program } = await enter();
  await page.click("#add");
  await page.wait("#host");
  // A tunnel that waits for ever.
  await fill(page, { host: "10.255.255.1", port: "7600", token });
  await page.click("#connect");
  await page.wait("#cancel");
  const children = () => fs.readFileSync(`/proc/${program.child.pid}/task/${program.child.pid}/children`, "utf8").trim();
  await until(() => children() !== "", "the process");
  await page.click("#cancel");
  await page.wait("#host");
  assert.equal(await page.run(() => document.querySelector("#host").value), "10.255.255.1");
  await until(() => children() === "", "the end of the process");
});
