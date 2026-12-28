// `honk web-view` with several databases, in Chrome: a start page with one sign-in, and a page for each database.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { after, afterEach, before, test } from "node:test";
import { pathToFileURL } from "node:url";

import { chrome, end, shop, webView } from "./chrome.mjs";
import { CLOCKS, covered, move, shown, until } from "./parts/covers.mjs";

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

const isReady = (page) => until(async () => /Signed in as web-view/.test((await page.text("#who").catch(() => "")) ?? ""), "the Web view");
const isAt = (page, address) => until(() => page.run((address) => location.href === address, address).catch(() => false), address);

/** Opens the start page as the command does, in a new browser. */
async function enter({ start }) {
  const page = await browser.open("about:blank", await browser.newContext());
  await page.goto(pathToFileURL(start).href);
  await page.wait(".home-list");
  return page;
}

/** Selects a database on the start page. Returns its address. */
async function select(page, at) {
  await page.click(`.home-list li:nth-child(${at + 1}) button`);
  await isReady(page);
  const address = await page.run(() => location.href);
  assert.match(address, /^http:\/\/[0-9a-f]{32}\.localhost:\d+\/$/);
  return address;
}

/** The addresses of all databases, as the page of one shows them. */
const addresses = (page) => page.run(async () =>
  (await (await import("/session.js")).call("/api/databases")).databases.map(({ address }) => address));

