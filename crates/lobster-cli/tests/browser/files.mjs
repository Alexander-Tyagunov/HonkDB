// Tests of the screens for import and export, in Chrome and with the real programs. See security.mjs.

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { after, afterEach, before, test } from "node:test";

import { chrome, end, PASSWORD, shop, sleep, web } from "./chrome.mjs";
import { remembers } from "./parts/memory.mjs";

let data;
let app;
let browser;
const pages = new Set();

before(async () => {
  data = await shop();
  [app, browser] = await Promise.all([web(data), chrome()]);
});
after(end);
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

/** Waits until a function in the page returns the expected value. */
async function expect(page, work, expected) {
  let found;
  for (let i = 0; i < 200; i++) {
    found = await page.run(work);
    if (found === expected) return;
    await sleep(25);
  }
  assert.equal(found, expected);
}

const press = (page, text) => page.run((name) => {
  [...document.querySelectorAll("button")].find((one) => one.textContent.startsWith(name)).click();
}, text);

/** Opens the import screen and gives it a file, as a drop does. */
async function bring(page, name, content) {
  await press(page, "Import a file");
  await page.wait(".drop");
  await page.run((name, content) => {
    const dataTransfer = new DataTransfer();
    dataTransfer.items.add(new File([content], name));
    document.querySelector(".drop").dispatchEvent(new DragEvent("drop", { dataTransfer, cancelable: true }));
  }, name, content);
}

const change = (page, selector, value) => page.run((selector, value) => {
  const input = document.querySelector(selector);
  input.value = value;
  input.dispatchEvent(new Event("change"));
}, selector, value);

const count = (page, query) => page.run(async (query) => {
  const { call } = await import("/session.js");
  return (await call("/api/query", { query })).rows.length;
}, query);

const isReady = () => document.querySelector("#import-check")?.disabled === false;

test("WEB-15, WEB-21: a person sees everything before an import saves it", async () => {
  const page = await signIn("anna");
  const hostile = "<img src=x onerror=window.attacked=1>";
  const query = `customers | where email = "0017@import.test"`;
  await bring(page, "customers.csv", `name,email,country\n${hostile},0017@import.test,DE\n`);
  await expect(page, isReady, true);
  assert.equal(await page.run(() => document.querySelector("#into").value), "customers");
  assert.ok((await page.text(".sheet-table table")).includes(hostile));
  assert.equal(await page.run(() => document.querySelectorAll(".import img, dialog img").length), 0);
  assert.equal(await count(page, query), 0);

  await page.click("#import-check");
  await page.wait("#import-save");
  assert.match(await page.text("dialog"), /1 record to customers/);
  assert.equal(await count(page, query), 0);
  await page.click("#import-save");
  await page.wait("#import-done");
  assert.equal(await count(page, query), 1);
  assert.equal(await page.run(() => window.attacked), undefined);
  // WEB-24: the edit is over, and nothing of the file is in the storage.
  assert.equal(await page.run(async () => (await import("/ui.js")).unsaved.size), 0);
  assert.equal(await page.run(() => localStorage.length + sessionStorage.length), 0);
});

test("codes keep their zeros, and a wrong step stops the import", async () => {
  const page = await signIn("anna");
  await bring(page, "parcels.csv", "code,weight\n0017,3\n0018,4\n");
  await expect(page, isReady, true);
  // The row with the names is not a record.
  assert.match(await page.text("#sheet-0"), /2 rows/);
  const cell =() => document.querySelector(".sheet-table td")?.textContent;
  await expect(page, cell, "0017");
  assert.equal(await page.run(() => document.querySelector("#type-code").value), "string");
  await press(page, "As in the file");
  assert.match(await page.text(".sheet-table > .note"), /The first 3 rows of the file/);
  await press(page, "After the steps");

  // An added step has the names of the example, so the person must change it first.
  await change(page, "#add-step", "rename");
  assert.equal(await page.run(isReady), false);
  await change(page, "#step-0", "rename nothing to other");
  await page.wait(".import .problem:not([hidden])");
  assert.equal(await page.run(isReady), false);
  await page.click('[title="Remove step 1"]');
  await expect(page, isReady, true);
  assert.equal(await page.run(() => document.querySelector(".import > .problem").hidden), true);
});

