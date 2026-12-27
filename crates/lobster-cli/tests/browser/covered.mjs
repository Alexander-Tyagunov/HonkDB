// WEB-24: the charts, the plots and their files while nobody confirms the session, and after its data
// left the page. See ends.mjs for the rest of the page.

import assert from "node:assert/strict";
import { after, afterEach, before, test } from "node:test";

import { chrome, end, shop, sleep, web } from "./chrome.mjs";
import {
  asTable, catchFiles, expect, in3d, isOpen, nothing, remains, saved, showCharts, showPlot, watchAddresses,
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
async function lose(page, message = /did not confirm your session/) {
  await answer(page, "/api/challenge", 503, NO_SERVER);
  await move(page, { steady: 6 * 60_000, day: 6 * 60_000 });
  await isEmpty(page, message);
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

/** The kinds of the exports that wait for the browser. */
const waiting = async () => [...(await import("/ui.js")).openExports.values()];

/** Starts to save a file, and holds it just before the window gets it. Returns what lets it go. */
async function holdFile(page, kind) {
  const held = [];
  if (kind === "png") {
    await page.run(() => {
      const make = HTMLCanvasElement.prototype.toBlob;
      HTMLCanvasElement.prototype.toBlob = function (done, ...rest) {
        make.call(this, (content) => (window.finish = () => done(content)), ...rest);
      };
    });
  } else {
    page.paused = ({ requestId }) => held.push(requestId);
    await page.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/plot", requestStage: "Response" }] });
  }
  await page.click(READY);
  await until(() => held.length || page.run(() => Boolean(window.finish)), "a file");
  return async () => {
    if (kind === "png") {
      await page.run(() => window.finish());
      return;
    }
    // The browser can forget a request that the page stopped.
    await page.send("Fetch.continueRequest", { requestId: held[0] }).catch(() => {});
    await page.send("Fetch.disable");
  };
}

test("a file that is ready behind the cover waits for the person", async () => {
  // The server makes the drawing, and the page paints the picture itself.
  for (const kind of ["svg", "png"]) {
    for (const isBack of [true, false]) {
      const page = await signIn();
      const [button] = await screens.plot(page);
      await page.click(button);
      await page.wait(READY);
      await page.click(`.share [data-name="${kind}"]`);
      const finish = await holdFile(page, kind);
      await turn(page, "hidden");
      await covered(page);
      await finish();
      await sleep(300);
      assert.equal(await page.run(() => window.files.length), 0, kind);
      await hidesCharts(page);
      if (isBack) {
        await turn(page, "visible");
        await shown(page);
        await expect(page, () => window.files.length, 1);
        await expect(page, () => document.querySelectorAll("dialog").length, 0);
      } else {
        await lose(page, /did not confirm your session.* One chart was not exported\. Export it again\.$/);
        await sleep(300);
        assert.deepEqual(await page.run(remains), nothing, kind);
        assert.deepEqual(await page.run(waiting), [], kind);
      }
      assert.deepEqual(page.console, []);
      await page.close();
      pages.delete(page);
    }
  }
});

test("a chart file goes out after a yes that is newer than the file", async () => {
  const page = await signIn();
  const [button] = await screens.plot(page);
  await page.click(button);
  await page.wait(READY);
  await page.click('.share [data-name="csv"]');
  const held = [];
  page.paused = ({ requestId }) => held.push(requestId);
  await page.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/challenge", requestStage: "Response" }] });
  await page.click(READY);
  await until(() => held.length, "a question about the session");
  await sleep(300);
  assert.deepEqual(await page.run(() => [window.files.length, window.addresses.size]), [0, 0]);
  assert.deepEqual(await page.run(waiting), ["chart"]);
  // The other kinds are there to look at, and do not change the file.
  await page.click('.share [data-name="svg"]');
  await page.send("Fetch.continueRequest", { requestId: held[0] });
  await expect(page, () => window.files.length, 1);
  assert.match(await page.run(() => window.files[0].name), /\.csv$/);
  await expect(page, () => document.querySelectorAll("dialog").length, 0);
  assert.deepEqual([await page.run(waiting), page.console], [[], []]);
});

test("the file for a live frame waits behind the cover, and its command comes with it", async () => {
  for (const isBack of [true, false]) {
    const page = await signIn();
    const [button] = await screens.plot(page);
    await asTable(page);
    await page.click(button);
    await page.wait(READY);
    await page.click('.share [data-name="frame"]');
    await page.wait(".frame-form");
    // The page hides before the server can confirm the session for this file.
    await page.run(() => {
      document.querySelector('.frame-form input[type="url"]').value = "https://shop.example";
      document.querySelector(".frame-form .main").click();
      Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await covered(page);
    await sleep(300);
    assert.equal(await page.run(() => window.files.length), 0);
    assert.equal(await page.run(() => document.querySelector(".frame-form pre")), null);
    if (isBack) {
      await turn(page, "visible");
      await shown(page);
      await expect(page, () => window.files.length, 1);
      const [name, command] = await page.run(() => [window.files[0].name, document.querySelector(".frame-form pre").textContent]);
      assert.match(name, /^lobster-frame-\d+\.json$/);
      assert.equal(`${command}.json`, `lobster frames publish ${name}`);
      assert.deepEqual(await page.run(waiting), []);
    } else {
      await lose(page, /did not confirm your session.* One chart was not exported\. Export it again\.$/);
      await sleep(300);
      assert.deepEqual(await page.run(remains), nothing);
    }
    assert.deepEqual(page.console, []);
    await page.close();
    pages.delete(page);
  }
});

test("Cancel and Escape stop an export before the next picture of the browser", async () => {
  for (const [name, open] of Object.entries(screens)) {
    for (const [kind, way] of [["png", "Cancel"], ["png", "Escape"], ["html", "Cancel"], ["html", "Escape"], ["csv", "Cancel"]]) {
      const page = await signIn();
      const [button] = await open(page);
      await page.click(button);
      await page.wait(READY);
      await page.click(`.share [data-name="${kind}"]`);
      const finish = await holdFile(page, kind);
      // The test looks in the same call, so the event of the closed window did not come yet.
      await page.run(() => {
        const dialog = document.querySelector(".share");
        const look = () => (window.left = [document.querySelectorAll("dialog").length, dialog.childElementCount]);
        const cancel = [...dialog.querySelectorAll("button")].find((one) => one.textContent === "Cancel");
        cancel.id = "cancel";
        cancel.addEventListener("click", look);
        dialog.addEventListener("cancel", look);
      });
      if (way === "Cancel") await page.click("#cancel");
      else {
        for (const type of ["keyDown", "keyUp"]) {
          await page.send("Input.dispatchKeyEvent", { type, key: way, code: way, windowsVirtualKeyCode: 27 });
        }
      }
      const about = `${name}, ${kind}, ${way}`;
      assert.deepEqual(await page.run(() => window.left), [0, 0], about);
      // The next export of the same chart does not save the file of the one before.
      await page.click(button);
      await finish();
      await page.wait(READY);
      await sleep(300);
      assert.deepEqual(await page.run(() => [window.files.length, window.addresses.size]), [0, 0], about);
      assert.equal(await page.run(() => document.querySelectorAll(".share").length), 1, about);
      assert.deepEqual(await page.run(waiting), [], about);
      assert.deepEqual(page.console, [], about);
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
