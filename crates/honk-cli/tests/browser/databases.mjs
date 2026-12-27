// `honk web-view` with several databases, in Chrome: each has its own page, and the pages list all of them.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { after, afterEach, before, test } from "node:test";
import { pathToFileURL } from "node:url";

import { chrome, end, shop, webView } from "./chrome.mjs";
import { until } from "./parts/covers.mjs";

const NAMES = ["shop", "office", "lab <b>1"];
const FILES = NAMES.map((name) => `${name}.honk`);
let data;
let browser;
const programs = [];

before(async () => {
  data = await shop();
  await data.server.stop();
  for (const file of FILES.slice(1)) data.run(["demo", file]);
  browser = await chrome();
});
after(end);
afterEach(async () => {
  for (const program of programs.splice(0)) await program.stop();
});

async function open(...files) {
  const program = await webView(data.dir, ...files);
  programs.push(program);
  return program;
}

const isReady = (page) => until(async () => /Signed in as web-view/.test((await page.text("#who")) ?? ""), "the Web view");

/** Signs in at each page in one browser, as the start pages do. */
async function signInAll(databases) {
  const page = await browser.open("about:blank", await browser.newContext());
  for (const { start, link } of databases) {
    await page.goto(pathToFileURL(start).href);
    await until(() => page.run((link) => location.href === link, link), "the page of the database");
    await isReady(page);
  }
  return page;
}

const listed = (page) => page.run(() => [...document.querySelectorAll(".databases li")].map((one) => one.textContent));

/** The processes that a process started. */
function childrenOf({ pid }) {
  const all = execFileSync("ps", ["-A", "-o", "pid=,ppid="], { encoding: "utf8" }).trim().split("\n");
  return all.map((line) => line.trim().split(/\s+/).map(Number)).filter(([, parent]) => parent === pid).map(([child]) => child);
}

const isAlive = (pid) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

/** Writes into the database of this page. */
const insert = (page, name) => page.run(async (name) => {
  const { call } = await import("/session.js");
  await call("/api/write", { changes: [{ op: "insert", collection: "customers", record: { name } }] });
}, name);

const count = (file, name) =>
  JSON.parse(data.run(["query", file, `customers | where name = "${name}"`]).toString()).rows.length;

test("a click goes to the page of another database, and a change stays in its own one", async () => {
  const program = await open(...FILES);
  const { ok, databases } = program.found;
  assert.deepEqual([ok, databases.map(({ name }) => name)], [true, NAMES]);
  assert.equal(new Set(databases.map(({ link }) => new URL(link).hostname)).size, 3);
  const page = await signInAll(databases);
  await until(async () => (await listed(page)).length === 3, "the list");
  assert.deepEqual(await listed(page), NAMES);
  assert.equal(await page.text(".databases .here"), NAMES[2]);
  assert.equal(await page.run(() => document.title), `${NAMES[2]} - HonkDB`);

  await page.click(".databases li:nth-child(1) button");
  await until(() => page.run((link) => location.href === link, databases[0].link), "the page of the shop");
  // The session of that page goes on, so nobody types a password.
  await isReady(page);
  await until(async () => (await page.text(".databases .here")) === NAMES[0], "the list of the shop");
  await insert(page, "Only in the shop");
  await page.click(".databases li:nth-child(2) button");
  await until(() => page.run((link) => location.href === link, databases[1].link), "the page of the office");
  await isReady(page);
  await insert(page, "Only in the office");

  await program.stop();
  assert.deepEqual(FILES.map((file) => count(file, "Only in the shop")), [1, 0, 0]);
  assert.deepEqual(FILES.map((file) => count(file, "Only in the office")), [0, 1, 0]);
});

test("a script in one page cannot read or change another database", async () => {
  const { databases } = (await open(...FILES)).found;
  const page = await signInAll(databases);
  const found = await page.run(async (target) => {
    const tries = {};
    const attempt = async (name, work) => {
      tries[name] = await work().then((answer) => `read ${answer}`, () => "refused");
    };
    const json = { "content-type": "application/json" };
    const body = JSON.stringify({ query: "customers" });
    const url = `${target}api/query`;
    await attempt("fetch", async () => (await fetch(url, { method: "POST", credentials: "include", headers: json, body })).text());
    await attempt("page", async () => (await fetch(target, { credentials: "include" })).text());
    // The browser lets it go out, but the script gets nothing.
    await attempt("blind", async () => (await fetch(url, { method: "POST", mode: "no-cors", credentials: "include", body })).text());
    await attempt("frame", () => new Promise((done, fail) => {
      const frame = document.createElement("iframe");
      frame.src = target;
      frame.addEventListener("load", () => {
        try {
          done(frame.contentWindow.document.body.textContent.length);
        } catch (error) {
          fail(error);
        }
      });
      document.body.append(frame);
      setTimeout(fail, 1500);
    }));
    // A window that it opens is not in its hands either.
    await attempt("window", async () => {
      const other = window.open(target);
      await new Promise((done) => setTimeout(done, 1000));
      return other.document.body.textContent;
    });
    document.cookie = "planted=1; domain=localhost";
    tries.cookie = document.cookie;
    return tries;
  }, databases[0].link);
  assert.deepEqual(found, { fetch: "refused", page: "refused", blind: found.blind, frame: "refused", window: "refused", cookie: "" });
  assert.ok(["refused", "read "].includes(found.blind), found.blind);
});

