// Tests of the plots and of the chart files, in Chrome and with the real programs. The files stay in the
// page: a test reads them there and writes nothing to the disk.

import assert from "node:assert/strict";
import { after, afterEach, before, test } from "node:test";

import { allCharts, chrome, end, shop, sleep, web } from "./chrome.mjs";
import {
  catchFiles, expect, in3d, isOpen, nothing, remains, saved, show, showCharts, showPlot, watchAddresses,
} from "./parts/charts.mjs";

let app;
let browser;

before(async () => {
  const data = await shop();
  [app, browser] = await Promise.all([web(data), chrome()]);
});
after(end);

// A page that stays open after a failure can hide the next one, and a hidden page draws nothing.
const pages = new Set();
afterEach(async () => {
  for (const page of pages) await page.close();
  pages.clear();
});

async function signIn(name) {
  const page = await browser.open(app.found, await browser.newContext());
  pages.add(page);
  await page.send("Page.bringToFront");
  await page.signIn(name);
  await page.wait(".grid-row:not(.waiting)");
  return page;
}

/** Opens the page as anna, and waits for the records. */
async function open(collection) {
  const page = await signIn("anna");
  await show(page, collection);
  return page;
}

async function charts(collection) {
  const page = await signIn("anna");
  await showCharts(page, collection);
  return page;
}

async function plot(collection) {
  const page = await signIn("anna");
  await showPlot(page, collection);
  return page;
}

const select = async (page, control, i) => {
  await page.run((name, at) => {
    const box = document.querySelector(`[data-control="${name}"]`);
    box.selectedIndex = at;
    box.dispatchEvent(new Event("change"));
  }, control, i);
  await page.wait(".plotting:not([aria-busy])");
};

test("each kind of plot has a picture, numbers and a query", async () => {
  const page = await signIn("anna");
  // An order has only one number, so it has no points.
  for (const [collection, count] of [["items", 13], ["orders", 12]]) {
    await show(page, collection);
    await page.click(".stage > header .tabs button:nth-of-type(3)");
    await page.wait(".plotting:not([aria-busy]) .plot");
    const kinds = await page.run(() => document.querySelector('[data-control="Kind"]').length);
    assert.equal(kinds, count, collection);
    for (let i = 0; i < kinds; i++) {
      await select(page, "Kind", i);
      const found = await page.run(() => ({
        kind: document.querySelector('[data-control="Kind"]').value,
        marks: document.querySelectorAll(".plot [class^=mark-]").length,
        problem: document.querySelector(".plotting .problem:not([hidden])")?.textContent ?? "",
        stage: document.querySelector(".plot") ? "" : document.querySelector(".plot-stage").textContent,
      }));
      assert.ok(found.marks > 0 && !found.problem, `${collection}: ${JSON.stringify(found)}`);
    }
  }
  await page.click('[title="Show the numbers"]');
  await page.wait(".plotting .numbers tbody tr");
  await page.click('[title="Show the plot"]');
  await page.wait(".plot");
  await page.click('.plotting [title="Open as a query"]');
  await page.wait(".grid-row");
  assert.ok((await page.run(() => document.querySelector("#query").value)).startsWith("orders"));
  assert.deepEqual(page.console, []);
});

test("the pointer and the keyboard show the numbers of a plot", async () => {
  const page = await plot("orders");
  const [x, y] = await page.run(() => {
    const place = document.querySelector(".places > *");
    place.scrollIntoView({ block: "center" });
    const box = place.getBoundingClientRect();
    return [box.x + box.width / 2, box.y + box.height / 2];
  });
  await page.send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
  await expect(page, () => document.querySelector(".tip")?.hidden, false);
  await page.run(() => document.querySelector(".plot").focus());
  const arrow = { key: "ArrowRight", code: "ArrowRight", windowsVirtualKeyCode: 39 };
  await page.send("Input.dispatchKeyEvent", { type: "keyDown", ...arrow });
  await expect(page, () => /\d/.test(document.querySelector(".said").textContent), true);
});

test("a query result can become a plot", async () => {
  const page = await open("orders");
  await page.click(".side button:nth-of-type(2)");
  await page.wait("#query");
  await page.type("#query", "orders | where total > 100 | select status, total");
  await page.click('[title="Makes a plot from the result of this query."]');
  await page.wait(".plotting:not([aria-busy]) .plot");
  assert.equal(await page.text("#title"), "Plot of a query");
});

