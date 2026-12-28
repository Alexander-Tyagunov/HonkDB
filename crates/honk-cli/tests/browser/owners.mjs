// WEB-07, WEB-09, WEB-24: whose data a page has, who confirms its session, and what stays on the page when
// a step at the end of a session fails. See ends.mjs.

import assert from "node:assert/strict";
import { after, afterEach, before, test } from "node:test";

import { chrome, end, PASSWORD, shop, sleep, web } from "./chrome.mjs";
import { answer, CLOCKS, covered, edit, hold, isCovered, move, ROWS, until } from "./parts/covers.mjs";

/** This tab hears nothing from the other ones, as after a message that is lost. */
const DEAF = "window.BroadcastChannel = class { postMessage() {} };";
const VALUE = "a".repeat(64);
const OTHER = "b".repeat(64);

let data;
let app;
let browser;
const pages = new Set();

before(async () => {
  data = await shop();
  data.run(["web-account", "add", "shop.honk", "hugo", "--role", "write", "--from", "-"], PASSWORD);
  [app, browser] = await Promise.all([web(data), chrome()]);
});
after(end);
afterEach(async () => {
  for (const page of pages) await page.close().catch(() => {});
  pages.clear();
});

async function tab(context, source = "") {
  const page = await browser.open("about:blank", context);
  pages.add(page);
  await page.send("Page.addScriptToEvaluateOnNewDocument", { source: CLOCKS + source });
  await page.goto(app.found);
  return page;
}

async function signIn(source) {
  const context = await browser.newContext();
  const page = await tab(context, source);
  await page.signIn("anna");
  await page.wait(ROWS);
  return Object.assign(page, { context });
}

const count = (page, path) => page.requests.filter((url) => url.endsWith(path)).length;
const dataOf = (page) => page.run(() => document.querySelectorAll(".workspace, .grid-row, #who, dialog:not(#lost)").length);

/** Anna has data and an edit in the first tab. Then Hugo signs in at the second one, and the first tab
 * does not hear of it. */
async function twoPeople() {
  const first = await signIn(DEAF);
  await edit(first);
  const second = await tab(first.context);
  await second.wait("#who");
  await second.run(async (password) => {
    await (await import("/session.js")).signIn("hugo", password);
  }, PASSWORD);
  await second.reload();
  await until(async () => /hugo/.test(await second.text("#who")), "the page of Hugo");
  return [first, second];
}

/** The first tab goes on as a page of Hugo, and Hugo keeps the session and the key. */
async function belongsToHugo(first, second) {
  await until(async () => /Signed in as hugo/.test((await first.text("#who")) ?? ""), "the page of Hugo");
  assert.ok(!(await first.run(() => document.body.textContent)).includes("Lia"));
  await second.reload();
  await until(async () => /Signed in as hugo/.test((await second.text("#who")) ?? ""), "Hugo is still signed in");
  const saved = await second.run(async () => {
    const { call } = await import("/session.js");
    return (await call("/api/query", { query: 'customers | where name = "From Anna" | agg count()' })).rows[0][0];
  });
  assert.equal(Number(saved), 0, "nothing is saved in the name of Hugo");
}

const write = (page, minutes) => page.run(async (minutes) => {
  const { call } = await import("/session.js");
  window.moved.day += minutes * 60_000;
  const change = { op: "insert", collection: "customers", record: { name: "From Anna", email: "a@owners.test" } };
  return call("/api/write", { changes: [change] }).then(() => "saved", (error) => error.status);
}, minutes);

test("a yes for another session takes the data away", async () => {
  const [first, second] = await twoPeople();
  // Writes down if the data of Anna can be seen after the answer.
  await first.run(() => {
    window.leaks = 0;
    window.addEventListener("honk-other-tab", () => {
      const isHidden = document.documentElement.classList.contains("covered");
      if (document.querySelector(".workspace") && !isHidden) window.leaks++;
    }, true);
  });
  await move(first, { day: 61_000 });
  await belongsToHugo(first, second);
  assert.equal(await first.run(() => window.leaks), 0);
});

