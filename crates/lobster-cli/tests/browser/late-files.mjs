// WEB-07, WEB-09, WEB-15: when a file of a record comes out of the page. The file is on its way here while
// the session ends or while nobody looks at the page. See exports.mjs and pictures.mjs.

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { after, afterEach, before, test } from "node:test";

import { chrome, end, PASSWORD, shop, sleep, web } from "./chrome.mjs";
import { covered, isEmpty, shown, until } from "./parts/covers.mjs";
import { expect, openPaper, png, press, write } from "./parts/papers.mjs";

const ENDED = /^Your session ended\. Sign in again\./;
/** Each button, and what it makes when the file comes out. */
const FORMS = {
  Preview: () => document.querySelector(".file img")?.naturalWidth === 2 && window.made.length === 1,
  Download: () => window.saved.join() === "photo.png" && window.made.length === 1,
};

let data;
let app;
let browser;
const pages = new Set();

before(async () => {
  data = await shop();
  for (const name of ["dora", "emil"]) {
    data.run(["web-account", "add", "shop.lobster", name, "--role", "write", "--from", "-"], PASSWORD);
  }
  [app, browser] = await Promise.all([web(data), chrome()]);
  const page = await signIn("anna");
  await write(page, { op: "create_collection", collection: "papers",
    fields: [{ name: "title", type: "string" }, { name: "scan", type: "file" }] });
});
after(end);
afterEach(async () => {
  for (const page of pages) await page.close().catch(() => {});
  pages.clear();
});

async function signIn(name) {
  const context = await browser.newContext();
  const page = await browser.open(app.found, context);
  pages.add(page);
  await page.send("Page.bringToFront");
  await page.signIn(name);
  await page.wait('[aria-label="Records of customers"] .grid-row:not(.waiting)');
  return Object.assign(page, { context });
}

/** Opens a picture and presses a button. Holds the file, and the answers for `others`, just before the page. */
async function start(page, name, ...others) {
  await openPaper(page, "photo.png", png());
  const held = [];
  page.paused = ({ requestId, request }) => held.push({ requestId, path: new URL(request.url).pathname });
  const patterns = ["/api/file", ...others].map((path) => ({ urlPattern: `*${path}`, requestStage: "Response" }));
  await page.send("Fetch.enable", { patterns });
  await press(page, name);
  const next = async (path) => {
    await until(() => held.some((one) => one.path === path), path);
    const [one] = held.splice(held.findIndex((one) => one.path === path), 1);
    // The page can end a request that waits here.
    return () => page.send("Fetch.continueRequest", { requestId: one.requestId }).catch(() => {});
  };
  return { next, file: await next("/api/file") };
}

/** The page made no address, so there was no picture and no download. */
async function hasNothing(page) {
  await sleep(300);
  assert.deepEqual(await page.run(() => [window.made, window.saved]), [[], []]);
  assert.equal(await page.run(() => document.querySelectorAll("img[src^=blob]").length), 0);
}

test("a file comes out only after a yes that is newer than the file", async () => {
  for (const [name, isThere] of Object.entries(FORMS)) {
    const page = await signIn("anna");
    const { next, file } = await start(page, name, "/api/challenge");
    await file();
    const yes = await next("/api/challenge");
    await hasNothing(page);
    await yes();
    await expect(page, isThere, true);
  }
});

test("WEB-09: after a sign-out that the page does not know, no file comes out", async () => {
  for (const name of Object.keys(FORMS)) {
    const page = await signIn("anna");
    const { file } = await start(page, name);
    // The function of the page would also end the screen.
    await page.run(async () => {
      await (await import("/session.js")).call("/api/sign-out");
    });
    assert.ok(await page.run(() => Boolean(document.querySelector(".workspace"))), "the page knows nothing yet");
    await file();
    await isEmpty(page, ENDED);
    await hasNothing(page);
  }
});

test("WEB-09: after a change of the role, no file comes out", async () => {
  const tokens = path.join(data.dir, "shop.lobster.tokens");
  for (const [name, person] of [["Preview", "dora"], ["Download", "emil"]]) {
    const page = await signIn(person);
    const { file } = await start(page, name);
    const text = fs.readFileSync(tokens, "utf8");
    const next = text.replace(new RegExp(`("name":\\s*"${person}",\\s*"role":\\s*)"write"`), '$1"read"');
    assert.notEqual(next, text);
    fs.writeFileSync(`${tokens}.next`, next, { mode: 0o600 });
    fs.renameSync(`${tokens}.next`, tokens);
    // The server looks at the account and its token at most every five seconds.
    await sleep(5100);
    assert.ok(await page.run(() => Boolean(document.querySelector(".workspace"))), "the page knows nothing yet");
    await file();
    await isEmpty(page, ENDED);
    await hasNothing(page);
  }
});

test("a cover stops a file on its way, also between the file and the yes", async () => {
  for (const [name, isThere] of Object.entries(FORMS)) {
    for (const isHere of [false, true]) {
      const page = await signIn("anna");
      const { next, file } = await start(page, name, "/api/challenge");
      if (isHere) await file();
      const early = isHere ? await next("/api/challenge") : null;
      // Another tab comes before the page.
      await page.send("Emulation.setFocusEmulationEnabled", { enabled: false });
      const other = await browser.open("about:blank", page.context);
      pages.add(other);
      await other.send("Page.bringToFront");
      await until(() => page.run(() => document.visibilityState === "hidden"), "a hidden page");
      await covered(page);
      await (early ?? file)();
      await hasNothing(page);
      await page.send("Fetch.disable");
      await page.send("Page.bringToFront");
      await shown(page);
      await hasNothing(page);
      await expect(page, () => document.querySelector(".file [role=status]").textContent,
        "This stopped when you left the page. Start it again.");
      await press(page, name);
      await expect(page, isThere, true);
    }
  }
});