test("after the time of a session, a plot opens again without its query and its settings", async () => {
  const endSession = (page) => page.run(async () => {
    const { call } = await import("/session.js");
    // The server forgets the session, as after 30 minutes.
    await call("/api/sign-out");
    const now = Date.now;
    Date.now = () => now() + 31 * 60_000;
    await call("/api/me").catch(() => {});
  });
  const first = () => [...document.querySelectorAll(".controls select")].map(({ value }) => value).join();
  const page = await plot("orders");
  const usual = await page.run(first);
  await page.run(() => {
    const kind = document.querySelector(".controls select");
    kind.value = [...kind.options].find(({ value }) => value !== kind.value).value;
    kind.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await page.wait(".plotting:not([aria-busy])");
  assert.notEqual(await page.run(first), usual);
  await endSession(page);
  await page.signIn("anna");
  await page.wait(".plotting:not([aria-busy]) .plot");
  assert.equal(await page.run(first), usual);

  await page.click(".side button:nth-of-type(2)");
  await page.type("#query", "orders | where total > 100 | select status, total");
  await page.click('[title="Makes a plot from the result of this query."]');
  await page.wait(".plotting:not([aria-busy]) .plot");
  await endSession(page);
  await page.signIn("anna");
  await page.wait("#query");
  assert.equal(await page.run(() => document.querySelector("#query").value), "");
});

test("a table of numbers that opens while the data leaves the page stays empty", async () => {
  const page = await charts("orders");
  await page.run(() => {
    window.box = document.querySelector("details.numbers");
    window.box.open = true;
    dispatchEvent(new CustomEvent("lobster-signed-out", { detail: { error: {} } }));
  });
  await page.wait("#name");
  await sleep(100);
  assert.equal(await page.run(() => window.box.children.length), 0);
});

/** The page of a 3D view works alone, and loads nothing. */
async function worksAlone(html) {
  const page = await browser.open();
  pages.add(page);
  await page.send("Page.bringToFront");
  const { frameTree } = await page.send("Page.getFrameTree");
  await page.send("Page.setDocumentContent", { frameId: frameTree.frame.id, html });
  await expect(page, isOpen, true);
  assert.equal(await page.run(() => document.querySelector("#numbers").open), false);
  assert.ok(await page.run(() => document.querySelectorAll("#numbers td").length) > 3);
  assert.deepEqual(page.requests, []);
  assert.deepEqual(page.console, []);
}

test("all visuals have an export, and the page never opens a file", async () => {
  const page = await charts("orders");
  await catchFiles(page);
  await allCharts(page);
  // No chart is wider than its place, also next to the sidebar in a small window.
  await page.send("Emulation.setDeviceMetricsOverride", { width: 900, height: 700, deviceScaleFactor: 1, mobile: false });
  await expect(page, () => { const all = document.querySelector(".analysis"); return all.scrollWidth <= all.clientWidth; }, true);
  await page.send("Emulation.clearDeviceMetricsOverride");
  const [count, exports] = await page.run(() => (
    ["article", 'article [title="Export this chart"]'].map((name) => document.querySelectorAll(`.analysis ${name}`).length)));
  assert.equal(exports, count);
  for (let i = 0; i < count; i++) {
    await page.run((at) => document.querySelectorAll('[title="Export this chart"]')[at].click(), i);
    const file = await saved(page, "svg");
    assert.match(file.text, /^<svg /);
    assert.doesNotMatch(file.text, /<script|foreignObject|href/);
  }
  const ask = () => page.click('.first [title="Export this chart"]');
  await ask();
  const html = await saved(page, "html");
  assert.match(html.name, /\.html$/);
  assert.match(html.text, /default-src 'none'/);
  assert.doesNotMatch(html.text, /<script|127\.0\.0\.1|localhost|anna/);
  await ask();
  assert.equal((await saved(page, "csv")).type, "text/csv");
  await in3d(page);
  await expect(page, isOpen, true);
  await ask();
  const kinds = () => [...document.querySelectorAll(".share .tabs button")].map((one) => one.dataset.name);
  assert.deepEqual(await page.run(kinds), ["png", "html", "csv"]);
  const png = await saved(page, "png");
  assert.ok(png.type === "image/png" && png.size > 10_000, `${png.type} ${png.size}`);
  // The title is in the pixels above the view, and not in a text part of the file.
  const { parts, size, stage, inks } = await page.run(async () => {
    const { content } = window.files.at(-1);
    const bytes = new DataView(await content.arrayBuffer());
    const names = new Set();
    // After 8 bytes, each part has its length, its name, its data and a checksum.
    for (let at = 8; at < bytes.byteLength; at += bytes.getUint32(at) + 12) {
      names.add(String.fromCharCode(...[4, 5, 6, 7].map((i) => bytes.getUint8(at + i))));
    }
    const image = await createImageBitmap(content);
    const pen = new OffscreenCanvas(image.width, image.height).getContext("2d");
    pen.drawImage(image, 0, 0);
    const above = pen.getImageData(0, 0, image.width, Math.round(44 * devicePixelRatio)).data;
    const canvas = document.querySelector(".stage3d canvas");
    return { parts: [...names], size: [image.width, image.height], stage: [canvas.width, canvas.height],
      inks: new Set(new Uint32Array(above.buffer)).size };
  });
  for (const part of ["tEXt", "zTXt", "iTXt", "eXIf"]) assert.ok(!parts.includes(part), parts.join(" "));
  assert.ok(size[0] === stage[0] && size[1] > stage[1] && inks > 1, `${size} ${stage} ${inks}`);
  assert.equal(await page.run(() => document.querySelectorAll("iframe, object, embed").length), 0);
  await ask();
  await worksAlone((await saved(page, "html")).text);
  assert.deepEqual(page.console, []);
});

test("an automatic chart opens as the same plot", async () => {
  const page = await charts("orders");
  await allCharts(page);
  const names = ["article", 'article [title="Open as a plot"]'];
  const [count, plots] = await page.run((all) => (
    all.map((name) => document.querySelectorAll(`.analysis ${name}`).length)), names);
  assert.ok(plots > 3 && plots < count, `${plots} of ${count}`);
  // The dialog of each other chart says that there is no plot for it.
  for (let i = 0; i < count; i++) {
    const hasPlot = await page.run((at) => {
      const chart = document.querySelectorAll(".analysis article")[at];
      chart.querySelector('[title="Export this chart"]').click();
      return Boolean(chart.querySelector('[title="Open as a plot"]'));
    }, i);
    await page.wait(".share footer .main:not([disabled])");
    const isTold = await page.run(() => (
      [...document.querySelectorAll(".share .note:not([hidden])")].some((one) => one.textContent.startsWith("No kind of plot"))));
    assert.equal(isTold, !hasPlot, `chart ${i}`);
    await page.click(".share footer button");
    await expect(page, () => document.querySelectorAll("dialog").length, 0);
  }
  const kinds = new Set();
  const measure = await page.run(() => document.querySelector("#measure").value);
  assert.ok(measure);
  for (let i = 0; i < plots; i++) {
    await page.run((at) => document.querySelectorAll('.analysis [title="Open as a plot"]')[at].click(), i);
    await page.wait(".plotting:not([aria-busy]) .plot");
    const found = await page.run(() => Object.fromEntries(
      [...document.querySelectorAll("[data-control]")].map((box) => [box.dataset.control, box.value])));
    kinds.add(found.Kind);
    // A histogram always counts.
    if (found.Kind !== "Histogram") assert.deepEqual([found.Show, found.Of], ["sum", measure]);
    await page.click(".stage > header .tabs button:nth-of-type(2)");
    await page.wait(".first .chart");
    await allCharts(page);
  }
  assert.ok(kinds.size >= 4, [...kinds].join(", "));
  assert.deepEqual(page.console, []);
});

test("the automatic charts and their export have no signs that turn a text", async () => {
  const page = await charts("orders");
  const names = await page.run(async () => {
    const { orEmpty } = await import("/analysis.js");
    const { askChart, shownNumbers } = await import("/share.js");
    const bars = [{ name: "pa\u202eid", value: 3 }, { name: "open", value: 1 }];
    const chart = { kind: "bars", title: "Pa\u202eid is first", by: "status", value: "Number of records", bars };
    askChart(chart.title, shownNumbers(chart, "UTC"), new AbortController().signal);
    return ["pa\u202eid\u2066", "\u200f", "", "é".repeat(300)].map(orEmpty);
  });
  assert.deepEqual(names, ["paid", "Empty text", "Empty", `${"é".repeat(199)}…`]);
  await page.wait(".share footer .main:not([disabled])");
  const text = await page.run(() => document.querySelector(".share").textContent);
  assert.ok(text.includes("Paid is first") && !text.includes("\u202e"), text);
  assert.deepEqual(page.console, []);
});

test("numbers without a finite sum give no chart, and the page says so", async () => {
  const page = await charts("orders");
  const [fits, message, texts] = await page.run(async () => {
    const { Reader } = await import("/analysis.js");
    const { short } = await import("/numbers.js");
    const reader = new Reader("orders", [], {});
    const fits = [[1e308, 1], [1e308, 1e308], [1e308, -1e308]].map((numbers) => reader.fits(numbers));
    return [fits, reader.failure.message, [1.234e40, -1e308, 1.5e12].map(short)];
  });
  assert.deepEqual(fits, [true, false, false]);
  assert.match(message, /too large to draw/);
  assert.deepEqual(texts, ["1.23e40", "-1e308", "1,500B"]);
});

test("a sign-out in one tab removes the charts, the export and its files in another tab", async () => {
  const context = await browser.newContext();
  const [first, second] = [await browser.open(app.found, context), await browser.open(undefined, context)];
  pages.add(first).add(second);
  await first.signIn("anna");
  await first.wait("#sign-out");
  await second.goto(app.found);
  await second.send("Page.bringToFront");
  await second.wait(".grid-row:not(.waiting)");
  await show(second, "orders");
  await second.click(".stage > header .tabs button:nth-of-type(2)");
  await second.wait(".first .chart");
  await allCharts(second);
  await watchAddresses(second);
  await catchFiles(second);
  await in3d(second);
  await expect(second, isOpen, true);
  await second.click('.first [title="Export this chart"]');
  assert.ok((await saved(second, "csv")).size > 0);
  assert.equal(await second.run(() => window.addresses.size), 1);
  await second.click('.first [title="Export this chart"]');
  await second.wait(".share footer .main:not([disabled])");
  await first.click("#sign-out");
  await second.wait("#name");
  assert.deepEqual(await second.run(remains), { ...nothing, files: 1 });
});

/** Opens the export of a plot, with a file that the server makes. */
async function exporting(collection) {
  const page = await plot(collection);
  await page.click('.plotting [title="Export this chart"]');
  await page.wait(".share footer .main:not([disabled])");
  await page.click('.share [data-name="svg"]');
  return page;
}

test("a file has the numbers that the person saw, also when they change all the time", async () => {
  const page = await exporting("orders");
  await page.click('.share [data-name="csv"]');
  await page.click('.share input[value="exact"]');
  await catchFiles(page);
  // Each file for the numbers of an earlier answer comes too late.
  const sent = [];
  page.paused = ({ requestId, request }) => {
    const job = JSON.parse(request.postData);
    sent.push(job);
    const body = btoa(JSON.stringify({ error: { message: "The numbers changed.", code: "plot_changed" } }));
    const headers = [{ name: "Content-Type", value: "application/json" }];
    if (job.state) page.send("Fetch.fulfillRequest", { requestId, responseCode: 409, responseHeaders: headers, body });
    else page.send("Fetch.continueRequest", { requestId });
  };
  await page.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/plot", requestStage: "Request" }] });
  await page.click(".share footer .main");
  await expect(page, () => document.querySelector(".share .problem span")?.textContent, "The numbers changed.");
  assert.equal(await page.run(() => window.files.length), 0);
  await page.click(".share .problem button");
  await expect(page, () => document.querySelector(".share .problem").hidden, true);
  await page.wait(".share footer .main:not([disabled])");
  // The choices of the person are still there.
  assert.equal(await page.run(() => document.querySelector('.share [aria-pressed="true"]').dataset.name), "csv");
  assert.equal(await page.run(() => document.querySelector(".share input:checked").value), "exact");
  assert.equal((await saved(page, "csv")).type, "text/csv");
  // The file came with the new picture, so the save asks for nothing.
  assert.deepEqual(sent.map(({ file, is_new }) => [file, is_new]), [["exact", undefined], ["exact", true]]);
});

test("an answer after a sign-out is not drawn and not saved", async () => {
  // A plot, the window of the export, a file and a chart: the server answers each one after the sign-out.
  const tab = (i) => `.stage > header .tabs button:nth-of-type(${i})`;
  const cases = [
    [() => open("orders"), "*/api/plot", tab(3)],
    [() => plot("orders"), "*/api/plot", '.plotting [title="Export this chart"]'],
    [() => exporting("orders"), "*/api/plot", ".share footer .main"],
    [() => open("orders"), "*/api/query", tab(2)],
  ];
  for (const [start, path, button] of cases) {
    const page = await start();
    await watchAddresses(page);
    await catchFiles(page);
    const held = [];
    page.paused = ({ requestId }) => held.push(requestId);
    await page.send("Fetch.enable", { patterns: [{ urlPattern: path, requestStage: "Response" }] });
    await page.click(button);
    for (let i = 0; i < 200 && !held.length; i++) await sleep(25);
    assert.ok(held.length, button);
    await page.click("#sign-out");
    await page.wait("#name");
    // The page can have stopped the request, and then there is nothing to continue.
    for (const requestId of held) await page.send("Fetch.continueRequest", { requestId }).catch(() => {});
    await sleep(300);
    assert.deepEqual(await page.run(remains), nothing, button);
    assert.deepEqual(page.console, []);
  }
});

/** The requests for data. A new page also loads its pictures. */
const asked = (page) => page.requests.filter((url) => url.includes("/api/")).length;

test("charts and a plot that are gone send no later request", async () => {
  const tab = (page, i) => page.click(`.stage > header .tabs button:nth-of-type(${i})`);
  // The next request of each step waits for the answer to the first one.
  const steps = [
    // The records and the charts wait for the same columns, which no screen has read yet.
    ["*/api/query", async (page, isHeld) => {
      await page.click('[data-collection="orders"]');
      await isHeld();
      await tab(page, 2);
      await page.wait(".analysis");
    }],
    ["*/api/plot", async (page, isHeld) => {
      await tab(page, 3);
      await isHeld();
      // A new size of the window asks for another layout, which waits behind the first one.
      await page.send("Emulation.setDeviceMetricsOverride", { width: 700, height: 600, deviceScaleFactor: 1, mobile: false });
      await sleep(500);
    }],
  ];
  const ends = [
    async (page) => {
      await page.run(() => [...document.querySelectorAll(".side button")].find((one) => one.textContent === "History").click());
      await page.wait("[data-change]");
    },
    async (page) => {
      await page.run(() => document.querySelector("#sign-out").click());
      await page.wait("#name");
    },
  ];
  for (const [path, step] of steps) {
    for (const leave of ends) {
      const page = await signIn("anna");
      const held = [];
      page.paused = ({ requestId }) => held.push(requestId);
      await page.send("Fetch.enable", { patterns: [{ urlPattern: path, requestStage: "Response" }] });
      await step(page, async () => {
        for (let i = 0; i < 400 && !held.length; i++) await sleep(25);
      });
      assert.equal(held.length, 1, `${path}: the next requests wait for the first one`);
      await leave(page);
      const before = asked(page);
      await page.send("Fetch.continueRequest", { requestId: held[0] }).catch(() => {});
      await sleep(500);
      assert.equal(held.length, 1, path);
      assert.equal(asked(page), before, path);
      assert.equal(await page.run(() => document.querySelectorAll(".analysis, .plot, .stage3d, dialog").length), 0);
      assert.deepEqual(page.console, []);
      await page.close();
      pages.delete(page);
    }
  }
});

test("each file with values of single records says so before it is saved", async () => {
  const page = await plot("items");
  const warning = () => {
    const element = document.querySelector(".share .warning");
    return element.hidden ? null : element.textContent;
  };
  for (const [kind, isOfRecords] of [["Bars", false], ["Points", true]]) {
    await page.run((name) => {
      const control = document.querySelector('[data-control="Kind"]');
      control.value = [...control.options].find((option) => option.textContent === name).value;
      control.dispatchEvent(new Event("change"));
    }, kind);
    await page.wait(".plotting:not([aria-busy]) .plot");
    await expect(page, () => document.querySelector('[data-control="Kind"]').selectedOptions[0].textContent, kind);
    await page.click('.plotting [title="Export this chart"]');
    await page.wait(".share footer .main:not([disabled])");
    for (const file of ["png", "svg", "html", "csv"]) {
      await page.click(`.share [data-name="${file}"]`);
      const text = await page.run(warning);
      if (isOfRecords) assert.match(text, /^The file contains the values of [\d,]+ single records: /);
      else assert.equal(text, null);
    }
    await page.click(".share footer button");
    await expect(page, () => document.querySelectorAll("dialog").length, 0);
  }
});

test("a picture that is ready after a sign-out is not saved", async () => {
  const page = await plot("orders");
  await watchAddresses(page);
  await catchFiles(page);
  await page.run(() => {
    const make = HTMLCanvasElement.prototype.toBlob;
    HTMLCanvasElement.prototype.toBlob = function (done, ...rest) {
      make.call(this, (content) => (window.finish = () => done(content)), ...rest);
    };
  });
  await page.click('.plotting [title="Export this chart"]');
  await page.wait(".share footer .main:not([disabled])");
  await page.click(".share footer .main");
  await expect(page, () => typeof window.finish, "function");
  await page.click("#sign-out");
  await page.wait("#name");
  await page.run(() => window.finish());
  await sleep(200);
  assert.deepEqual(await page.run(remains), nothing);
});

test("a hidden page keeps nothing of a chart after the end of its session", async () => {
  for (const [tab, button] of [[2, '.first [title="Export this chart"]'], [3, '.plotting [title="Export this chart"]']]) {
    const context = await browser.newContext();
    const [front, page] = [await browser.open("about:blank", context), await browser.open(app.found, context)];
    pages.add(front).add(page);
    await page.send("Page.bringToFront");
    await page.signIn("anna");
    await page.wait(".grid-row:not(.waiting)");
    await show(page, "orders");
    await page.click(`.stage > header .tabs button:nth-of-type(${tab})`);
    await page.wait(tab === 2 ? ".first .chart" : ".plotting:not([aria-busy]) .plot");
    if (tab === 2) {
      await in3d(page);
      await expect(page, isOpen, true);
    }
    await watchAddresses(page);
    await catchFiles(page);
    await page.click(button);
    assert.ok((await saved(page, "png")).size > 0);
    await page.click(button);
    await page.wait(".share footer .main:not([disabled])");
    await page.send("Emulation.setFocusEmulationEnabled", { enabled: false });
    await front.send("Page.bringToFront");
    await expect(page, () => document.visibilityState, "hidden");
    // Nothing here can wait for a frame: the page must be empty before the event returns.
    await page.run(`() => { window.remains = ${remains}; }`);
    const left = await page.run(() => {
      const parts = document.querySelectorAll(".analysis, .stage3d, .plot, .share, .workspace canvas, .share canvas");
      window.parts = [...parts].map((part) => new WeakRef(part));
      window.light = document.querySelector(".stage3d canvas")?.getContext("webgl2");
      dispatchEvent(new CustomEvent("lobster-signed-out", { detail: { error: {} } }));
      const isLost = window.light?.isContextLost() ?? true;
      delete window.light;
      return { ...window.remains(), isLost };
    });
    assert.deepEqual(left, { ...nothing, files: 1, isLost: true });
    await page.wait("#name");
    assert.ok((await page.run(() => window.parts.length)) >= 3);
    // Without a frame, the browser itself can hold an element. Then nothing may be in it.
    const kept = () => window.parts.map((part) => part.deref())
      .filter((part) => part && (part.childNodes.length || part.width || part.matches(".stage3d, .plot"))).length;
    for (let i = 0; i < 20 && (await page.run(kept)); i++) {
      await page.send("HeapProfiler.collectGarbage");
      await sleep(100);
    }
    assert.equal(await page.run(kept), 0);
  }
});
