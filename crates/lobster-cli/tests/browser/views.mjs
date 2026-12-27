// The live views in Chrome, with the real programs: a person publishes a chart, a reader without an account opens
// it, and it is gone after a stop.

import assert from "node:assert/strict";
import { after, before, test } from "node:test";

import { chrome, end, port, shop, web } from "./chrome.mjs";
import { expect, showPlot } from "./parts/charts.mjs";

const PAGES = "pages";
let data;
let app;
let browser;
let readers;

before(async () => {
  data = await shop([], PAGES);
  data.run(["token", "publish", "shop.lobster", "anna"]);
  [app, browser, readers] = await Promise.all([web(data), chrome(), port(data.dir, PAGES)]);
});
after(end);

async function signIn(name) {
  const page = await browser.open(app.found, await browser.newContext());
  await page.send("Page.bringToFront");
  await page.signIn(name);
  await page.wait(".grid-row:not(.waiting)");
  return page;
}

const press = (page, text, inside = "body") => page.run((text, inside) => {
  [...document.querySelectorAll(`${inside} button`)].find((one) => one.textContent === text).click();
}, text, inside);

const select = async (page, control, text) => {
  await page.run((name, text) => {
    const box = document.querySelector(`[data-control="${name}"]`);
    box.value = text;
    box.dispatchEvent(new Event("change"));
  }, control, text);
  await page.wait(".plotting:not([aria-busy])");
};

const read = async (id) => {
  const answer = await fetch(`http://${readers.found.address}/${id}`);
  return { status: answer.status, text: await answer.text() };
};

test("a person publishes a chart, sees it in the list, and stops it", async () => {
  const page = await signIn("anna");
  await showPlot(page, "orders");
  await select(page, "By", "status");
  await page.click('[title="Export this chart"]');
  await page.wait('.share [data-name="view"]');
  await page.click('.share [data-name="view"]');
  await page.wait(".frame-form");
  await page.type(".frame-form input[type=text]", "Orders <b>now</b>");
  await press(page, "See what goes out", ".frame-form");
  await page.wait(".goes-out:not([hidden]) td");
  assert.equal(await page.run(() => document.querySelector(".goes-out .main").disabled), false);
  // Another setting needs another look.
  await page.run(() => {
    const [refresh] = document.querySelectorAll(".frame-form select");
    refresh.value = "1";
    refresh.dispatchEvent(new Event("input", { bubbles: true }));
    document.querySelector(".frame-form > .choice input").click();
  });
  assert.equal(await page.run(() => document.querySelector(".goes-out").hidden), true);
  await press(page, "See what goes out", ".frame-form");
  await page.wait(".goes-out:not([hidden]) .choice");
  assert.equal(await page.run(() => document.querySelector(".goes-out .main").disabled), true, "all digits each minute need a yes");
  await page.click(".goes-out .choice input");
  await press(page, "Publish", ".goes-out");
  await page.wait(".share .copy .code");
  const link = await page.text(".share .copy .code");
  assert.match(link, /^https:\/\/views\.example\.com\/[0-9a-f]{32}$/);
  const id = link.slice(-32);

  await press(page, "Open the live views");
  await page.wait('.views [data-state="shown"]');
  assert.equal(await page.text(".views h2"), "Orders <b>now</b>");
  assert.match(await page.text(".views .note"), /^Every minute · numbers from .* · published by anna · with the digits of the chart$/);
  const shown = await read(id);
  assert.equal(shown.status, 200);
  assert.ok(shown.text.includes("Orders &lt;b&gt;now&lt;/b&gt;"));

  // Another person sees the list, and cannot change it.
  const other = await signIn("bo");
  await other.click("#views");
  await other.wait(".views h2");
  assert.equal(await other.run(() => document.querySelectorAll(".views .tools button:not([hidden])").length), 1);
  const refused = await other.run(async (id) => {
    const { call } = await import("/session.js");
    return call("/api/views-change", { act: "stop", id }).then(() => 200, (error) => error.status);
  }, id);
  assert.equal(refused, 403);
  const limited = await browser.open(app.found, await browser.newContext());
  await limited.signIn("cleo");
  await limited.wait(".grid-row:not(.waiting)");
  assert.equal(await limited.run(() => document.querySelector("#views").hidden), true);

  await press(page, "Stop", ".views");
  await page.wait("dialog .main");
  await press(page, "Stop", "dialog");
  await page.wait('.views [data-state="stopped"]');
  assert.ok((await read(id)).text.includes("not available"));
  await expect(page, () => document.querySelectorAll("dialog").length, 0);
});