/** Selects a recipe. The page makes its file input only for the click, so the test answers that click. */
const useRecipe = (page, text) => page.run((text) => {
  const real = HTMLInputElement.prototype.click;
  HTMLInputElement.prototype.click = function click() {
    HTMLInputElement.prototype.click = real;
    const data = new DataTransfer();
    data.items.add(new File([text], "last.recipe"));
    this.files = data.files;
    this.dispatchEvent(new Event("change"));
  };
  document.querySelector("#recipe-use").click();
}, text);

test("a saved recipe gives the file of the next month the same steps", async () => {
  const page = await signIn("anna");
  await bring(page, "parcels.csv", "code,weight\n0017,3\n");
  await expect(page, isReady, true);
  await change(page, "#add-step", "rename");
  await change(page, "#step-0", "rename weight to grams");
  await expect(page, isReady, true);
  await page.run(() => {
    const make = URL.createObjectURL;
    // The rules of the page refuse to read the address of a download, so the test keeps its content.
    URL.createObjectURL = (content) => {
      window.recipe = content.text();
      return make(content);
    };
    HTMLAnchorElement.prototype.click = function click() {
      window.savedName = this.download;
    };
  });
  await page.click("#recipe-save");
  const recipe = await page.run(() => window.recipe);
  assert.equal(await page.run(() => window.savedName), "parcels.recipe");
  assert.match(recipe, /^rename weight to grams$/m);
  assert.match(recipe, /^into parcels\n$/m);

  await press(page, "Another file");
  await page.run(() => {
    const dataTransfer = new DataTransfer();
    dataTransfer.items.add(new File(["code,weight\n0018,4\n0019,5\n"], "february.csv"));
    document.querySelector(".drop").dispatchEvent(new DragEvent("drop", { dataTransfer, cancelable: true }));
  });
  await expect(page, () => document.querySelector("#into")?.value, "february");
  await expect(page, isReady, true);
  await useRecipe(page, recipe);
  await expect(page, () => document.querySelector("#into")?.value, "parcels");
  assert.equal(await page.run(() => document.querySelector("#step-0").value), "rename weight to grams");
  assert.match(await page.text(".sheet-table"), /grams/);
  assert.equal(await page.run(isReady), true);
});

test("WEB-15: a recipe that is wrong or for other tabs changes nothing", async () => {
  const page = await signIn("anna");
  await bring(page, "parcels.csv", "code,weight\n0017,3\n");
  await expect(page, isReady, true);
  const problem = () => !document.querySelector(".import > .problem").hidden && document.querySelector(".import > .problem").textContent;
  const cases = [
    ['tab "parcels"\ninto lost\n\ntab "more"\ninto more\n', /other tabs\. Nothing changed/],
    ["<img src=x onerror=window.attacked=1>\ninto parcels\n", /line 1|<img/],
    ["", /./],
    [`# ${"x".repeat(2 ** 20)}\ninto parcels\n`, /too large for a recipe/],
  ];
  for (const [text, expected] of cases) {
    await page.run(() => (document.querySelector(".import > .problem").hidden = true));
    await useRecipe(page, text);
    await expect(page, () => !document.querySelector(".import > .problem").hidden, true);
    assert.match(await page.run(problem), expected);
    assert.equal(await page.run(() => document.querySelector("#into").value), "parcels");
    assert.equal(await page.run(isReady), true);
  }
  assert.equal(await page.run(() => window.attacked), undefined);
  assert.equal(await page.run(() => document.querySelectorAll(".import img").length), 0);
});