test("the secrets of one page open no other database", async () => {
  const { databases } = (await open("shop.honk", "office.honk")).found;
  const page = await browser.open("about:blank", await browser.newContext());
  await page.goto(`${databases[1].link}#web-view=${databases[0].password}`);
  await until(async () => /not correct/.test((await page.text("#error")) ?? ""), "the refusal");
  assert.equal(await page.run(() => document.querySelector(".databases")), null);
});

test("an edit that is not saved stays until the person lets it go", async () => {
  const { databases } = (await open("shop.honk", "office.honk")).found;
  const page = await signInAll(databases);
  await until(async () => (await listed(page)).length === 2, "the list");
  await page.run(async () => (await import("/ui.js")).unsaved.add("a new customer"));
  await page.click(".databases button");
  await page.wait("#leave");
  await page.click("#leave .main");
  assert.equal(await page.run(() => location.href), databases[1].link);
  await page.click(".databases button");
  await page.wait("#leave");
  await page.click("#leave .ghost, #leave .quiet");
  await until(() => page.run((link) => location.href === link, databases[0].link), "the page of the shop");
});

test("a database that stops leaves the others, and its entry goes nowhere", async () => {
  const program = await open(...FILES);
  const page = await signInAll(program.found.databases);
  await until(async () => (await listed(page)).length === 3, "the list");
  const [first] = childrenOf(program.child);
  process.kill(first, "SIGKILL");
  await until(() => /shop stopped/.test(program.log), "the message");
  await page.click(".databases li:nth-child(1) button");
  await until(async () => /shop stopped\./.test((await page.text(".databases .stopped")) ?? ""), "the message in the page");
  assert.equal(await page.run(() => location.href), program.found.databases[2].link);
  assert.deepEqual(await listed(page), [`${NAMES[0]}stopped`, NAMES[1], NAMES[2]]);
  assert.match(data.run(["check", "shop.honk"]).toString(), /no damage/);
  fs.rmSync(path.dirname(program.found.databases[0].start), { recursive: true });
});

test("each end of the command ends all databases, also a crash", async () => {
  for (const stop of [(child) => child.stdin.end(), (child) => child.kill("SIGINT"), (child) => child.kill("SIGTERM"),
    (child) => child.kill("SIGHUP"), (child) => child.kill("SIGKILL")]) {
    const program = await open(...FILES);
    const children = childrenOf(program.child);
    assert.equal(children.length, 3);
    const gone = new Promise((done) => program.child.once("exit", (code) => done(code)));
    stop(program.child);
    assert.ok([0, null].includes(await gone), String(stop));
    await until(() => !children.some(isAlive), `the end of all, ${stop}`);
    for (const { start } of program.found.databases) assert.ok(!fs.existsSync(path.dirname(start)), String(stop));
    for (const file of FILES) assert.match(data.run(["check", file]).toString(), /no damage/);
  }
});

test("a database that cannot start stops the others, and the reason has its name", async () => {
  const refusal = (...args) => {
    try {
      data.run(["web-view", ...args, "--app"]);
    } catch (error) {
      return JSON.parse(error.stdout.toString()).error;
    }
    throw new Error("it started");
  };
  assert.match(refusal("shop.honk", "missing.honk"), /missing did not start.*missing\.honk/s);
  assert.match(data.run(["check", "shop.honk"]).toString(), /no damage/);
  assert.match(refusal("shop.honk", "shop.honk"), /two times/);
  assert.match(refusal("shop.honk", "ssh://lab"), /--token-file/);
  assert.match(refusal("shop.honk", "office.honk", "--token-file", "x"), /exactly one/);
  assert.match(refusal("shop.honk", "office.honk", "--password-file", "-"), /one database/);
  assert.match(refusal("shop.honk", ...Array.from({ length: 20 }, (_, i) => `${i}.honk`)), /at most 20/);
});