test("a write of one person never goes out for another one", async () => {
  // The proof of Anna is good for some minutes, and then the page needs a new one before the write.
  for (const [minutes, most] of [[0, 1], [14, 0]]) {
    const [first, second] = await twoPeople();
    const before = count(first, "/api/write");
    assert.equal(await write(first, minutes), 401);
    await belongsToHugo(first, second);
    assert.ok(count(first, "/api/write") - before <= most, "the page does not send the write again");
  }
});

/** Counts how often the page shows who Anna is. */
const SEES_ANNA = `window.leaks = 0;
  new MutationObserver(() => {
    if (/Signed in as anna/.test(document.body?.textContent)) window.leaks++;
  }).observe(document, { childList: true, subtree: true, characterData: true });`;

/** A new tab goes on with the session of Anna, and the answer for `path` waits. Returns the tab, and a
 * function that lets the answer go. */
async function starting(context, path) {
  const page = await browser.open("about:blank", context);
  pages.add(page);
  const held = [];
  let isFree = false;
  const go = (requestId) => page.send("Fetch.continueRequest", { requestId }).catch(() => {});
  page.paused = ({ requestId }) => (isFree ? go(requestId) : held.push(requestId));
  await page.send("Fetch.enable", { patterns: [{ urlPattern: `*${path}`, requestStage: "Response" }] });
  await page.send("Page.addScriptToEvaluateOnNewDocument", { source: CLOCKS + SEES_ANNA });
  await page.goto(app.found);
  await until(() => held.length, `the request for ${path}`);
  const free = async () => {
    isFree = true;
    await Promise.all(held.map(go));
  };
  return [page, free];
}

const signInAsHugo = (page) => page.run(async (password) => {
  await (await import("/session.js")).signIn("hugo", password);
}, PASSWORD);

const isHugo = (page, what) => until(async () => /Signed in as hugo/.test((await page.text("#who")) ?? ""), what);

test("a person who signs in while a page starts gets this page, and the last one does not", async () => {
  for (const path of ["/api/challenge", "/api/resume", "/api/me"]) {
    for (const where of ["the same tab", "another tab"]) {
      const what = `${path}, ${where}`;
      const first = await signIn();
      const [page, free] = await starting(first.context, path);
      // This channel is newer than the one of the page, so it gets each message after the page.
      await page.run(() => {
        window.channel = new BroadcastChannel("honk-session");
        window.channel.onmessage = ({ data }) => (window.isTold ||= data === "started");
      });
      await signInAsHugo(where === "the same tab" ? page : first);
      if (where !== "the same tab") await until(() => page.run(() => window.isTold), `the message: ${what}`);
      // The answer for Anna comes after the sign-in of Hugo.
      await free();
      await isHugo(page, `the page of Hugo: ${what}`);
      assert.equal(await page.run(() => window.leaks), 0, what);
      // The cookie, the key and the session value belong together, so a new start needs no password.
      await page.reload();
      await isHugo(page, `Hugo after a new start: ${what}`);
      for (const open of [first, page]) await open.close();
    }
  }
});

test("a sign-out in another tab while a page starts leads to the sign-in", async () => {
  for (const path of ["/api/challenge", "/api/resume", "/api/me"]) {
    const first = await signIn();
    const [page, free] = await starting(first.context, path);
    // The server did not end the session yet, so its answers would still bring Anna back.
    await first.run(() => new BroadcastChannel("honk-session").postMessage("left"));
    await page.wait("#name");
    await free();
    await sleep(300);
    assert.ok(await page.run(() => Boolean(document.querySelector("#name"))), path);
    assert.equal(await page.run(() => window.leaks), 0, path);
    for (const open of [first, page]) await open.close();
  }
});

