// WEB-24: the charts, the plots and their files while nobody confirms the session, and after its data
// left the page. See ends.mjs for the rest of the page.

import assert from "node:assert/strict";
import { after, afterEach, before, test } from "node:test";

import { chrome, end, shop, sleep, web } from "./chrome.mjs";
import {
  catchFiles, expect, in3d, isOpen, nothing, remains, saved, showCharts, showPlot, watchAddresses,
} from "./parts/charts.mjs";
import { answer, CLOCKS, covered, isEmpty, move, shown, until } from "./parts/covers.mjs";

const EXPORT = '[title="Export this chart"]';
const READY = ".share footer .main:not([disabled])";
const NO_SERVER = '{"error":{"code":"x","message":"x"}}';

let app;
let browser;
const pages = new Set();

before(async () => {
  const data = await shop();
  [app, browser] = await Promise.all([web(data), chrome()]);
});
after(end);
afterEach(async () => {
  for (const page of pages) await page.close();
  pages.clear();
});

async function signIn() {
  const page = await browser.open("about:blank", await browser.newContext());
  pages.add(page);
  await page.send("Page.bringToFront");
  await page.send("Page.addScriptToEvaluateOnNewDocument", { source: CLOCKS });
  await page.goto(app.found);
  await page.signIn("anna");
  await page.wait(".grid-row:not(.waiting)");
  await watchAddresses(page);
  await catchFiles(page);
  return page;
}

/** Opens a screen with pictures. Returns the button for the export, and a place that shows its numbers
 * at the pointer. */
const screens = {
  charts: async (page) => {
    await showCharts(page, "orders");
    return [`.first ${EXPORT}`, ".first .chart"];
  },
  "3D": async (page) => {
    await showCharts(page, "orders");
    await in3d(page);
    await expect(page, isOpen, true);
    return [`.first ${EXPORT}`, null];
  },
  plot: async (page) => {
    await showPlot(page, "orders");
    return [`.plotting ${EXPORT}`, ".places > *"];
  },
};

/** The browser says that the page is `state` from now on. Chrome still draws it, as in the last moment
 * before a person leaves. */
const turn = (page, state) => page.run((state) => {
  Object.defineProperty(document, "visibilityState", { value: state, configurable: true });
  document.dispatchEvent(new Event("visibilitychange"));
}, state);

/** Nobody can see, find or hear anything of a chart, which is still behind the cover. */
async function hidesCharts(page) {
  const seen = await page.run(() => ({
    behind: document.querySelectorAll(".analysis").length,
    text: document.body.innerText.trim(),
    visible: [...document.querySelectorAll("body *")].filter((one) => !one.closest("#cover")
      && getComputedStyle(one).visibility !== "hidden").length,
    tip: document.querySelector(".tip")?.textContent ?? "",
    addresses: window.addresses.size,
  }));
  assert.deepEqual(seen, { behind: 1, text: "Checking your session", visible: 0, tip: "", addresses: 0 });
  const { nodes } = await page.send("Accessibility.getFullAXTree");
  const texts = nodes.filter(({ ignored }) => !ignored).map(({ name }) => name?.value).join(" ");
  assert.ok(!/orders|total|status|Export/i.test(texts), texts);
}

/** Nobody confirms the session for more than five minutes, so its data leaves the page. */
async function lose(page) {
  await answer(page, "/api/challenge", 503, NO_SERVER);
  await move(page, { steady: 6 * 60_000, day: 6 * 60_000 });
  await isEmpty(page, /did not confirm your session/);
}

