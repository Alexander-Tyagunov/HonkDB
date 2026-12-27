// What the tests of the charts share. The files stay in the page: a test reads them there and writes
// nothing to the disk.

import assert from "node:assert/strict";

import { allCharts, sleep } from "../chrome.mjs";

export async function show(page, collection) {
  await page.click(`[data-collection="${collection}"]`);
  await page.wait(`[aria-label="Records of ${collection}"] .grid-row:not(.waiting)`);
}

/** Waits until a function in the page returns the expected value. */
export async function expect(page, work, expected, tries = 200) {
  let found;
  for (let i = 0; i < tries; i++) {
    found = await page.run(work);
    if (found === expected) return;
    await sleep(25);
  }
  assert.equal(found, expected);
}

/** Opens the charts of a collection and waits until all of them are there. */
export async function showCharts(page, collection) {
  await show(page, collection);
  await page.click(".stage > header .tabs button:nth-of-type(2)");
  await page.wait(".first .chart");
  await allCharts(page);
  // A chart that is drawn for the first time hides the numbers at the pointer of all others.
  await expect(page, () => document.querySelectorAll("svg.chart:empty").length, 0);
}

export async function showPlot(page, collection) {
  await show(page, collection);
  await page.click(".stage > header .tabs button:nth-of-type(3)");
  await page.wait(".plotting:not([aria-busy]) .plot");
}

/** Selects the kind of plot that also has a live frame. */
export const asTable = async (page) => {
  await page.run(() => {
    const box = document.querySelector('[data-control="Kind"]');
    box.value = "Heatmap";
    box.dispatchEvent(new Event("change"));
  });
  await page.wait(".plotting:not([aria-busy]) .plot");
};

export const in3d = (page) => page.click(".first .tabs button:last-child");
/** The picture is complete when its texts are visible. */
export const isOpen = () => document.querySelector(".labels")?.style.opacity === "1";

/** Keeps the files that the page gives to the browser, and does not write them to the disk. */
export const catchFiles = (page) => page.run(() => {
  window.files = [];
  const make = URL.createObjectURL;
  URL.createObjectURL = (content) => {
    window.content = content;
    return make.call(URL, content);
  };
  HTMLAnchorElement.prototype.click = function () {
    window.files.push({ name: this.download, content: window.content });
  };
});

/** Saves one kind of file in the open window, and returns its name, its type and its text. */
export async function saved(page, kind) {
  const last = () => window.files.length;
  const count = await page.run(last);
  await page.click(`.share [data-name="${kind}"]`);
  await page.wait(".share footer .main:not([disabled])");
  await page.click(".share footer .main");
  // Chrome makes a PNG file in its idle time. When it has too little of it, the file takes 7 seconds.
  await expect(page, last, count + 1, 800);
  await expect(page, () => document.querySelectorAll("dialog").length, 0);
  return page.run(async () => {
    const { name, content } = window.files.at(-1);
    return { name, type: content.type, size: content.size, text: await content.text() };
  });
}

/** What a page can still show or give away: pictures, windows, numbers at the pointer and files. */
export const remains = () => ({
  data: document.querySelectorAll(".analysis, .plot, .stage3d, .labels, .share, dialog").length,
  tip: document.querySelector(".tip")?.textContent ?? "",
  files: window.files.length,
  addresses: window.addresses.size,
});
export const nothing = { data: 0, tip: "", files: 0, addresses: 0 };

/** Counts the addresses of files that the page did not remove yet. */
export const watchAddresses = (page) => page.run(() => {
  window.addresses = new Set();
  const [make, remove] = [URL.createObjectURL, URL.revokeObjectURL];
  URL.createObjectURL = (content) => {
    const address = make.call(URL, content);
    window.addresses.add(address);
    return address;
  };
  URL.revokeObjectURL = (address) => {
    window.addresses.delete(address);
    remove.call(URL, address);
  };
});
