// `lobster web-view` in Chrome: one command opens a database, and its start page signs the person in.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { after, afterEach, before, test } from "node:test";
import { pathToFileURL } from "node:url";

import { chrome, end, PASSWORD, shop, sleep, webView } from "./chrome.mjs";
import { until } from "./parts/covers.mjs";

let data;
let browser;
const programs = [];

before(async () => {
  data = await shop();
  // The Web view needs the database for itself.
  await data.server.stop();
  browser = await chrome();
});
after(end);
// A Web view that a failed test left would keep the database.
afterEach(async () => {
  for (const program of programs.splice(0)) await program.stop();
});

async function open() {
  const program = await webView(data.dir, "shop.lobster");
  programs.push(program);
  return program;
}

const read = (name) => fs.readFileSync(path.join(data.dir, name), "utf8");
const isWebView = (page) => until(async () => /Signed in as web-view/.test((await page.text("#who")) ?? ""), "the Web view");

/** Follows the start page, as the browser does for a person. */
async function follow(page, { start }) {
  await page.goto(pathToFileURL(start).href);
  await until(() => page.run(() => location.protocol === "http:"), "the address of the Web view");
}

test("the start page signs the person in, and leaves no password in the address", async () => {
  const [tokens, accounts] = [read("shop.lobster.tokens"), read("shop.lobster.web-accounts")];
  const program = await open();
  const { ok, start, link, name, password } = program.found;
  assert.deepEqual([ok, name, link.includes(password)], [true, "web-view", false]);
  assert.equal(fs.statSync(start).mode & 0o777, 0o600);
  assert.equal(fs.statSync(path.dirname(start)).mode & 0o777, 0o700);
  const args = execFileSync("ps", ["-ww", "-o", "args=", "-p", String(program.child.pid)], { encoding: "utf8" });
  assert.ok(args.includes("--app") && !args.includes(password));

  const page = await browser.open("about:blank", await browser.newContext());
  await follow(page, program.found);
  await isWebView(page);
  const seen = await page.run(() => [location.href, history.length, document.documentElement.outerHTML]);
  assert.equal(seen[0], link);
  assert.equal(await page.run(() => history.state), null);
  const kept = await page.run(async () => JSON.stringify([{ ...localStorage }, { ...sessionStorage }, document.cookie]));
  assert.ok(!kept.includes(password) && !page.console.join().includes(password));
  assert.ok(!seen[2].includes(password));
  assert.deepEqual(page.requests.filter((url) => url.startsWith("http") && url.includes(password)
    && !url.startsWith(`${link}#`)), []);

  // The account can write. The password of a real account does not work here.
  const status = await page.run(async () => {
    const { call } = await import("/session.js");
    const answer = await call("/api/write", { changes: [{ op: "insert", collection: "customers", record: { name: "Web view" } }] })
      .catch((error) => ({ error: `${error.status} ${error.message}` }));
    return answer.error ?? "saved";
  });
  assert.equal(status, "saved");
  const other = await browser.open("about:blank", await browser.newContext());
  await other.goto(link);
  await other.signIn("anna", PASSWORD);
  await until(async () => /not correct/.test((await other.text("#error")) ?? ""), "the refusal of a real account");

  // Without the random name, the port gives nothing.
  const { port } = new URL(link);
  const refused = await new Promise((done) => http.get({ host: "127.0.0.1", port }, (answer) => done(answer.statusCode)));
  assert.equal(refused, 421);

  // The start page again: in the same browser, the session goes on.
  await page.goto(pathToFileURL(start).href);
  await isWebView(page);
  assert.equal(await page.run(() => location.href), link);

  // The other program is gone, so its end of the pipe closes.
  const gone = new Promise((done) => program.child.once("exit", (code) => done(code)));
  program.child.stdin.end();
  assert.equal(await gone, 0);
  assert.ok(!fs.existsSync(path.dirname(start)), "the folder with the password is gone");
  assert.deepEqual([read("shop.lobster.tokens"), read("shop.lobster.web-accounts")], [tokens, accounts]);
  assert.ok(!program.log.includes(password) && !program.log.includes(new URL(link).hostname), "the log has no secret");
  assert.match(data.run(["check", "shop.lobster"]).toString(), /no damage/);
});