test("a person with a role sees what the import cannot do, and goes on without it", async () => {
  const page = await signIn("anna");
  // The server decides this from the role, so a changed answer is sufficient for the page.
  await page.run(() => {
    const real = window.fetch;
    window.sent = [];
    window.fetch = async (path, options) => {
      const answer = await real(path, options);
      if (path !== "/api/import") return answer;
      const job = JSON.parse((await options.body.text()).split("\n")[0]);
      window.sent.push(job);
      const content = await answer.json();
      const has = (column) => !job.recipe?.includes(`drop ${column}`);
      const limit = (column, stops) => ({ text: `Your account cannot use ${column}.`, column, stops });
      for (const tab of content.tabs ?? []) {
        tab.limits = [...(has("id") ? [limit("id", true)] : []), ...(has("boss") ? [limit("boss", false)] : [])];
      }
      return new Response(JSON.stringify(content), { status: answer.status });
    };
  });
  await bring(page, "customers.csv", "id,name,email,boss\n7,Lia,lia@import.test,\n");
  await page.wait(".limit .problem");
  assert.match(await page.text(".limit"), /cannot use id/);
  assert.equal(await page.run(isReady), false);
  await press(page, "Leave out id");
  // The other limit is only a warning.
  await expect(page, isReady, true);
  assert.match(await page.text(".limit"), /cannot use boss/);
  await press(page, "Leave out boss");
  await expect(page, () => document.querySelectorAll(".limit").length, 0);
  await expect(page, isReady, true);
  const jobs = await page.run(() => window.sent);
  assert.ok(jobs.every(({ act }) => act === "look"));
  assert.match(jobs.at(-1).recipe, /drop id\ndrop boss/);
});

test("a save without an answer says that the data can be there", async () => {
  const page = await signIn("anna");
  await bring(page, "customers.csv", "name,email,country\nLia,lia@import.test,DE\n");
  await expect(page, isReady, true);
  await page.click("#import-check");
  await page.wait("#import-save");
  await page.run(() => {
    window.fetch = () => Promise.reject(new TypeError("no connection"));
  });
  await page.click("#import-save");
  await page.wait("#lost");
  assert.match(await page.text("#lost"), /The last change did not get an answer/);
  assert.match(await page.text("#unanswered"), /The import of customers.csv/);
});

/** Opens the question before the save, and answers the save in place of the server. Without an answer, it
 * never ends. */
async function askSave(page, answer) {
  await bring(page, "customers.csv", "name,email,country\nLia,lia@import.test,DE\n");
  await expect(page, isReady, true);
  await page.click("#import-check");
  await page.wait("#import-save");
  await page.run((answer) => {
    const { fetch } = window;
    window.saves = 0;
    window.fetch = async (path, options) => {
      const isSave = path === "/api/import" && (await options.body.slice(0, 200).text()).includes('"act":"save"');
      if (!isSave) return fetch(path, options);
      window.saves++;
      return answer ? new Response(JSON.stringify(answer.body), { status: answer.status }) : new Promise(() => {});
    };
  }, answer);
  await page.click("#import-save");
}

test("WEB-09: an import that stopped after its first step is not sent again", async () => {
  for (const [status, label] of [[409, /are saved, without its records/], [502, /are saved, and perhaps its records/]]) {
    const page = await signIn("anna");
    await askSave(page, { status, body: { error: { code: "half_saved", message: "The new collections are saved." } } });
    await page.wait("#import-half");
    // The browser removes a closed window a moment later.
    await expect(page, () => document.querySelectorAll("dialog, #import-save, #import-check").length, 0);
    const seen = await page.run(async () => ({
      text: document.querySelector("#import-half").textContent,
      saves: window.saves,
      unsaved: [...(await import("/ui.js")).unsaved].join(),
    }));
    assert.match(seen.text, /stopped after its first step.*The new collections are saved\./);
    assert.equal(seen.saves, 1);
    assert.match(seen.unsaved, label);
    await press(page, "Start again");
    await page.wait(".drop");
    assert.equal(await page.run(async () => (await import("/ui.js")).unsaved.size), 0);
  }
});

