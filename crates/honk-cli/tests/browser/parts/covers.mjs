// What the tests of a covered page share. See ends.mjs and owners.mjs.

import assert from "node:assert/strict";

export const ROWS = '[aria-label="Records of customers"] .grid-row:not(.waiting)';

/** The page has two clocks that a test can move, and looks at its session often. */
export const CLOCKS = `
  window.moved = { steady: 0, day: 0 };
  const [steady, day, every, limit] = [performance.now.bind(performance), Date.now, setInterval, AbortSignal.timeout.bind(AbortSignal)];
  performance.now = () => steady() + moved.steady;
  Date.now = () => day() + moved.day;
  window.setInterval = (work, time) => every(work, time === 5000 ? 100 : time);
  AbortSignal.timeout = (time) => limit(time === 5000 ? 400 : time);`;

export const move = (page, by) => page.run((by) => void Object.assign(window.moved, by), by);

export async function until(work, what, tries = 300) {
  for (let i = 0; i < tries; i++) {
    if (await work()) return;
    await new Promise((done) => setTimeout(done, 25));
  }
  throw new Error(`this does not come: ${what}`);
}

/** Holds the questions of the page about its session. */
export async function hold(page) {
  const held = [];
  page.paused = ({ requestId }) => held.push(requestId);
  await page.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/challenge", requestStage: "Response" }] });
  return held;
}

/** Answers the requests for `path` in place of the server. Returns the list of them. */
export async function answer(page, path, responseCode, text) {
  const asked = [];
  page.paused = ({ requestId, request }) => {
    asked.push(request.url);
    const body = Buffer.from(text).toString("base64");
    page.send("Fetch.fulfillRequest", { requestId, responseCode, body }).catch(() => {});
  };
  await page.send("Fetch.enable", { patterns: [{ urlPattern: `*${path}` }] });
  return asked;
}

const isCovered = (page) => page.run(() => Boolean(document.querySelector("#cover[open]")));
export const covered = (page) => until(() => isCovered(page), "the cover");
export const shown = (page) => until(async () => !(await isCovered(page)), "the page without its cover");
export { isCovered };

/** Nobody can see, hear, find or reach the data, which is still behind the cover. */
export async function hidesAll(page) {
  assert.ok(await page.run((rows) => document.querySelectorAll(rows).length, ROWS), "the data is behind the cover");
  const seen = await page.run(() => ({
    text: document.body.innerText,
    found: ["customers", "Signed in", "Lia"].filter((text) => window.find(text, false, false, true)),
    title: document.title,
    visible: [...document.querySelectorAll("body *")].filter((one) => !one.closest("#cover")
      && getComputedStyle(one).visibility !== "hidden").length,
    focus: document.activeElement === document.body || Boolean(document.activeElement.closest("#cover")),
  }));
  assert.match(seen.text.trim(), /^(Checking your session|The server does not confirm your session\. This page asks again\.)$/);
  assert.deepEqual({ ...seen, text: "" }, { text: "", found: [], title: "HonkDB", visible: 0, focus: true });
  const { nodes } = await page.send("Accessibility.getFullAXTree");
  const texts = nodes.filter(({ ignored }) => !ignored).map(({ name }) => name?.value).join(" ");
  assert.ok(!/customers|anna|Lia|email/.test(texts), texts);
}

/** The page has no data, and says why. */
export async function isEmpty(page, message) {
  await page.wait("#name, #again");
  const seen = await page.run(() => ({
    data: document.querySelectorAll(".workspace, .grid-row, table, dialog, #who, .tip").length,
    text: document.querySelector("#error").textContent,
    isCovered: document.documentElement.classList.contains("covered"),
  }));
  assert.deepEqual([seen.data, seen.isCovered], [0, false]);
  assert.match(seen.text, message);
}

/** Writes something that is not saved. */
export async function edit(page) {
  await page.run(() => (document.querySelector(".grid").scrollTop = 3000));
  await page.click("#add");
  await page.wait("#field-name");
  await page.type("#field-name", "Lia");
}

export async function hasEdit(page) {
  const kept = await page.run(() => ({
    text: document.querySelector("#field-name").value,
    focus: document.activeElement.id,
    scroll: document.querySelector(".grid").scrollTop,
  }));
  assert.deepEqual(kept, { text: "Lia", focus: "field-name", scroll: 3000 });
}