test("a link in a tab with the sign-in form signs in, and a wrong password shows the form", async () => {
  const program = await open();
  const { link, password } = program.found;
  const page = await browser.open("about:blank", await browser.newContext());
  await page.goto(`${link}#web-view=${"0".repeat(32)}`);
  await until(async () => /not correct/.test((await page.text("#error")) ?? ""), "the error");
  assert.equal(await page.run(() => location.href), link);
  await page.run((password) => void (location.hash = `web-view=${password}`), password);
  await isWebView(page);
  assert.equal(await page.run(() => location.href), link);
  // A session that runs stays.
  await page.run(() => void (location.hash = "web-view=other"));
  await sleep(300);
  assert.equal(await page.run(() => location.href), link);
  await isWebView(page);
});

test("each way to stop it removes the folder and frees the database", async () => {
  for (const stop of [(child) => child.stdin.end(), (child) => child.kill("SIGINT"), (child) => child.kill("SIGTERM"),
    (child) => child.kill("SIGHUP")]) {
    const program = await open();
    const gone = new Promise((done) => program.child.once("exit", (code) => done(code)));
    stop(program.child);
    assert.equal(await gone, 0, String(stop));
    assert.ok(!fs.existsSync(path.dirname(program.found.start)), String(stop));
    assert.match(data.run(["check", "shop.lobster"]).toString(), /no damage/);
  }
});

/** Runs the command to its end. It must fail, and tell the reason as JSON. */
function refusal(db, options) {
  try {
    data.run(["web-view", db, "--app"], "", options);
  } catch (error) {
    assert.equal(error.status, 1);
    const answer = JSON.parse(error.stdout.toString());
    assert.equal(answer.ok, false);
    return answer.error;
  }
  throw new Error("the Web view started");
}

test("a second Web view fails, and the first one goes on", async () => {
  const program = await open();
  assert.match(refusal("shop.lobster"), /open|use/);
  const page = await browser.open("about:blank", await browser.newContext());
  await follow(page, program.found);
  await isWebView(page);
});

test("a missing database and a long temporary folder give an error", async () => {
  assert.match(refusal("missing.lobster"), /missing\.lobster/);
  assert.ok(!fs.existsSync(path.join(data.dir, "missing.lobster")));
  const long = path.join(data.dir, "t".repeat(90));
  fs.mkdirSync(long);
  assert.match(refusal("shop.lobster", { TMPDIR: long }), /too long|longer/);
  assert.deepEqual(fs.readdirSync(long), []);
});

test("a crash during writes and an upload frees the database, and keeps it whole", async () => {
  const program = await open();
  const page = await browser.open("about:blank", await browser.newContext());
  await follow(page, program.found);
  await isWebView(page);
  await page.run(async () => {
    const { call } = await import("/session.js");
    const save = (n) => call("/api/write", { changes: [{ op: "insert", collection: "customers", record: { name: `Crash ${n}` } }] });
    window.saved = 0;
    (async () => {
      for (let n = 0; ; n++) await save(n).then(() => window.saved++);
    })().catch(() => {});
    // The process that reads this file runs at the moment of the crash.
    const line = `name,email\n${"Upload,a@example.com\n".repeat(20)}`;
    const file = new Blob([JSON.stringify({ act: "look", name: "x", extension: "csv" }), "\n", ...Array(60_000).fill(line)]);
    window.reading = call("/api/import", file).catch(() => {});
  });
  await until(() => page.run(() => window.saved > 5), "some writes");
  const gone = new Promise((done) => program.child.once("exit", done));
  program.child.kill("SIGKILL");
  await gone;
  const { length } = JSON.parse(data.run(["query", "shop.lobster", "customers | where name starts_with \"Crash \""]).toString()).rows;
  assert.ok(length >= 6, `${length}`);
  assert.match(data.run(["check", "shop.lobster"]).toString(), /no damage/);
  fs.rmSync(path.dirname(program.found.start), { recursive: true });
});