/** Selects a database at the side of the page of another one. */
async function change(page, at) {
  await until(async () => (await listed(page)).length > at, "the list");
  await page.click(`.databases li:nth-child(${at + 1}) button`);
  await until(async () => (await page.text(".databases .here").catch(() => "")) === NAMES[at], NAMES[at]);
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

test("one sign-in opens each database, and a change stays in its own one", async () => {
  const program = await open(...FILES);
  const { ok, link, databases } = program.found;
  assert.deepEqual([ok, databases], [true, NAMES]);
  const page = await enter(program.found);
  assert.equal(await page.run(() => location.href), link);
  assert.deepEqual(await page.run(() => [...document.querySelectorAll(".home-list li")].map((one) => one.textContent)), NAMES);

  const shopPage = await select(page, 0);
  await until(async () => (await listed(page)).length === 3, "the list");
  assert.deepEqual(await listed(page), NAMES);
  assert.equal(await page.text(".databases .here"), NAMES[0]);
  assert.equal(await page.run(() => document.title), `${NAMES[0]} - HonkDB`);
  await insert(page, "Only in the shop");
  const all = await addresses(page);
  assert.equal(all[0], shopPage);
  assert.equal(new Set([link, ...all].map((one) => new URL(one).hostname)).size, 4);

  // The person types nothing, and no secret stays in an address.
  await change(page, 1);
  assert.equal(await page.run(() => location.href), all[1]);
  await insert(page, "Only in the office");
  const { entries } = await page.send("Page.getNavigationHistory");
  const visited = entries.map(({ url }) => url).filter((url) => url.startsWith("http:"));
  assert.ok(visited.every((url) => [link, ...all].includes(url)), visited.join(" "));
  assert.ok(!page.requests.some((url) => /#|\?/.test(url.replace(/#web-view=.*/, ""))
    && !/#(open|code)=/.test(url)), page.requests.join(" "));
  assert.equal(await page.run(() => sessionStorage.length), 0);

  await program.stop();
  assert.deepEqual(FILES.map((file) => count(file, "Only in the shop")), [1, 0, 0]);
  assert.deepEqual(FILES.map((file) => count(file, "Only in the office")), [0, 1, 0]);
});

test("a script in one page cannot read or change another database or the start page", async () => {
  const { found } = await open(...FILES);
  const page = await enter(found);
  await select(page, 0);
  await change(page, 1);
  const [shopPage] = await addresses(page);
  for (const target of [shopPage, found.link]) {
    const tries = await page.run(async (target) => {
      const tries = {};
      const attempt = async (name, work) => {
        tries[name] = await work().then((answer) => `read ${answer}`, () => "refused");
      };
      const json = { "content-type": "application/json" };
      const body = JSON.stringify({ query: "customers" });
      for (const path of ["query", "open", "databases", "home"]) {
        const url = `${target}api/${path}`;
        await attempt(path, async () => (await fetch(url, { method: "POST", credentials: "include", headers: json, body })).text());
      }
      await attempt("page", async () => (await fetch(target, { credentials: "include" })).text());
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
        setTimeout(fail, 1000);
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
    }, target);
    const { cookie, ...rest } = tries;
    assert.equal(cookie, "");
    for (const [name, result] of Object.entries(rest)) assert.equal(result, "refused", `${name} ${target}`);
  }
});

test("a hidden page comes back, and a use of another database keeps its session", async () => {
  const { found } = await open(FILES[0], FILES[1]);
  const page = await browser.open("about:blank", await browser.newContext());
  await page.send("Page.addScriptToEvaluateOnNewDocument", { source: CLOCKS });
  await page.goto(pathToFileURL(found.start).href);
  await page.wait(".home-list");
  await select(page, 0);
  await page.wait(".grid-row:not(.waiting)");
  const turn = (state) => page.run((state) => {
    Object.defineProperty(document, "visibilityState", { value: state, configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
  }, state);
  await turn("hidden");
  await covered(page);
  await turn("visible");
  await shown(page);
  // More than 30 minutes without a request of this page. The server had one some seconds ago, and says so.
  for (const minutes of [20, 40]) {
    await move(page, { steady: minutes * 60_000, day: minutes * 60_000 });
    await new Promise((done) => setTimeout(done, 1000));
    await shown(page);
  }
  assert.match(await page.text("#who"), /Signed in as web-view/);
  assert.deepEqual(page.console, []);
});

test("a code opens nothing in a tab that did not ask for it, and works one time", async () => {
  const { found } = await open("shop.honk", "office.honk");
  const page = await enter(found);
  const shopPage = await select(page, 0);
  /** Asks the start page for a code with a secret of the test. */
  const makeCode = (page, at, secret) => page.run(async (at, secret) => {
    const hash = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(secret));
    const flow = [...new Uint8Array(hash)].map((byte) => byte.toString(16).padStart(2, "0")).join("");
    return (await (await import("/session.js")).call("/api/open", { database: at, flow })).code;
  }, at, secret);
  /** What the program of a database says to a page with this code. */
  const bring = (page, code, secret) => page.run(async (code, secret) => {
    const pair = await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, false, ["sign"]);
    const key = [...new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey))];
    const browser = key.map((byte) => byte.toString(16).padStart(2, "0")).join("");
    const body = JSON.stringify({ code, secret, browser });
    return (await fetch("/api/enter", { method: "POST", headers: { "content-type": "application/json" }, body })).status;
  }, code, secret);
  const [secret, other] = ["1".repeat(64), "2".repeat(64)];
  const start = await browser.open("about:blank", await browser.newContext());
  await start.goto(pathToFileURL(found.start).href);
  await start.wait(".home-list");
  const stranger = await browser.open("about:blank", await browser.newContext());
  await stranger.goto(shopPage);
  // Without a sign-in, the page of a database goes to the start page, and only this one asks for a password.
  await stranger.wait("#password");
  assert.equal(await stranger.run(() => location.href), found.link);
  const code = await makeCode(start, 0, secret);
  // A code from somebody else, in the address of a page. This tab waits for one, but it has another secret.
  await stranger.goto(`${shopPage}#code=${code}`);
  await stranger.wait("#enter");
  assert.match(await stranger.text("#error"), /did not get a sign-in/);
  assert.equal(await stranger.run(() => location.href), shopPage);
  assert.equal(await stranger.run(() => sessionStorage.length), 0);
  // Now it does not wait for one, so it asks for its own.
  await stranger.goto("about:blank");
  await stranger.goto(`${shopPage}#code=${code}`);
  await stranger.wait("#password");
  assert.equal(await stranger.run(() => location.href), found.link);
  // These requests need the page of the database, and it stays with its session.
  assert.equal(await bring(page, code, secret), 401, "the wrong try took the code away");
  let next = "";
  await until(async () => (next = await makeCode(start, 0, secret).catch(() => "")), "a new code");
  assert.deepEqual([await bring(page, next, other), await bring(page, next, secret)], [401, 401]);
  assert.equal(await bring(page, await makeCode(start, 1, secret), secret), 401, "a code for the other database");
  let good = "";
  await until(async () => (good = await makeCode(start, 0, secret).catch(() => "")), "a new code");
  assert.deepEqual([await bring(page, good, secret), await bring(page, good, secret)], [200, 401]);
});

test("a sign-out at one page closes all, also in other tabs", async () => {
  const { found } = await open("shop.honk", "office.honk");
  const context = await browser.newContext();
  const page = await browser.open("about:blank", context);
  await page.goto(pathToFileURL(found.start).href);
  await page.wait(".home-list");
  const shopPage = await select(page, 0);
  const [, officePage] = await addresses(page);
  const tab = await browser.open(officePage, context);
  await isReady(tab);
  assert.equal(await tab.run(() => location.href), officePage);
  // A password page is never at a database, and the account has no password to change.
  assert.equal(await tab.run(() => /Change password/.test(document.body.textContent)), false);
  await tab.click("#sign-out");
  await tab.wait("#enter");
  assert.match(await tab.text("#error"), /signed out of all databases/);
  const status = await page.run(async () => (await import("/session.js")).call("/api/me").then(() => 200, ({ status }) => status));
  assert.equal(status, 401);
  await page.wait("#enter");
  assert.equal(await page.run(() => document.querySelector(".databases")), null);
  assert.equal(await page.run(() => location.href), shopPage);
  await tab.click("#enter");
  await tab.signIn("web-view", found.password);
  await isAt(tab, officePage);
  await isReady(tab);
});

test("a database that hangs is stopped at a sign-out, and the others go on", async () => {
  const program = await open(...FILES);
  const page = await enter(program.found);
  await select(page, 0);
  await change(page, 1);
  const [first] = childrenOf(program.child);
  process.kill(first, "SIGSTOP");
  await page.click("#sign-out");
  await page.wait("#enter");
  assert.match(await page.text("#error"), /signed out of all databases/);
  await until(() => !isAlive(first), "the end of the database that hangs");
  await page.click("#enter");
  await page.signIn("web-view", program.found.password);
  await until(async () => (await listed(page).catch(() => [])).length === 3, "the list");
  assert.deepEqual(await listed(page), [`${NAMES[0]}stopped`, NAMES[1], NAMES[2]]);
  assert.match(data.run(["check", "shop.honk"]).toString(), /no damage/);
});

test("the start page asks before an export, and the page keeps its state", async () => {
  const { found } = await open("shop.honk", "office.honk");
  const page = await enter(found);
  await select(page, 0);
  await page.run(() => {
    const { fetch } = window;
    // The answer of the server after 15 minutes, one time.
    window.fetch = async (path, ...rest) => {
      if (path !== "/api/export") return fetch(path, ...rest);
      window.fetch = fetch;
      return new Response(JSON.stringify({ error: { code: "home_needed", message: "Allow this on the start page." } }), { status: 403 });
    };
    window.opened = [];
    window.open = (...args) => window.opened.push(args);
  });
  await page.run(async () => (await import("/export.js")).askExport("customers", "customers"));
  await page.click("dialog form .main");
  await until(() => page.run(() => /Allow this/.test(document.querySelector("dialog .problem").textContent)), "the reason");
  await page.run(() => [...document.querySelectorAll("dialog button")].find((one) => /Open the start page/.test(one.textContent)).click());
  await until(() => page.run(() => window.opened.length === 1), "the new tab");
  const [[address, target, rights]] = await page.run(() => window.opened);
  assert.deepEqual([address, target, rights], [`${found.link}#allow=0`, "_blank", "noopener"]);
  assert.equal(await page.run(() => document.querySelector("#export-name").value), "customers");
  const start = await enter(found);
  await select(start, 0);
  await start.goto(address);
  await start.wait("#allow");
  assert.match(await start.text("h1"), /Export data from shop\?/);
  await start.click("#allow");
  await until(async () => (await start.text("h1")) === "Allowed", "the answer");
});

test("a citation in a new tab survives the way over the start page", async () => {
  const { found } = await open("shop.honk", "office.honk");
  const page = await enter(found);
  const shopPage = await select(page, 0);
  const stranger = await browser.open("about:blank", await browser.newContext());
  await stranger.goto(`${shopPage}#record/customers/1?at=${new Date().toISOString()}`);
  await stranger.signIn("web-view", found.password);
  await isReady(stranger);
  await until(async () => (await stranger.text("#title")) === "customers", "the cited record");
  assert.equal(await stranger.run(() => location.href), shopPage);
});

test("an edit that is not saved stays until the person lets it go", async () => {
  const page = await enter((await open("shop.honk", "office.honk")).found);
  const officePage = await select(page, 1);
  const [shopPage] = await addresses(page);
  await until(async () => (await listed(page)).length === 2, "the list");
  await page.run(async () => (await import("/ui.js")).unsaved.add("a new customer"));
  await page.click(".databases button");
  await page.wait("#leave");
  await page.click("#leave .main");
  assert.equal(await page.run(() => location.href), officePage);
  await page.click(".databases button");
  await page.wait("#leave");
  await page.click("#leave .ghost, #leave .quiet");
  await isAt(page, shopPage);
});

test("a database that stops leaves the others, and its entry goes nowhere", async () => {
  const program = await open(...FILES);
  const page = await enter(program.found);
  const last = await select(page, 2);
  await until(async () => (await listed(page)).length === 3, "the list");
  const [first] = childrenOf(program.child);
  process.kill(first, "SIGKILL");
  await until(() => /shop stopped/.test(program.log), "the message");
  await page.click(".databases li:nth-child(1) button");
  await until(async () => /shop stopped\./.test((await page.text(".databases .stopped")) ?? ""), "the message in the page");
  assert.equal(await page.run(() => location.href), last);
  assert.deepEqual(await listed(page), [`${NAMES[0]}stopped`, NAMES[1], NAMES[2]]);
  assert.match(data.run(["check", "shop.honk"]).toString(), /no damage/);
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
    // After a crash, the folder of the start page stays, and its password works for nothing.
    const folder = path.dirname(program.found.start);
    assert.equal(fs.existsSync(folder), program.child.signalCode === "SIGKILL", String(stop));
    fs.rmSync(folder, { recursive: true, force: true });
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
