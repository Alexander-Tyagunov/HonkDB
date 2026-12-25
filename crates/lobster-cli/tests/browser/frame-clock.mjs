// The page of a live frame when the clock of its reader changes. A small server stands in for
// `lobster frames`, and the views are left out, so this needs no build.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import http from "node:http";
import { after, before, beforeEach, test } from "node:test";

import { chrome, end, sleep } from "./chrome.mjs";

const PAGE = new URL("../../src/frames/page/", import.meta.url);
const HOUR = 3_600_000;
const NUMBERS = "the numbers";
const GONE = "This chart is not available now";
/** The names that the page takes from the views before it. */
const VIEWS = `const tip = document.createElement("div"); const hideTip = () => {};
  const paint = () => {
    /numbers/.test("${NUMBERS}");
    return Object.assign(document.createElement("p"), { textContent: "${NUMBERS}" });
  };\n`;
/** Two clocks that a test can move. */
const CLOCKS = `window.moved = [0, 0];
  for (const [i, of] of [Date, performance].entries()) {
    const real = of.now.bind(of);
    of.now = () => real() + window.moved[i];
  }`;

let browser;
let server;
let asked;
let status;

before(async () => {
  server = http.createServer((request, response) => {
    const { pathname } = new URL(request.url, "http://frame");
    if (request.method === "GET") {
      const name = pathname.startsWith("/frame/") ? "frame.html" : pathname.slice(1);
      const type = { html: "text/html", js: "text/javascript", css: "text/css" }[name.split(".").pop()];
      if (!["frame.html", "frame.js", "frame.css"].includes(name)) return response.writeHead(404).end();
      const start = name === "frame.js" ? VIEWS : "";
      return response.writeHead(200, { "Content-Type": type }).end(start + readFileSync(new URL(name, PAGE), "utf8"));
    }
    asked.push(pathname);
    const answer = {
      "/session": { session: "s" },
      "/data": { title: "Sales", view: "flat", data: {}, result: 1, next: 600 },
      "/check": { is_old: false },
    }[pathname];
    request.resume().on("end", () => response.writeHead(status).end(JSON.stringify(answer)));
  });
  await new Promise((done) => { server.listen(0, "127.0.0.1", done); });
  browser = await chrome();
});

after(async () => {
  server?.closeAllConnections();
  server?.close();
  await end();
});

beforeEach(() => {
  asked = [];
  status = 200;
});

/** Opens the page with its numbers. */
async function open() {
  const page = await browser.open("", await browser.newContext());
  await page.send("Page.addScriptToEvaluateOnNewDocument", { source: CLOCKS });
  await page.goto(`http://127.0.0.1:${server.address().port}/frame/f#pass`);
  await page.wait("#view p");
  // The title takes a part of the height, so the page asks once more for a picture of the new size.
  await sleep(1000);
  assert.equal(asked.includes("/check"), false);
  return page;
}

const move = (page, wall, steady) => page.run((...by) => { window.moved = by; }, wall, steady);

async function until(is, what) {
  for (let i = 0; i < 100; i += 1) {
    if (await is()) return;
    await sleep(50);
  }
  throw new Error(`${what}: ${asked}`);
}

const isCleared = (page) => page.run((numbers, gone) => {
  const text = document.body.innerText;
  return text.includes(gone) && !text.includes(numbers) && !text.includes("Sales") && !RegExp.input;
}, NUMBERS, GONE);

test("a clock that goes back does not stop the checks", async () => {
  const page = await open();
  await move(page, -HOUR, 31_000);
  await until(() => asked.includes("/check"), "the page does not ask");
  assert.equal(await isCleared(page), false);
  // The owner stops the frame.
  status = 404;
  await move(page, -HOUR, 62_000);
  await until(() => isCleared(page), "the page still shows the numbers");
  await page.close();
});

test("a clock that goes back does not keep the numbers without an answer", async () => {
  const page = await open();
  status = 503;
  await move(page, -HOUR, 61_000);
  await until(() => isCleared(page), "the page still shows the numbers");
  await page.close();
});

test("a clock that jumps ahead hides the numbers, and the page asks nothing more", async () => {
  const page = await open();
  await move(page, HOUR, 0);
  await until(() => isCleared(page), "the page still shows the numbers");
  const before = asked.length;
  await move(page, 0, 0);
  await sleep(2500);
  assert.equal(asked.length, before);
  assert.equal(await isCleared(page), true);
  await page.close();
});

test("both clocks together ask for a check after 30 seconds", async () => {
  const page = await open();
  await move(page, 20_000, 20_000);
  await sleep(1500);
  assert.equal(asked.includes("/check"), false);
  await move(page, 31_000, 31_000);
  await until(() => asked.includes("/check"), "the page does not ask");
  assert.equal(await isCleared(page), false);
  await page.close();
});
