// The databases of the key ring, at the start page of `honk web-view`: one password opens all of them, and each change
// of a user needs it again.

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { after, afterEach, before, test } from "node:test";
import { pathToFileURL } from "node:url";

import { chrome, end, shop, webView } from "./chrome.mjs";
import { until } from "./parts/covers.mjs";
import { typed } from "./parts/typed.mjs";

const RING = "a password of a key ring 1";
let data;
let server;
let browser;
const programs = [];

before(async () => {
  data = await shop();
  server = `https://${data.address}`;
  const password = data.run(["user", "setup", "shop.honk"]).toString().trim();
  typed(data.dir, ["login", "add", server, "--server-cert", "server-cert", "--name", "ada", "--computer", "laptop"], [RING, RING, password]);
  data.run(["demo", "own.honk"]);
  browser = await chrome();
});
after(end);
afterEach(async () => {
  for (const program of programs.splice(0)) await program.stop();
});

async function open(...dbs) {
  const program = await webView(data.dir, ...dbs);
  programs.push(program);
  const page = await browser.open("about:blank", await browser.newContext());
  await page.goto(pathToFileURL(program.found.start).href);
  return { program, page };
}

const list = () => data.run(["user", "list", "shop.honk"]).toString();
const heading = (page) => page.text("h1").catch(() => "");
const error = (page) => page.text("#error").catch(() => "");
const set = (page, id, value) => page.run((id, value) => {
  const input = document.querySelector(id);
  input.value = value;
  input.dispatchEvent(new Event("change", { bubbles: true }));
}, id, value);
const submit = (page) => page.run(() => document.querySelector("form").requestSubmit());

/** Types the password of the key ring where the page asks for it. */
async function unlock(page, password = RING) {
  await page.wait("form.sign-in #ring");
  await set(page, "#ring", password);
  await submit(page);
}

test("one password opens a server, also for an admin, and the page gets no more than write", async () => {
  const { program, page } = await open(server);
  // The page of the only database wants a session, and the start page asks for the password first.
  await unlock(page, "not the password");
  await until(async () => /key ring is wrong/.test(await error(page)), "the refusal");
  await unlock(page);
  await until(async () => /Signed in as ada/.test((await page.text("#who").catch(() => "")) ?? ""), "the database");
  const answers = await page.run(async () => {
    const { call } = await import("/session.js");
    const ask = (change) => call("/api/write", { changes: [change] }).then(() => "saved", (error) => String(error.status));
    return [
      await ask({ op: "insert", collection: "customers", record: { name: "From the ring" } }),
      await ask({ op: "set_role", name: "x", rule: "read orders", expected: null }),
      await ask({ op: "purge", collection: "customers", ids: [1] }),
    ];
  });
  assert.equal(answers[0], "saved");
  assert.ok(answers.slice(1).every((answer) => /^4/.test(answer)), answers.join());
  // Nobody types it again in the next tab.
  const kept = await page.run(() => JSON.stringify([{ ...localStorage }, { ...sessionStorage }, document.cookie]));
  assert.ok(!kept.includes(RING) && !kept.includes("hnk_"));
  assert.ok(!program.log.includes(RING) && !program.log.includes("hnk_"));
});

test("an admin changes the users of a server, and types the password for each change", async () => {
  const { page } = await open(server, "own.honk");
  await page.wait(".home-list");
  await page.click(".home-list li:nth-child(1) button.link");
  await unlock(page);
  await page.wait("#add");
  assert.match(await heading(page), /^Users of 127\.0\.0\.1/);
  await page.click("#add");
  await page.wait("#name");
  await set(page, "#name", "report");
  await set(page, "#role", "some collections");
  await set(page, "#right-orders", "read");
  await set(page, "#ring", "not the password");
  await submit(page);
  await until(async () => /key ring is wrong/.test(await error(page)), "the refusal");
  assert.ok(!list().includes("report"));
  await set(page, "#ring", RING);
  await submit(page);
  await page.wait("#secret");
  assert.match(await page.text("#secret"), /^hnk_/);
  assert.match(list(), /report {2}report_access/);
  await page.click("#done");
  await page.wait("#add");

  // The request without the password, and a change of an admin.
  const tries = await page.run(async () => {
    const { call } = await import("/session.js");
    const ask = (more) => call("/api/change-user", { database: 0, ...more }).then(() => "saved", ({ message }) => message);
    return [
      await ask({ order: { op: "remove", name: "report" } }),
      await ask({ order: { op: "remove", name: "ada" }, password: "a password of a key ring 1" }),
      await ask({ order: { op: "add", name: "boss", role: "admin", days: 1 }, password: "a password of a key ring 1" }),
    ];
  });
  assert.match(tries[0], /needs the password/);
  assert.ok(tries.slice(1).every((text) => /Only the command honk user/.test(text)), tries.join("\n"));
  assert.match(list(), /report/);

  // The file beside it needs no password.
  await page.click("#back");
  await page.wait(".home-list");
  await page.click(".home-list li:nth-child(2) button.link");
  await page.wait("#add");
  await page.click("#add");
  await page.wait("#name");
  assert.equal(await page.run(() => document.querySelector("#ring")), null);
});

test("a sign-out closes the key ring", async () => {
  const { program, page } = await open(server, "own.honk");
  await page.wait(".home-list");
  await page.click(".home-list li:nth-child(1) button:first-child");
  await unlock(page);
  await until(async () => /Signed in as ada/.test((await page.text("#who").catch(() => "")) ?? ""), "the database");
  const start = program.found.link;
  await page.goto(start);
  await page.wait("#sign-out");
  await page.click("#sign-out");
  await page.wait("#name");
  await page.signIn("web-view", program.found.password);
  await page.wait(".home-list");
  await page.click(".home-list li:nth-child(1) button.link");
  await page.wait("form.sign-in #ring");
  await page.click("#cancel");
  await page.wait(".home-list");
});

test("a server that this computer did not join is refused", () => {
  fs.mkdirSync(path.join(data.dir, "other"));
  assert.throws(() => data.run(["web-view", server, "own.honk", "--app"], "", { HOME: path.join(data.dir, "other") }), ({ stdout }) =>
    /honk login add/.test(stdout.toString()));
});