const removeKey = (page) => page.run(() => new Promise((done) => {
  const request = indexedDB.deleteDatabase("honk");
  request.onsuccess = request.onerror = request.onblocked = done;
}));

test("a sign-in keeps its key when another tab starts or removes it at the same time", async () => {
  for (const what of ["starts", "removes the key"]) {
    const context = await browser.newContext();
    const page = await tab(context);
    await page.wait("#name");
    const held = [];
    page.paused = ({ requestId }) => held.push(requestId);
    await page.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/sign-in", requestStage: "Response" }] });
    const signed = page.signIn("hugo");
    await until(() => held.length, "the answer of the sign-in");
    const other = await tab(context);
    await other.wait("#name, #who");
    if (what !== "starts") await removeKey(other);
    await page.send("Fetch.continueRequest", { requestId: held[0] });
    await signed;
    await isHugo(page, `the page of Hugo: ${what}`);
    await page.send("Fetch.disable");
    await page.reload();
    await isHugo(page, `Hugo after a new start: ${what}`);
  }
});

/** A tab where `name` signs in, and the answer waits. Returns the tab, and a function that lets the answer go. */
async function entering(name) {
  const context = await browser.newContext();
  const page = Object.assign(await tab(context), { context });
  await page.wait("#name");
  const held = [];
  page.paused = ({ requestId }) => held.push(requestId);
  await page.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/sign-in", requestStage: "Response" }] });
  const signed = page.signIn(name);
  await until(() => held.length, "the answer of the sign-in");
  const free = async () => {
    await page.send("Fetch.continueRequest", { requestId: held[0] });
    await signed;
    await page.send("Fetch.disable");
  };
  return [page, free];
}

const tell = (page, message) => page.run((message) => new BroadcastChannel("honk-session").postMessage(message), message);

test("a sign-in goes on when another tab reports the end of the last session", async () => {
  for (const message of ["left", "ended", "expired"]) {
    const [page, free] = await entering("hugo");
    const other = await tab(page.context);
    await other.wait("#name, #who");
    await tell(other, message);
    await sleep(100);
    await free();
    await isHugo(page, `the page of Hugo: ${message}`);
    await page.reload();
    await isHugo(page, `Hugo after a new start: ${message}`);
  }
});

test("a session that ended during its sign-in shows no data, and a new start asks for a password", async () => {
  data.run(["web-account", "add", "shop.honk", "ida", "--role", "write", "--from", "-"], PASSWORD);
  const [page, free] = await entering("ida");
  const other = await tab(page.context);
  await other.wait("#name, #who");
  data.run(["web-account", "remove", "shop.honk", "ida"]);
  await tell(other, "ended");
  await sleep(100);
  await free();
  await until(async () => (await page.text("#error")) === "Your session ended. Sign in again.", "the reason");
  assert.equal(await dataOf(page), 0);
  assert.equal(await page.run(async () => (await indexedDB.databases()).length), 0, "the key is gone");
  await page.reload();
  await page.wait("#name");
});

test("a person who signs in at another tab during a sign-in has both tabs, and keeps the key", async () => {
  const [page, free] = await entering("hugo");
  const other = await tab(page.context);
  await other.wait("#name, #who");
  await other.run(async (password) => {
    await (await import("/session.js")).signIn("anna", password);
  }, PASSWORD);
  await free();
  const isAnna = (one, what) => until(async () => /Signed in as anna/.test((await one.text("#who")) ?? ""), what);
  await isAnna(page, "the page of Anna");
  // At once, so no later yes can have stored the key again.
  await page.reload();
  await isAnna(page, "Anna after a new start");
  await other.reload();
  await isAnna(other, "Anna in the other tab");
});