test("WEB-09: the end of a session during a save says that a part can be saved", async () => {
  const page = await signIn("anna");
  await askSave(page, null);
  await expect(page, () => window.saves, 1);
  await page.run(() => new BroadcastChannel("lobster-session").postMessage("ended"));
  await page.wait("#name");
  assert.match(await page.text("#error"), /Perhaps saved: The import of customers.csv \(its save had no answer yet, so all or a part of it can be saved\)/);
  assert.equal(await page.run(() => document.querySelectorAll("dialog, .workspace").length), 0);
});

test("WEB-23, WEB-26: an export asks first, and wants the password after some time", async () => {
  const page = await signIn("anna");
  const sent = await page.run(async () => {
    window.saved = [];
    HTMLAnchorElement.prototype.click = function () {
      window.saved.push(this.download);
    };
    const { fetch } = window;
    window.sent = [];
    window.isOld = true;
    window.fetch = async (path, options) => {
      if (!["/api/export", "/api/confirm"].includes(path)) return fetch(path, options);
      window.sent.push({ path, hasProof: options.headers["X-Lobster-Proof"].length > 20, body: options.body });
      if (path === "/api/confirm") window.isOld = false;
      else if (window.isOld) {
        const error = { code: "password_needed", message: "Enter your password again." };
        return new Response(JSON.stringify({ error }), { status: 403 });
      }
      return new Response("{}");
    };
    return window.sent.length;
  });
  assert.equal(sent, 0);
  await page.click('[aria-label="Export these records as a file"]');
  await page.wait("#export-name");
  // Nothing goes out before the answer to the question.
  assert.equal(await page.run(() => window.sent.length), 0);
  await change(page, "#export-kind", "csv");
  await page.click("dialog .main");
  await expect(page, () => document.querySelector("#export-password").offsetParent !== null, true);
  await page.type("#export-password", PASSWORD);
  await page.click("dialog .main");
  await expect(page, () => window.saved.length, 1);
  assert.deepEqual(await page.run(() => window.saved), ["customers.csv"]);
  const requests = await page.run(() => window.sent);
  assert.deepEqual(requests.map(({ path }) => path), ["/api/export", "/api/confirm", "/api/export"]);
  assert.ok(requests.every(({ hasProof }) => hasProof));
  assert.equal(JSON.parse(requests[2].body).query, "customers");
  await expect(page, () => document.querySelector("dialog") === null, true);
});

test("WEB-07: no row of an import stays in memory after a sign-out and another sign-in", async () => {
  const page = await signIn("anna");
  // The test gives the file by its path, so its text is in no command to the page.
  const secret = "kept-row-7719";
  const file = path.join(data.dir, "rows.csv");
  fs.writeFileSync(file, `name,email\n${secret},row@import.test\n`);
  await press(page, "Import a file");
  await page.wait("#file");
  const { root } = await page.send("DOM.getDocument");
  const { nodeId } = await page.send("DOM.querySelector", { nodeId: root.nodeId, selector: "#file" });
  await page.send("DOM.setFileInputFiles", { files: [file], nodeId });
  await expect(page, isReady, true);
  await page.send("DOM.disable");
  // A real press, which ends with only one of the two events.
  const [x, y] = await page.run(() => {
    const { left, top } = document.querySelector(".import").getBoundingClientRect();
    return [left + 5, top + 5];
  });
  for (const type of ["mousePressed", "mouseReleased"]) {
    await page.send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 });
  }
  assert.ok(await remembers(page, secret), "the row is in memory during the import");
  await press(page, "Sign out");
  await page.wait("#leave");
  await page.click("#leave footer button");
  await page.wait("#name");
  const isKept = { afterSignOut: await remembers(page, secret) };
  await page.signIn("bo");
  await page.wait(".grid-row:not(.waiting)");
  isKept.withAnotherPerson = await remembers(page, secret);
  assert.deepEqual(isKept, { afterSignOut: false, withAnotherPerson: false });
});