test("the cover hides the charts, the numbers at the pointer and the window for an export", async () => {
  for (const [name, open] of Object.entries(screens)) {
    const page = await signIn();
    const [button, place] = await open(page);
    if (place) {
      const [x, y] = await page.run((place) => {
        const element = document.querySelector(place);
        element.scrollIntoView({ block: "center" });
        const box = element.getBoundingClientRect();
        return [box.x + box.width / 2, box.y + box.height / 2];
      }, place);
      await page.send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
      await expect(page, () => /\d/.test(document.querySelector(".tip")?.textContent), true);
      await turn(page, "hidden");
      await covered(page);
      await hidesCharts(page);
      await turn(page, "visible");
      await shown(page);
    }
    await page.click(button);
    await saved(page, "csv");
    assert.equal(await page.run(() => window.addresses.size), 1, name);
    await page.click(button);
    await page.wait(READY);
    await page.click('.share [data-name="html"]');
    await turn(page, "hidden");
    await covered(page);
    await hidesCharts(page);
    // The window and its choice are there again after the server confirmed the session.
    await turn(page, "visible");
    await shown(page);
    assert.equal(await page.run(() => document.querySelector('.share [aria-pressed="true"]').dataset.name), "html");
    assert.match((await saved(page, "html")).text, /default-src 'none'/);
    assert.deepEqual(page.console, [], name);
    await page.close();
    pages.delete(page);
  }
});

test("a file that is ready behind the cover waits for the person", async () => {
  // The server makes the drawing, and the page paints the picture itself.
  for (const kind of ["svg", "png"]) {
    for (const isBack of [true, false]) {
      const page = await signIn();
      const [button] = await screens.plot(page);
      await page.click(button);
      await page.wait(READY);
      await page.click(`.share [data-name="${kind}"]`);
      const held = [];
      page.paused = ({ requestId }) => held.push(requestId);
      if (kind === "svg") {
        await page.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/plot", requestStage: "Response" }] });
      } else {
        await page.run(() => {
          const make = HTMLCanvasElement.prototype.toBlob;
          HTMLCanvasElement.prototype.toBlob = function (done, ...rest) {
            make.call(this, (content) => (window.finish = () => done(content)), ...rest);
          };
        });
      }
      await page.click(READY);
      await until(() => held.length || page.run(() => Boolean(window.finish)), "a file");
      await turn(page, "hidden");
      await covered(page);
      if (kind === "svg") {
        await page.send("Fetch.continueRequest", { requestId: held[0] });
        await page.send("Fetch.disable");
      } else {
        await page.run(() => window.finish());
      }
      await sleep(300);
      assert.equal(await page.run(() => window.files.length), 0, kind);
      await hidesCharts(page);
      if (isBack) {
        await turn(page, "visible");
        await shown(page);
        await expect(page, () => window.files.length, 1);
        await expect(page, () => document.querySelectorAll("dialog").length, 0);
      } else {
        await lose(page);
        await sleep(300);
        assert.deepEqual(await page.run(remains), nothing, kind);
      }
      assert.deepEqual(page.console, []);
      await page.close();
      pages.delete(page);
    }
  }
});

test("without a confirmation, the charts and an open export leave the page", async () => {
  for (const [name, open] of Object.entries(screens)) {
    const page = await signIn();
    const [button] = await open(page);
    await page.click(button);
    await page.wait(READY);
    await page.run(() => (window.light = document.querySelector(".stage3d canvas")?.getContext("webgl2")));
    // The answer for the file comes after the data is gone.
    const held = [];
    page.paused = ({ requestId }) => held.push(requestId);
    await page.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/plot", requestStage: "Response" }] });
    await page.click('.share [data-name="html"]');
    await page.click(READY);
    await until(() => held.length, "the answer with the file");
    await turn(page, "hidden");
    await covered(page);
    await lose(page);
    await page.send("Fetch.continueRequest", { requestId: held[0] }).catch(() => {});
    await sleep(300);
    // An error of a screen that stops after its elements are gone would be in the console.
    assert.deepEqual([await page.run(remains), page.console], [nothing, []], name);
    assert.equal(await page.run(() => window.light?.isContextLost() ?? true), true, name);
    await page.close();
    pages.delete(page);
  }
});
