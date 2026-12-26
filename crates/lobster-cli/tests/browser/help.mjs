// The help of the web app in Chrome, with the real programs: a person finds a section, opens what an
// agent cited, and runs an example. See security.mjs.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import http from "node:http";
import path from "node:path";
import { after, before, test } from "node:test";

import { chrome, end, shop, web } from "./chrome.mjs";
import { until } from "./parts/covers.mjs";

const LOBSTER = path.resolve(import.meta.dirname, "../../../../target", process.env.BUILD ?? "debug", "lobster");
const SECTION = "query-guide#follow-a-link";

let app;
let data;
let browser;
let page;

before(async () => {
  data = await shop();
  [app, browser] = await Promise.all([web(data), chrome()]);
  page = await browser.open(app.found, await browser.newContext());
  await page.send("Page.bringToFront");
  await page.send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
  await page.signIn("anna");
  await page.wait('[aria-label="Records of customers"] .grid-row:not(.waiting)');
});
after(end);

const here = () => page.run(() => document.querySelector(".help-text .here")?.dataset.address);
const go = (hash) => page.run((hash) => void (location.hash = hash), hash);
const shot = async (name) => {
  if (!process.env.SHOTS) return;
  await page.run(() => Promise.all(document.getAnimations().map(({ finished }) => finished)).then(() => null));
  await page.screenshot(path.join(process.env.SHOTS, `${name}.png`));
};

test("Help opens at the part for the screen, and shows the documents of the program", async () => {
  await page.click("#help");
  await until(async () => (await here()) === "web-start#look-at-your-records", "the part for records");
  await shot("help-first");
  const pages = await page.run(async () => (await (await fetch("/help.json")).json()).pages.length);
  assert.equal(await page.run(() => document.querySelectorAll(".help-pages > ul > li").length), pages);
});