test("a sign-in without an answer about the session of the browser leaves the key of another person", async () => {
  for (const status of [429, 502]) {
    const [page, free] = await entering("hugo");
    const other = await tab(page.context);
    await other.wait("#name, #who");
    await other.run(async (password) => {
      await (await import("/session.js")).signIn("anna", password);
    }, PASSWORD);
    await page.run((status) => {
      const { fetch } = window;
      window.fetch = (path, options) => path === "/api/challenge"
        ? Promise.resolve(new Response("{}", { status })) : fetch(path, options);
    }, status);
    await free();
    await until(async () => (await page.text("#error"))?.trim(), `the message after ${status}`);
    assert.equal(await dataOf(page), 0);
    const isAnna = async (one) => /Signed in as anna/.test((await one.text("#who")) ?? "");
    for (const one of [page, other]) {
      await one.reload();
      await until(() => isAnna(one), `Anna after a new start: ${status}`);
    }
    await page.close();
    await other.close();
  }
});

test("a tab that starts without a session leaves the key of a sign-in in another tab", async () => {
  const context = await browser.newContext();
  const page = await tab(context);
  await page.wait("#name");
  const [other, free] = await starting(context, "/api/challenge");
  await page.signIn("hugo");
  await isHugo(page, "the page of Hugo");
  // This answer is from before the sign-in, and says that there is no session.
  await free();
  await other.wait("#name, #who");
  await page.reload();
  await isHugo(page, "Hugo after a new start");
});

test("a page renews its session and stores its key again when another program removed the key", async () => {
  const page = await signIn();
  await removeKey(page);
  const answer = await page.run(async () => {
    window.moved.day += 14 * 60_000;
    return Boolean(await (await import("/session.js")).call("/api/schema"));
  });
  assert.ok(answer);
  await until(() => page.run(async () => (await indexedDB.databases()).length === 1), "the key in the storage");
  await page.reload();
  await page.wait(ROWS);
});

test("no key comes back after a sign-out, in any tab", async () => {
  const first = await signIn();
  const second = await tab(first.context);
  await second.wait("#who");
  // The second tab got a yes, and is going to store its key again. That waits until after the sign-out.
  await second.run(() => {
    const { open } = IDBFactory.prototype;
    window.opens = 0;
    window.lateOnes = 0;
    const gate = new Promise((done) => (window.letGo = done));
    IDBFactory.prototype.open = function (...args) {
      window.opens++;
      const late = {};
      gate.then(() => {
        const real = open.apply(this, args);
        for (const name of ["onupgradeneeded", "onsuccess", "onerror"]) {
          real[name] = () => {
            late.result = real.result;
            late[name]?.();
            window.lateOnes++;
          };
        }
      });
      return late;
    };
  });
  await move(second, { day: 61_000 });
  await until(() => second.run(() => window.opens > 0), "the storing of the key");
  await first.click("#sign-out");
  await first.wait("#name");
  await second.wait("#name");
  await second.run(() => window.letGo());
  await until(() => second.run(() => window.lateOnes > 0), "the late storing");
  const isEmpty = (page) => page.run(async () => (await indexedDB.databases()).length === 0);
  for (const page of [first, second]) {
    await until(() => isEmpty(page), "the end of the late key");
    await page.reload();
    await page.wait("#name");
    assert.ok(await isEmpty(page));
  }
});

test("the page takes only a complete answer for a yes", async () => {
  const texts = ["{}", "null", "[]", "", "hello", '"text"', `{"challenge":"${VALUE}"}`, `{"session":"${VALUE}"}`,
    `{"challenge":"${VALUE}","session":"abc"}`, `{"challenge":["${VALUE}"],"session":"${VALUE}"}`,
    `{"challenge":"${VALUE}","session":"${VALUE.toUpperCase()}"}`];
  for (const text of texts) {
    const page = await signIn();
    await edit(page);
    const asked = await answer(page, "/api/challenge", 200, text);
    await move(page, { day: 61_000 });
    await page.wait("#lost[open]");
    assert.equal(await dataOf(page), 0, text);
    const all = await page.run(() => document.body.textContent);
    assert.match(all, /One change was not saved\./, text);
    assert.ok(!all.includes("Lia"), text);
    // Nothing more goes out, also when a script still asks.
    const before = page.requests.length;
    await page.run(async () => (await import("/session.js")).call("/api/me").catch(() => {}));
    await sleep(300);
    assert.deepEqual([asked.length, page.requests.length], [1, before], text);
    await page.close();
  }
});

