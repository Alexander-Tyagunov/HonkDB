// Tests of the form for records, in Chrome and with the real programs. See security.mjs.

import assert from "node:assert/strict";
import { after, afterEach, before, test } from "node:test";

import { chrome, end, shop, sleep, web } from "./chrome.mjs";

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

async function signIn(name) {
  const page = await browser.open(app.found, await browser.newContext());
  pages.add(page);
  await page.send("Page.bringToFront");
  await page.signIn(name);
  await page.wait('[aria-label="Records of customers"] .grid-row:not(.waiting)');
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

const press = (page, place, text) => page.run((place, text) => {
  [...document.querySelectorAll(`${place} button`)].find((one) => one.textContent === text).click();
}, place, text);

/** Makes a record without the form, and opens it. */
async function openNew(page, record) {
  const id = await write(page, { op: "insert", collection: "customers", record });
  await page.run((id) => {
    document.querySelector("#filter").value = `id = ${id}`;
    document.querySelector("#filter").form.requestSubmit();
  }, id);
  await expect(page, () => document.querySelector("#count").textContent, "1 record");
  await page.wait(".grid-row:not(.waiting)");
  await page.run(() => document.querySelector(".grid-row > div").click());
  await page.wait("#edit");
  await page.click("#edit");
  await page.wait("#save");
  return id;
}

const write = (page, change) => page.run(async (change) => {
  const { call } = await import("/session.js");
  return (await call("/api/write", { changes: [change] })).inserted_ids?.[0];
}, change);

const read = (page, id) => page.run(async (id) => {
  const { call } = await import("/session.js");
  const query = "customers | where id = $id | select name, email, country";
  return (await call("/api/query", { query, params: { id: { type: "int", value: String(id) } } })).rows[0]?.join("|") ?? null;
}, id);

test("WEB-15: a person adds a record, and its values stay texts", async () => {
  const page = await signIn("anna");
  const hostile = "<img src=x onerror=window.attacked=1>";
  await page.click("#add");
  await page.wait("#field-name");
  await page.type("#field-name", hostile);
  await page.type("#field-email", "new@edit.test");
  await page.type("#field-country", "FR");
  assert.equal(await page.run(async () => [...(await import("/ui.js")).unsaved].join()), "A new record in customers");
  await page.click("#save");
  await page.wait("#edit");
  assert.ok((await page.text(".panel")).includes(hostile));
  assert.equal(await page.run(() => document.querySelectorAll(".panel img").length), 0);
  assert.equal(await page.run(() => window.attacked), undefined);
  assert.equal(await page.run(async () => (await import("/ui.js")).unsaved.size), 0);
});

test("a save never replaces the change of another person without a question", async () => {
  const page = await signIn("anna");
  const id = await openNew(page, { name: "Ada", email: "ada@edit.test", country: "DE" });
  await page.type("#field-name", "Ada of anna");
  // Another person changes the same field and another one.
  await write(page, { op: "update", collection: "customers", id, record: { name: "Ada of cleo", country: "ES" } });
  await page.click("#save");
  await page.wait(".conflict:not([hidden]) button");
  assert.equal(await read(page, id), "Ada of cleo|ada@edit.test|ES");
  const text = await page.text(".edit");
  for (const part of ["Ada of cleo", "Ada of anna", "Nothing was saved"]) assert.ok(text.includes(part), part);
  assert.equal(await page.run(() => document.querySelector("#field-country").value), "ES");
  // The person must choose first.
  assert.equal(await page.run(() => document.querySelector("#save").disabled), true);
  await press(page, ".conflict", "Keep mine");
  await page.click("#save");
  await page.wait("#edit");
  assert.equal(await read(page, id), "Ada of anna|ada@edit.test|ES");
});

test("a deletion asks first, and also sees the change of another person", async () => {
  const page = await signIn("anna");
  const id = await openNew(page, { name: "Ben", email: "ben@edit.test", country: "DE" });
  await write(page, { op: "update", collection: "customers", id, record: { country: "PT" } });
  await page.click("#delete");
  await page.wait("dialog.ask");
  assert.equal(await read(page, id), "Ben|ben@edit.test|PT");
  assert.doesNotMatch(await page.text("dialog"), /can have changed/);
  await press(page, "dialog", "Delete");
  await page.wait("dialog .problem:not([hidden])");
  assert.equal(await read(page, id), "Ben|ben@edit.test|PT");
  await press(page, "dialog", "Cancel");
  await expect(page, () => document.querySelector("dialog") === null, true);
  await page.click("#delete");
  await page.wait("dialog.ask");
  await press(page, "dialog", "Delete");
  await expect(page, () => document.querySelector(".panel").hidden, true);
  assert.equal(await read(page, id), null);
});

test("a record without a field to compare can be deleted, and the question says what is not checked", async () => {
  const page = await signIn("anna");
  const id = await page.run(async () => {
    const { call } = await import("/session.js");
    const fields = [{ name: "data", type: "json" }, { name: "scan", type: "file" }];
    const answer = await call("/api/write", { changes: [
      { op: "create_collection", collection: "papers", fields },
      { op: "insert", collection: "papers", record: { data: { page: 1 } } },
    ] });
    return answer.inserted_ids[0];
  });
  await page.reload();
  await page.wait('[data-collection="papers"]');
  await page.click('[data-collection="papers"]');
  await page.wait('[aria-label="Records of papers"] .grid-row:not(.waiting)');
  await page.run(() => document.querySelector(".grid-row > div").click());
  await page.wait("#edit");
  await page.click("#edit");
  await page.wait("#delete");
  await page.run(() => {
    const { fetch } = window;
    window.writes = [];
    window.fetch = (path, options) => {
      if (path === "/api/write") window.writes.push(JSON.parse(options.body).changes[0]);
      return fetch(path, options);
    };
  });
  // There is nothing to save, also not with the Enter key.
  assert.equal(await page.run(() => document.querySelector("#save").disabled), true);
  await page.run(() => document.querySelector(".edit").dispatchEvent(new Event("submit", { cancelable: true })));
  await page.click("#delete");
  await page.wait("dialog.ask");
  assert.match(await page.text("dialog"), /can have changed since you opened it/);
  await press(page, "dialog", "Delete");
  await expect(page, () => document.querySelector("dialog .problem:not([hidden])")?.textContent
    ?? document.querySelector(".panel").hidden, true);
  assert.deepEqual(await page.run(() => window.writes), [{ op: "delete", collection: "papers", id }]);
  const rows = await page.run(async () => {
    const { call } = await import("/session.js");
    return (await call("/api/query", { query: "papers | select id" })).rows.length;
  });
  assert.equal(rows, 0);
});

test("an edit does not get lost without a question", async () => {
  const page = await signIn("anna");
  await openNew(page, { name: "Cleo", email: "cleo@edit.test", country: "DE" });
  await page.type("#field-name", "Cleo Marsh");
  await page.click('[data-collection="orders"]');
  await page.wait("#leave");
  await press(page, "#leave", "Stay here");
  assert.equal(await page.run(() => document.querySelector("#field-name").value), "Cleo Marsh");
  await page.click("#sign-out");
  await page.wait("#leave");
  await press(page, "#leave", "Stay here");
  // When the session ends, the data must leave the page, and the page says what is gone.
  await page.run(async () => {
    const { call } = await import("/session.js");
    await call("/api/sign-out");
    await call("/api/me").catch(() => {});
  });
  await page.wait("#name");
  assert.match(await page.text("#error"), /^Your session ended\. Sign in again\. Some of your changes were not saved\.$/);
  assert.equal(await page.run(async () => (await import("/ui.js")).unsaved.size), 0);
});

test("WEB-09: the end of a session during a save says that the change can be saved", async () => {
  // Each step prepares a change, and returns its name and the button that sends it.
  const steps = [
    async (page) => {
      await page.click("#add");
      await page.wait("#field-name");
      await page.type("#field-name", "Eve");
      return ["A new record in customers", () => page.click("#save")];
    },
    async (page) => {
      const id = await openNew(page, { name: "Fay", email: `fay${Math.random()}@edit.test`, country: "DE" });
      await page.type("#field-name", "Fay Ito");
      return [`customers ${id}`, () => page.click("#save")];
    },
    async (page) => {
      const id = await openNew(page, { name: "Gil", email: `gil${Math.random()}@edit.test`, country: "DE" });
      await page.click("#delete");
      await page.wait("dialog.ask");
      return [`The deletion of customers ${id}`, () => press(page, "dialog", "Delete")];
    },
    async (page) => {
      await write(page, { op: "insert", collection: "customers", record: { name: "Hal", email: `hal${Math.random()}@edit.test` } });
      await press(page, "body", "History");
      await page.wait(".changes li[data-change]");
      const change = await page.run(() => document.querySelector(".changes li").dataset.change);
      await press(page, ".changes li:first-child", "Take back");
      await page.wait("dialog.ask");
      return [`The undo of change ${change}`, () => press(page, "dialog", "Take back")];
    },
  ];
  for (const step of steps) {
    // The answer comes after the end of the session, or an error comes before it, or a refusal.
    for (const kind of ["late", "unknown", "refused"]) {
      const page = await signIn("anna");
      const [name, send] = await step(page);
      await page.run((kind) => {
        const { fetch } = window;
        window.writes = 0;
        window.fetch = async (path, options) => {
          if (path !== "/api/write") return fetch(path, options);
          window.writes++;
          if (kind === "late") await new Promise((done) => (window.release = done));
          const error = { code: "internal", message: "No answer." };
          return new Response(JSON.stringify({ error }), { status: kind === "refused" ? 422 : 500 });
        };
      }, kind);
      await send();
      await expect(page, () => window.writes, 1);
      if (kind !== "late") await page.wait(".problem:not([hidden])");
      if (kind === "unknown") assert.match(await page.text(".problem:not([hidden])"), /can be saved/);
      await page.run(() => new BroadcastChannel("lobster-session").postMessage("expired"));
      await page.wait("#name");
      const text = await page.text("#error");
      const label = `Perhaps saved: ${name} (its save had no answer yet, so it can be saved).`;
      assert.equal(text.includes(label), kind !== "refused", `${name}, ${kind}: ${text}`);
      // An edit that the server refused is not saved. A deletion and an undo have no edit.
      const isEdit = /^(A new record|customers)/.test(name);
      assert.equal(text.includes(`Not saved: ${name}.`), kind === "refused" && isEdit, `${name}, ${kind}: ${text}`);
      // The late answer changes nothing on the next page.
      await page.run(() => window.release?.());
      await sleep(100);
      assert.equal(await page.run(async () => (await import("/ui.js")).unsaved.size), 0);
      assert.equal(await page.run(() => document.querySelectorAll("dialog, .workspace").length), 0);
    }
  }
});

test("a server that stops during a save leaves the change in the list of perhaps saved ones", async () => {
  const page = await signIn("anna");
  await openNew(page, { name: "Ida", email: "ida@edit.test", country: "DE" });
  await page.type("#field-name", "Ida Roth");
  await page.run(() => {
    const { fetch } = window;
    window.fetch = (path, options) => (path === "/api/write" ? Promise.reject(new TypeError("gone")) : fetch(path, options));
  });
  await page.click("#save");
  await page.wait("#lost[open]");
  assert.match(await page.text("#unanswered"), /customers \d+ \(its save had no answer yet/);
  assert.equal(await page.run(() => document.querySelector("#unsaved")), null);
});

test("a save without an answer does not go out again", async () => {
  const page = await signIn("anna");
  await openNew(page, { name: "Dan", email: "dan@edit.test", country: "DE" });
  await page.type("#field-name", "Dan Ito");
  await page.run(() => {
    const { fetch } = window;
    window.writes = 0;
    window.fetch = (path, options) => {
      if (path !== "/api/write") return fetch(path, options);
      window.writes++;
      return Promise.resolve(new Response('{"error":{"code":"internal","message":"No answer."}}', { status: 500 }));
    };
  });
  await page.click("#save");
  await page.wait(".edit .problem:not([hidden])");
  assert.match(await page.text(".edit .problem"), /the change can be saved/);
  await page.click("#save");
  assert.equal(await page.run(() => window.writes), 1);
});

test("WEB-17: a person who can only read gets no form", async () => {
  const page = await signIn("bo");
  assert.equal(await page.run(() => document.querySelector("#add")), null);
  await page.run(() => document.querySelector(".grid-row > div").click());
  await page.wait(".panel dl");
  assert.equal(await page.run(() => document.querySelector("#edit")), null);
  // The server decides, not the page.
  const status = await page.run(async () => {
    const { call } = await import("/session.js");
    const changes = [{ op: "delete", collection: "customers", id: 1, expected: { name: "x" } }];
    return call("/api/write", { changes }).then(() => 200, (error) => error.status);
  });
  assert.equal(status, 403);
});

test("a list with rows from different times says so", async () => {
  const page = await signIn("anna");
  await page.click('[data-collection="orders"]');
  await page.wait('[aria-label="Records of orders"] .grid-row:not(.waiting)');
  const go = async (part) => {
    await page.run((at) => {
      const grid = document.querySelector(".grid");
      grid.scrollTop = at * grid.scrollHeight;
    }, part);
    await expect(page, () => [...document.querySelectorAll(".grid-row")]
      .every((row) => row.firstChild.textContent === String(Number(row.dataset.index) + 1)), true);
    // The question about a change goes out after the rows came.
    await sleep(500);
  };
  const isHidden = () => document.querySelector(".stale").hidden;
  for (const part of [0.3, 0.6]) await go(part);
  assert.equal(await page.run(isHidden), true);
  await page.run(async () => {
    const { call } = await import("/session.js");
    const change = { op: "update", collection: "orders", id: "1", record: { note: "another" } };
    await call("/api/write", { changes: [change] });
  });
  assert.equal(await page.run(isHidden), true);
  await go(0.9);
  await expect(page, isHidden, false);
  await press(page, ".stale", "Load it again");
  await expect(page, isHidden, true);
  await go(0.2);
  assert.equal(await page.run(isHidden), true);
});