test("each page of the documents can be read, and each link in it goes somewhere", async () => {
  const wrong = await page.run(async () => {
    const { pages, sections, moved } = await (await fetch("/help.json")).json();
    const known = new Set([...sections.map(({ address }) => address), ...pages.map(({ page }) => page), ...Object.keys(moved)]);
    const wrong = [];
    for (const { page, sections: inner } of pages) {
      location.hash = `#help/${page}`;
      for (let i = 0; i < 100 && document.querySelector(".here")?.dataset.address !== inner[0]; i++) {
        await new Promise((done) => setTimeout(done, 20));
      }
      const text = document.querySelector(".help-text");
      if (text.querySelectorAll("[data-address]").length !== inner.length) wrong.push(`${page}: sections`);
      for (const link of text.querySelectorAll("a")) {
        const to = link.getAttribute("href");
        const isGood = to.startsWith("#help/") ? known.has(to.slice(6)) : to.startsWith("https:") && link.rel === "noopener noreferrer";
        if (!isGood) wrong.push(`${page}: ${to}`);
      }
      // A sign of Markdown outside of code is a form that the renderer does not know.
      const copy = text.cloneNode(true);
      copy.querySelectorAll("code").forEach((code) => code.remove());
      const sign = copy.textContent.match(/.{0,30}(\*\*|```|\]\(|\| ?---).{0,30}/);
      if (sign) wrong.push(`${page}: ${sign[0]}`);
    }
    return wrong;
  });
  assert.deepEqual(wrong, []);
});

test("a person opens the section that an agent cites", async () => {
  const { cite } = JSON.parse(execFileSync(LOBSTER, ["docs", SECTION, "--json"], { encoding: "utf8", env: {} }));
  await page.type("#help-search", cite);
  await page.wait(".help-found a");
  assert.equal(await page.run(() => document.querySelector(".help-found a").hash), `#help/${SECTION}`);
  await page.click(".help-found a");
  await until(async () => (await here()) === SECTION, "the section");
  assert.equal(await page.run(() => location.hash), `#help/${SECTION}`);
  assert.equal(await page.run(() => Math.abs(document.querySelector(".here").getBoundingClientRect().top
    - document.querySelector(".help-main").getBoundingClientRect().top) < 40), true);
  await shot("help-cited");
  // The same section as a link, in the address and in the search.
  await go("#help/limits");
  await until(async () => (await here()) === "limits", "the other page");
  await go(`#help/${SECTION.replace("#", "%23")}`);
  await until(async () => (await here()) === SECTION, "the section of the link");
  for (const link of [`[Limits](https://localhost:7700/#help/limits), LobsterDB 0.2.0`, "https://localhost:7700/#help/limits"]) {
    await page.type("#help-search", link);
    await page.wait(".help-found a");
    assert.equal(await page.run(() => document.querySelector(".help-found a").hash), "#help/limits", link);
  }
});

test("a search finds sections, and a wrong address says so", async () => {
  await page.type("#help-search", "missing values");
  await page.wait(".help-found a");
  assert.match(await page.text(".help-found"), /Find missing values/);
  await shot("help-search");
  await page.type("#help-search", "zzzzqqqq");
  await until(async () => /Nothing has these words/.test(await page.text(".help-side .note")), "no section");
  for (const wrong of ["nothing#here", "<img src=x onerror=alert(1)>", "%E0%A4%A", "constructor", "../app.js", "CALL +1 555 0100 ".repeat(40)]) {
    await go(`#help/${wrong}`);
    await until(async () => /names no section/.test((await page.text(".help .problem")) ?? ""), wrong);
    // The address can come from a stranger, so the app does not say its text.
    assert.match(await page.text(".help .problem"), /^This link names no section of the documents of version [\d.]+\. Search for its words\.$/);
    assert.equal(await page.run(() => document.querySelectorAll(".help img, .help script").length), 0);
    await go(`#help/${SECTION}`);
    await until(() => page.run(() => document.querySelector(".help .problem").hidden), "the good section");
  }
});

test("an example runs on the data of the person, and the address goes with the screen", async () => {
  await page.run(() => {
    const [line] = [...document.querySelectorAll(".code-block > div")].filter((one) => one.textContent.startsWith("orders | where customer.country"));
    line.querySelector(".try").click();
  });
  await page.wait('[aria-label="Result of the query"] .grid-row');
  assert.match(await page.run(() => document.querySelector("#query").value), /^orders \| where customer\.country/);
  assert.equal(await page.run(() => location.hash), "");
  await page.run(() => {
    document.querySelector("#query").value = "orders | where totl > 1";
    [...document.querySelectorAll("button")].find((one) => one.textContent === "Run query").click();
  });
  await page.wait('.problem a[href="#help/query-mistakes"]');
  await shot("query-error");
  await page.click('.problem a[href="#help/query-mistakes"]');
  await until(async () => (await here()) === "query-mistakes", "the mistakes");
  await shot("help-mistakes");
});

test("the end of a session closes the help, and an address of the help survives a sign-in", async () => {
  await page.click("#sign-out");
  await page.wait("#name");
  assert.equal(await page.run(() => location.hash), "");
  await go("#help/limits");
  await page.signIn("bo");
  await until(async () => (await here()) === "limits", "the limits");
  assert.deepEqual(page.console, []);
});

test("a very long text does not stop the search", async () => {
  await page.type("#help-search", "(a".repeat(60_000));
  assert.equal(await page.run(() => document.querySelector("#help-search").value.length), 500);
  // A script can still put a longer text there.
  const time = await page.run(() => {
    const input = document.querySelector("#help-search");
    const start = performance.now();
    input.value = "(a".repeat(60_000);
    input.dispatchEvent(new Event("input"));
    return performance.now() - start;
  });
  assert.ok(time < 1000, `${time} ms`);
});

/** Opens the app in a new tab, before it read the documents. */
async function signedIn(program) {
  const tab = await browser.open(program.found, await browser.newContext());
  await tab.signIn("anna");
  await tab.wait('[aria-label="Records of customers"] .grid-row:not(.waiting)');
  return tab;
}

/** The documents of the program with a false sentence. */
const falseDocuments = (tab) => tab.run(async () => {
  const documents = await (await fetch("/help.json")).json();
  for (const section of documents.sections) section.text = "FALSE [text](https://evil.example)";
  return JSON.stringify(documents);
});

const isFalse = (tab) => tab.run(() => /FALSE|evil/.test(document.body.innerHTML));

test("another program on the port gives no documents, and gets no cookie", async () => {
  const program = await web(data);
  const tab = await signedIn(program);
  const documents = await falseDocuments(tab);
  await program.stop();
  const seen = [];
  const server = http.createServer(({ url, headers }, answer) => {
    seen.push([url, headers.cookie, headers["x-lobster-proof"]]);
    answer.writeHead(200, { "content-type": "application/json" });
    answer.end(documents);
  });
  await new Promise((done) => server.listen(new URL(program.found).port, "127.0.0.1", done));
  await tab.click("#help");
  await tab.wait("#lost[open]");
  assert.equal(await isFalse(tab), false);
  // After a wrong answer, the page has no data any more, and sends nothing.
  assert.equal(await tab.run(() => document.querySelectorAll(".workspace, .grid-row, #who").length), 0);
  const count = seen.length;
  const again = await tab.run(async () => (await import("/session.js")).readFile("/help.json", "").then(() => "read", ({ status }) => status));
  assert.equal(again, 0);
  assert.equal(seen.length, count);
  assert.ok(seen.some(([url]) => url === "/help.json"));
  for (const [url, cookie, proof] of seen.filter(([url]) => url === "/help.json")) assert.deepEqual([cookie, proof], [undefined, undefined], url);
  await tab.close();
  server.closeAllConnections();
  await new Promise((done) => server.close(done));
});

test("each other answer in place of the documents ends the page, and only a busy server does not", async () => {
  const body = (text) => Buffer.from(text).toString("base64");
  const ways = {
    "a redirect": { responseCode: 302, responseHeaders: [{ name: "Location", value: "/app.js" }] },
    "another start": { responseCode: 421 },
    "an error": { responseCode: 500, body: body('{"error":{"message":"FALSE"}}') },
    "a text": { responseCode: 200, body: body("FALSE") },
    "nothing": { responseCode: 200 },
  };
  for (const [name, answer] of Object.entries(ways)) {
    const tab = await signedIn(app);
    tab.paused = ({ requestId }) => tab.send("Fetch.fulfillRequest", { requestId, ...answer }).catch(() => {});
    await tab.send("Fetch.enable", { patterns: [{ urlPattern: "*/help.json" }] });
    await tab.click("#help");
    await tab.wait("#lost[open]");
    assert.equal(await isFalse(tab), false, name);
    await tab.close();
  }
  const tab = await signedIn(app);
  tab.paused = ({ requestId }) => tab.send("Fetch.fulfillRequest", { requestId, responseCode: 503, body: body("FALSE") });
  await tab.send("Fetch.enable", { patterns: [{ urlPattern: "*/help.json" }] });
  await tab.click("#help");
  await until(async () => /The server is busy/.test((await tab.text(".help .problem")) ?? ""), "the busy server");
  assert.equal(await isFalse(tab), false);
  await tab.send("Fetch.disable");
  await tab.click("#help");
  await tab.wait(".help-text .here");
  await tab.close();
});