test("a new proof needs a complete answer for the same session", async () => {
  const texts = ["{}", "null", `{"proof":"${VALUE}"}`, `{"proof":"${VALUE}","session":"${OTHER}"}`];
  for (const text of texts) {
    const page = await signIn();
    await answer(page, "/api/resume", 200, text);
    const before = count(page, "/api/describe");
    await page.run(async () => {
      window.moved.day += 14 * 60_000;
      await (await import("/session.js")).call("/api/describe").catch(() => {});
    });
    await page.wait("#lost[open]");
    assert.equal(await dataOf(page), 0, text);
    assert.equal(count(page, "/api/describe"), before, text);
    await page.close();
  }
});

test("a program that says yes to everything loses the page at the next check", async () => {
  const page = await signIn();
  await answer(page, "/api/*", 200, "{}");
  // Somebody works all the time. These answers must not count as a yes.
  const seconds = await page.run(async () => {
    const { call } = await import("/session.js");
    for (let i = 0; i < 20; i++) {
      if (document.querySelector("#lost")) return i * 10;
      window.moved.day += 10_000;
      await call("/api/describe").catch(() => {});
      await new Promise((done) => setTimeout(done, 250));
    }
    return Infinity;
  });
  assert.ok(seconds >= 60 && seconds <= 80, `${seconds} seconds`);
  assert.equal(await dataOf(page), 0);
});

test("a step that fails at the end of a session leaves no data", async () => {
  const failures = {
    place: async () => {
      const { Workspace } = await import("/workspace.js");
      Object.defineProperty(Workspace.prototype, "place", { get() { throw new Error("no place"); } });
    },
    stop: async () => {
      const { Workspace } = await import("/workspace.js");
      Workspace.prototype.stop = () => { throw new Error("no stop"); };
    },
    showModal: () => {
      HTMLDialogElement.prototype.showModal = () => { throw new Error("no window"); };
    },
  };
  const ends = {
    // The session of the server still goes on, so its answer would bring the data back.
    "the time is over": async (page) => {
      await hold(page);
      await move(page, { day: 31 * 60_000 });
    },
    "the server ends it": async (page) => {
      await answer(page, "/api/challenge", 401, '{"error":{"code":"x","message":"x"}}');
      await move(page, { day: 61_000 });
    },
    "another tab ends it": (page) => page.run(() => new BroadcastChannel("honk-session").postMessage("ended")),
    "another program answers": async (page) => {
      await answer(page, "/api/challenge", 421, "");
      await move(page, { day: 61_000 });
    },
  };
  for (const [step, fail] of Object.entries(failures)) {
    for (const [name, over] of Object.entries(ends)) {
      const page = await signIn();
      await edit(page);
      await page.run(fail);
      await over(page);
      await until(async () => (await dataOf(page)) === 0, `${name}, without ${step}: a page without data`);
      const all = await page.run(() => document.body.textContent);
      assert.ok(!/Lia|Signed in as/.test(all), `${name}, without ${step}: ${all}`);
      await page.close();
    }
  }
});

test("the data is hidden also when the window of the cover does not open", async () => {
  const page = await signIn();
  await edit(page);
  await answer(page, "/api/challenge", 503, '{"error":{"code":"x","message":"x"}}');
  await page.run(() => {
    HTMLDialogElement.prototype.showModal = () => { throw new Error("no window"); };
  });
  await move(page, { day: 71_000 });
  await until(() => page.run(() => document.documentElement.classList.contains("covered")), "hidden data");
  const visible = await page.run(() => [...document.querySelectorAll(".workspace, .workspace *")]
    .filter((one) => getComputedStyle(one).visibility !== "hidden").length);
  assert.equal(visible, 0);
  assert.equal((await page.run(() => document.body.innerText)).trim(), "");
});

