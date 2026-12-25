// What the tests of the files in records share. See pictures.mjs and late-files.mjs.

import assert from "node:assert/strict";
import zlib from "node:zlib";

import { sleep } from "../chrome.mjs";

/** Waits until a function in the page returns the expected value. */
export async function expect(page, work, expected) {
  let found;
  for (let i = 0; i < 200; i++) {
    found = await page.run(work);
    if (found === expected) return;
    await sleep(25);
  }
  assert.equal(found, expected);
}

export const write = (page, change) => page.run(async (change) => {
  const { call } = await import("/session.js");
  return (await call("/api/write", { changes: [change] })).inserted_ids?.[0];
}, change);

/** Saves a file without the screen. `seen` is the file that is there now. */
export const put = (page, collection, id, name, content, seen = null) => page.run(async (place, name, content, seen) => {
  const { call } = await import("/session.js");
  const bytes = Uint8Array.from(atob(content), (sign) => sign.charCodeAt(0));
  await call("/api/file-change", new Blob([JSON.stringify({ place, name, seen }), "\n", bytes]));
}, { collection, id: String(id), field: "scan" }, name, Buffer.from(content).toString("base64"), seen);

export const rows = (page, query) => page.run(async (query) => {
  const { call } = await import("/session.js");
  return (await call("/api/query", { query })).rows;
}, query);

export const press = (page, text) => page.run((text) => {
  [...document.querySelectorAll("button")].find((one) => one.textContent === text).click();
}, text);

export const buttons = (page) => page.run(() => [...document.querySelectorAll(".file .tools button")].map((one) => one.textContent).join());

/** A small picture that a browser can show. */
export function png(...more) {
  const number = (value) => {
    const out = Buffer.alloc(4);
    out.writeUInt32BE(value);
    return out;
  };
  const chunk = (name, body) => {
    const content = Buffer.concat([Buffer.from(name), body]);
    return Buffer.concat([number(body.length), content, number(zlib.crc32(content))]);
  };
  const head = Buffer.concat([number(2), number(2), Buffer.from([8, 0, 0, 0, 0])]);
  return Buffer.concat([Buffer.from("89504e470d0a1a0a", "hex"), chunk("IHDR", head), ...more.map(([name, body]) => chunk(name, body)),
    chunk("IDAT", zlib.deflateSync(Buffer.alloc(6))), chunk("IEND", Buffer.alloc(0))]);
}

export const PLACE = ["eXIf", Buffer.from("49492a000800000001002588040001000000" + "1a000000" + "00000000" + "0100" + "020005000300000000000000", "hex")];

/** Selects a file in the input, as a person does. */
export const select = (page, input, name, content) => page.run((input, name, content) => {
  const dataTransfer = new DataTransfer();
  dataTransfer.items.add(new File([Uint8Array.from(atob(content), (sign) => sign.charCodeAt(0))], name));
  const place = document.querySelector(input);
  place.files = dataTransfer.files;
  place.dispatchEvent(new Event("change"));
}, input, name, Buffer.from(content).toString("base64"));

/** Opens the first record of a collection. */
export async function openFirst(page, collection) {
  await page.reload();
  await page.wait(`[data-collection="${collection}"]`);
  await page.click(`[data-collection="${collection}"]`);
  await page.wait(`[aria-label="Records of ${collection}"] .grid-row:not(.waiting)`);
  await watch(page);
  await page.run(() => document.querySelector(".grid-row > div").click());
  await page.wait(".file .tools");
}

/** Notes the addresses that the page makes, the requests for files and the downloads. */
export const watch = (page) => page.run(() => {
  const { createObjectURL } = URL;
  Object.assign(window, { made: [], asked: [], saved: [] });
  URL.createObjectURL = (content) => {
    const address = createObjectURL(content);
    window.made.push({ address, type: content.type });
    return address;
  };
  HTMLAnchorElement.prototype.click = function () {
    window.saved.push(this.download);
  };
  const { fetch } = window;
  window.fetch = (path, options) => {
    if (path.startsWith("/api/file")) window.asked.push(path);
    return window.instead?.(path, options) ?? fetch(path, options);
  };
});

/** Makes the only record of `papers`, with a file, and opens it. */
export async function openPaper(page, name, content) {
  for (const [id] of await rows(page, "papers | select id")) await write(page, { op: "delete", collection: "papers", id: String(id) });
  const id = await write(page, { op: "insert", collection: "papers", record: { title: "one" } });
  if (content) await put(page, "papers", id, name, content);
  await openFirst(page, "papers");
  return id;
}