/** A page of Anna. The browser says hidden from now on, and the page has the focus. */
async function away() {
  const page = await signIn();
  await page.run(() => {
    Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
    document.hasFocus = () => true;
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await covered(page);
  return page;
}

const pressKey = (page) => page.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Shift", code: "ShiftLeft" });

test("a hidden page covers itself again one minute after the last key", async () => {
  const uncovered = async (page) => until(async () => !(await isCovered(page)), "the data after a key");
  // In the second case, the steady clock stands still, as during a sleep on some systems.
  const cases = { "both clocks": (time) => ({ steady: time, day: time }), "the time of day": (time) => ({ day: time }) };
  for (const [name, by] of Object.entries(cases)) {
    const page = await away();
    await pressKey(page);
    await uncovered(page);
    await move(page, by(50_000));
    await sleep(400);
    assert.ok(!(await isCovered(page)), `${name}: a person can still read after 50 seconds`);
    // A new key starts the minute again.
    await pressKey(page);
    await sleep(200);
    const asked = count(page, "/api/challenge");
    await move(page, by(62_000));
    await until(() => count(page, "/api/challenge") > asked, "the question of this minute");
    await sleep(200);
    await move(page, by(105_000));
    await sleep(400);
    assert.ok(!(await isCovered(page)), `${name}: 55 seconds after the second key`);
    // The server says yes all the time, and that must not keep the data in view.
    await move(page, by(112_000));
    await covered(page);
    const before = count(page, "/api/challenge");
    await move(page, by(174_000));
    await until(() => count(page, "/api/challenge") > before, "a question");
    await sleep(400);
    assert.ok(await isCovered(page), `${name}: a yes does not uncover`);
    await pressKey(page);
    await uncovered(page);
    await page.close();
  }
  // Somebody set the time of day back, so nobody knows how old the key is.
  const back = await away();
  await pressKey(back);
  await uncovered(back);
  await move(back, { steady: 61_000 });
  await covered(back);
  // A visible page needs no key.
  const page = await signIn();
  await move(page, { steady: 65_000, day: 65_000 });
  await sleep(600);
  assert.ok(!(await isCovered(page)), "a visible page");
});

test("only a page that somebody sees or touches uncovers itself", async () => {
  for (const event of ["focus", "pointerdown", "keydown", "pageshow", "resume"]) {
    const page = await away();
    const before = count(page, "/api/challenge");
    await page.run((event) => {
      const target = event === "resume" ? document : window;
      target.dispatchEvent(event === "pageshow" ? new PageTransitionEvent(event, { persisted: true }) : new Event(event));
    }, event);
    await until(() => count(page, "/api/challenge") > before, `a question after ${event}`);
    await sleep(400);
    assert.ok(await isCovered(page), `${event} of a script does not uncover`);
    await page.close();
  }
  const real = {
    key: pressKey,
    button: (page) => page.send("Input.dispatchMouseEvent", { type: "mousePressed", x: 50, y: 50, button: "left", clickCount: 1 }),
  };
  for (const [name, press] of Object.entries(real)) {
    const page = await away();
    await press(page);
    await until(async () => !(await isCovered(page)), `the data after a real ${name}`);
    // The next time that the page goes away, an old key does not count.
    await page.run(() => document.dispatchEvent(new Event("visibilitychange")));
    await covered(page);
    await page.run(() => window.dispatchEvent(new Event("focus")));
    await sleep(400);
    assert.ok(await isCovered(page), `an old ${name} does not uncover`);
    await page.close();
  }
});
