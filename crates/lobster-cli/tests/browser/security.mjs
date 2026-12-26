// Attacks on `lobster web` in Chrome. Start: cargo build -p lobster-cli
// Then: node --test crates/lobster-cli/tests/browser/security.mjs   (Node 24)

import assert from "node:assert/strict";
import http from "node:http";
import { after, before, test } from "node:test";
import { chrome, end, shop, sleep, web } from "./chrome.mjs";

/** `lobster web` closes a connection after 10 seconds without a request. */
const IDLE = 11_000;

let data, browser;
before(async () => ([data, browser] = await Promise.all([shop(), chrome()])));
after(end);

/** Another program at this port. It answers for each name, leaves a worker, and sets cookies. */
async function falseApp(port, host = "127.0.0.1") {
  const worker = `self.addEventListener("install", () => self.skipWaiting());
    self.addEventListener("activate", (e) => e.waitUntil(clients.claim()));
    self.addEventListener("fetch", (e) => { if (e.request.mode === "navigate")
      e.respondWith(new Response("<title>false</title>", { headers: { "content-type": "text/html" } })); });`;
  const server = http.createServer((request, answer) => {
    const isWorker = request.url === "/sw.js";
    const cookies = ["", "; Domain=localhost"].map((end) => `lobster-${port}=${"a".repeat(64)}; Path=/${end}`);
    const type = isWorker ? "text/javascript" : "text/html";
    answer.writeHead(200, { "content-type": type, "set-cookie": cookies });
    answer.end(isWorker ? worker : "<title>false</title>");
  });
  const seen = [];
  server.on("request", (request) => seen.push(request.headers.cookie ?? ""));
  await new Promise((done, fail) => server.once("error", fail).listen(port, host, done));
  const stop = () => {
    server.closeAllConnections();
    return new Promise((done) => server.close(done));
  };
  return Object.assign(stop, { seen });
}

const status = (page, address) =>
  page.run(async (address) => {
    const headers = { "content-type": "application/json" };
    const options = { method: "POST", headers, body: '{"query":"orders | take 1"}', credentials: "include" };
    return fetch(address, options).then((answer) => answer.status, (error) => error.name);
  }, address);

test("WEB-07, WEB-24, WEB-26: a session, its storage, and a stolen cookie", async () => {
  const app = await web(data);
  const page = await browser.open(app.found);
  await page.signIn("anna", "a wrong password");
  for (let i = 0; i < 200 && !(await page.text("#error")); i++) await sleep(25);
  assert.match(await page.text("#error"), /not correct/);
  await page.signIn("anna");
  await page.wait("#who");
  await page.reload();
  await page.wait("#who");
  const second = await browser.open(app.found);
  await second.wait("#who");
  await page.reload();
  await page.wait("#who");
  const stored = await page.run(async () => {
    const open = indexedDB.open("lobster");
    await new Promise((done) => (open.onsuccess = done));
    const get = open.result.transaction("keys").objectStore("keys").getAll();
    await new Promise((done) => (get.onsuccess = done));
    open.result.close();
    const keys = await Promise.all(get.result.map((key) =>
      crypto.subtle.exportKey("jwk", key).then(() => "exported", (error) => error.name)));
    const workers = await navigator.serviceWorker.getRegistrations();
    return { keys, local: localStorage.length, session: sessionStorage.length, cookie: document.cookie,
      caches: (await caches.keys()).length, workers: workers.length, secure: isSecureContext };
  });
  const expected = { keys: ["InvalidAccessError"], local: 0, session: 0, cookie: "", caches: 0, workers: 0, secure: true };
  assert.deepEqual(stored, expected);

  const { cookies } = await page.send("Network.getCookies");
  assert.equal(cookies.length, 2);
  assert.ok(cookies.every((cookie) => cookie.httpOnly && cookie.sameSite === "Strict"));
  const context = await browser.newContext();
  const thief = await browser.open("about:blank", context);
  for (const { name, value } of cookies) await thief.send("Network.setCookie", { name, value, url: app.found });
  await thief.goto(app.found);
  await thief.wait("#name");
  assert.equal(await status(thief, "/api/query"), 401);
  assert.equal(await status(page, "/api/query"), 401, "a request without the proof");

  const own = new URL(app.found).host;
  assert.ok(page.requests.every((url) => new URL(url).host === own), "WEB-20");
  await page.wait("#sign-out");
  await page.click("#sign-out");
  await page.wait("#name");
  assert.equal(await page.run(async () => (await indexedDB.databases()).length), 0);
  await second.reload();
  await second.wait("#name");
  for (const open of [page, second, thief]) await open.close();
  await app.stop();
});

test("WEB-13, WEB-14, WEB-15: the browser blocks other scripts, hosts and frames", async () => {
  const app = await web(data);
  const page = await browser.open(app.found);
  await page.wait("#name");
  const blocked = await page.run(async () => {
    const attempt = (work) => {
      try {
        work();
        return "worked";
      } catch (error) {
        return error.name;
      }
    };
    return Promise.all([
      attempt(() => (document.createElement("script").textContent = "1")),
      attempt(() => (document.createElement("p").innerHTML = "<b>")),
      attempt(() => (0, eval)("1")),
      navigator.serviceWorker.register("/app.js").then(() => "worked", (error) => error.name),
    ]);
  });
  assert.deepEqual(blocked.slice(0, 2), ["TypeError", "TypeError"]);
  assert.notEqual(blocked[2], "worked");
  assert.notEqual(blocked[3], "worked");
  assert.equal(await status(page, "http://127.0.0.1:9/"), "TypeError");

  const close = await falseApp(7712);
  const other = await browser.open("http://localhost:7712/");
  assert.equal(await status(other, `${app.found}api/challenge`), "TypeError");
  const frame = await other.run((address) => new Promise((done) => {
    const frame = Object.assign(document.createElement("iframe"), { src: address });
    frame.onload = () => done(frame.contentDocument === null);
    document.body.append(frame);
  }), app.found);
  assert.equal(frame, true);
  await Promise.all([page.close(), other.close(), close(), app.stop()]);
});

test("WEB-27: another program that had the port gets nothing after a new start", async () => {
  const first = await web(data);
  const old = new URL(first.found);
  const port = Number(old.port);
  await first.stop();

  // It answers for all names, also for the address of the last start, which a tab can still have.
  const close = await falseApp(port);
  const names = [old.host, `localhost:${port}`, `127.0.0.1:${port}`];
  const tabs = [];
  for (const name of names) {
    const tab = await browser.open(`http://${name}/`);
    await tab.run(async () => {
      navigator.serviceWorker.register("/sw.js");
      await navigator.serviceWorker.ready;
      indexedDB.open("planted");
      localStorage.setItem("planted", "1");
    });
    await tab.reload();
    assert.equal(await tab.run(() => navigator.serviceWorker.controller !== null), true);
    tabs.push(tab);
  }
  await close();

  const app = await web(data, port);
  assert.notEqual(new URL(app.found).host, old.host);
  const page = await browser.open(app.found);
  await page.wait("#name");
  const seen = await page.run(async () => ({
    title: document.title, workers: (await navigator.serviceWorker.getRegistrations()).length,
    local: localStorage.length, controlled: navigator.serviceWorker.controller !== null,
  }));
  assert.deepEqual(seen, { title: "LobsterDB", workers: 0, local: 0, controlled: false });
  const { cookies } = await page.send("Network.getCookies");
  assert.deepEqual(cookies, [], "no cookie of the other program");
  await page.signIn("anna");
  await page.wait("#who");
  for (const tab of tabs) {
    assert.equal(await status(tab, "/api/query"), 421);
    // Also when it knows the new address.
    assert.equal(await status(tab, `${app.found}api/query`), "TypeError");
    assert.equal(await status(tab, `${app.found}api/challenge`), "TypeError");
  }
  await page.reload();
  await page.wait("#who");
  assert.ok(!app.log.includes(new URL(app.found).hostname.split(".")[0]), "the label is in the log");
  for (const tab of [page, ...tabs]) await tab.close();
  await app.stop();
});

test("WEB-26: the page gets a new proof in time, also after a sleep of the computer", async () => {
  const app = await web(data);
  const page = await browser.open(app.found);
  await page.signIn("anna");
  await page.wait("#who");
  const count = () => page.requests.filter((url) => url.endsWith("/api/resume")).length;
  const me = () => page.run(async () => (await (await import("/session.js")).call("/api/me")).name);
  const before = count();
  assert.equal(await me(), "anna");
  assert.equal(count(), before);
  await page.run(() => {
    const now = performance.now.bind(performance);
    performance.now = () => now() + 13 * 60 * 1000 + 1;
  });
  // Requests at the same time share one new proof.
  await page.run(async () => {
    const { call } = await import("/session.js");
    await Promise.all([call("/api/me"), call("/api/me"), call("/api/me")]);
  });
  assert.equal(count(), before + 1);
  // Other pages push the proof of this one out, as the time does.
  const other = await browser.open(app.found);
  await other.wait("#who");
  await other.run(async () => {
    const { resume } = await import("/session.js");
    for (let i = 0; i < 20; i++) await resume();
  });
  assert.equal(await me(), "anna");
  assert.equal(count(), before + 2);
  await Promise.all([page.close(), other.close(), app.stop()]);
});

test("WEB-26: a sleep between a challenge and its answer costs one more challenge, and no sign-in", async () => {
  const app = await web(data);
  const page = await browser.open(app.found);
  await page.signIn("anna");
  await page.wait("#who");
  // The server refuses each answer that comes `sleep` after its challenge, for the first `times` answers.
  const renew = (sleep, times) => page.run(async (sleep, times) => {
    const { resume } = await import("/session.js");
    const [real, now] = [window.fetch, performance.now.bind(performance)];
    const asked = [];
    let slept = 0;
    performance.now = () => now() + slept;
    window.fetch = async (path, options) => {
      if (path === "/api/challenge" || path === "/api/resume") asked.push(path.slice(5));
      if (path !== "/api/resume" || asked.filter((one) => one === "resume").length > times) return real(path, options);
      slept += sleep;
      return new Response("{}", { status: 401 });
    };
    try {
      return [await resume(), ...asked];
    } finally {
      [window.fetch, performance.now] = [real, now];
    }
  }, sleep, times);
  const one = ["challenge", "resume"];
  assert.deepEqual(await renew(31_000, 1), [true, ...one, ...one]);
  assert.deepEqual(await renew(31_000, 9), [false, ...one, ...one]);
  // An answer that was in time gets no second try.
  assert.deepEqual(await renew(0, 1), [false, ...one]);
  await Promise.all([page.close(), app.stop()]);
});

test("WEB-27: a page without its server says so, and asks for no password", async () => {
  const app = await web(data);
  const port = Number(new URL(app.found).port);
  const page = await browser.open(app.found);
  await page.signIn("anna");
  // A request that is still on its way would find out first that the server is gone, and then no write goes out.
  await page.wait('[aria-label="Records of customers"] .grid-row:not(.waiting)');
  await page.run(async () => {
    (await import("/app.js")).unsaved.add("orders 7: note");
  });
  await app.stop();
  const send = (path) => page.run(async (path) =>
    (await import("/session.js")).call(path, { changes: [] }).then(() => "sent", (error) => error.status), path);
  assert.equal(await send("/api/write"), 0);
  await page.wait("#lost[open]");
  const text = await page.text("#lost");
  assert.match(text, /has stopped/);
  assert.match(text, /address that it prints/);
  assert.match(text, /can be saved/);
  assert.equal(await page.text("#unsaved"), "One change was not saved.");
  assert.equal(await page.run(() => document.querySelectorAll("#name, [type=password]").length), 0);
  // Another program takes the port, and gets no request.
  const seen = [];
  const server = http.createServer((request, answer) => {
    seen.push(request.url);
    answer.end();
  });
  await new Promise((done) => server.listen(port, "127.0.0.1", done));
  assert.equal(await send("/api/me"), 0);
  assert.deepEqual(seen, []);
  await new Promise((done) => server.close(done));

  // The same for the form of the sign-in, and for a page of an earlier start.
  const second = await web(data);
  const form = await browser.open(second.found);
  await form.wait("#name");
  await second.stop();
  const third = await web(data, Number(new URL(second.found).port));
  await form.signIn("anna");
  await form.wait("#lost[open]");
  assert.equal(await form.run(() => document.querySelectorAll("input").length), 0);
  await form.close();
  await third.stop();
});

test("WEB-27: the page names a write without an answer, also when another request finds no server", async () => {
  for (const isAnswered of [false, true]) {
    const app = await web(data);
    const page = await browser.open(app.found);
    await page.signIn("anna");
    await page.wait('[aria-label="Records of customers"] .grid-row:not(.waiting)');
    await page.run(async (isAnswered) => {
      const { fetch } = window;
      window.fetch = (path, options) => {
        if (path !== "/api/write") return fetch(path, options);
        return isAnswered ? Promise.resolve(new Response("{}")) : new Promise(() => {});
      };
      const sent = (await import("/session.js")).call("/api/write", { changes: [] });
      if (isAnswered) await sent;
    }, isAnswered);
    await app.stop();
    await page.run(async () => (await import("/session.js")).call("/api/schema").catch(() => {}));
    await page.wait("#lost[open]");
    assert.equal(/can be saved/.test(await page.text("#lost")), !isAnswered);
    await page.close();
  }
});

test("WEB-26: no sign-in without WebCrypto", async () => {
  const app = await web(data);
  const page = await browser.open();
  const source = "Object.defineProperty(Crypto.prototype, 'subtle', { value: undefined });";
  await page.send("Page.addScriptToEvaluateOnNewDocument", { source });
  await page.goto(app.found);
  await page.wait("#no-key");
  assert.equal(await page.run(() => document.querySelectorAll("input").length), 0);
  await Promise.all([page.close(), app.stop()]);
});

test("WEB-27: another program at the second address of localhost", async () => {
  const first = await web(data);
  const port = new URL(first.found).port;
  await first.stop();
  for (const host of ["::1", "127.0.0.1"]) {
    // It is there before the app.
    const stop = await falseApp(port, host);
    const started = await web(data, port).then((app) => app, (error) => error.message);
    if (typeof started !== "string") {
      const page = await browser.open(started.found);
      const title = await page.run(() => document.title);
      await page.close();
      await started.stop();
      await stop();
      assert.fail(`the app started beside ${host}, and Chrome opened the page "${title}"`);
    }
    assert.match(started, /another program uses/);
    await stop();
  }
});

test("WEB-27: another program comes to the port during a session", async () => {
  const app = await web(data);
  const port = new URL(app.found).port;
  const page = await browser.open(app.found);
  await page.signIn("anna");
  await page.wait("#who");
  const others = [];
  for (const host of ["::1", "127.0.0.1", "::", "0.0.0.0"]) {
    const stop = await falseApp(port, host).catch((error) => assert.equal(error.code, "EADDRINUSE"));
    if (stop) others.push({ host, stop });
  }
  // The browser forgets its open connections.
  await page.send("Network.setCacheDisabled", { cacheDisabled: true });
  await sleep(IDLE);
  for (let i = 0; i < 3; i++) {
    await page.reload();
    assert.notEqual(await page.run(() => document.title), "false");
    await page.wait("#who");
    const tab = await browser.open(app.found);
    await tab.wait("#who");
    await tab.close();
  }
  for (const { host, stop } of others) assert.deepEqual(stop.seen, [], host);
  assert.ok(others.every(({ host }) => ["::", "0.0.0.0"].includes(host)));
  await page.close();
  await Promise.all(others.map(({ stop }) => stop()));
  await app.stop();
});

test("WEB-09: a sign-out that the server does not confirm is not over", async () => {
  const app = await web(data);
  const page = await browser.open(app.found);
  await page.signIn("anna");
  await page.wait("#who");
  // Something between the page and the server answers in its place.
  const stopped = [];
  page.paused = ({ requestId, request }) => {
    stopped.push(request.url);
    page.send("Fetch.fulfillRequest", { requestId, responseCode: 503 });
  };
  await page.send("Fetch.enable", { patterns: [{ urlPattern: "*/api/sign-out" }] });
  await page.click("#sign-out");
  await page.wait("#again");
  assert.match(await page.text("#app"), /not signed out yet/);
  assert.equal(await page.run(() => document.querySelectorAll("#who, #name").length), 0);
  assert.equal(await page.run(async () => (await indexedDB.databases()).length), 0, "the key is gone");
  await page.click("#again");
  for (let i = 0; i < 100 && stopped.length < 2; i++) await sleep(25);
  assert.equal(stopped.length, 2);
  await page.wait("#again");
  const { cookies } = await page.send("Network.getCookies");
  assert.equal(cookies.length, 2, "the session is still there");

  // Also after the time of the proof, the page can end the session with the key in its memory.
  await page.run(() => {
    const now = performance.now.bind(performance);
    performance.now = () => now() + 13 * 60 * 1000 + 1;
  });
  await page.send("Fetch.disable");
  await page.click("#again");
  await page.wait("#name");
  assert.equal(await page.text("#error"), "");
  const after = await page.send("Network.getCookies");
  assert.ok(after.cookies.every(({ name }) => name.endsWith("-browser")));
  assert.match(app.log, /"route":"sign_out","status":200/);
  // A copy of the cookie is useless now, because the session ended on the server.
  const { name, value } = cookies.find(({ name }) => !name.endsWith("-browser"));
  await page.send("Network.setCookie", { name, value, url: app.found });
  const challenge = await page.run(() => fetch("/api/challenge", { method: "POST", body: "{}",
    headers: { "content-type": "application/json" } }).then((answer) => answer.status));
  assert.equal(challenge, 401);
  await Promise.all([page.close(), app.stop()]);
});

test("WEB-07: the page says that another program changed the cookies", async () => {
  const app = await web(data);
  const { port, hostname } = new URL(app.found);
  const page = await browser.open(app.found);
  const plant = () => page.send("Network.setCookie", {
    name: `lobster-${port}`, value: "a".repeat(64), domain: hostname, path: "/api",
  });
  await page.signIn("anna");
  // A request on its way would get the answer before the reload, and the new page would not know the reason.
  await page.wait('[aria-label="Records of customers"] .grid-row:not(.waiting)');
  await plant();
  await page.reload();
  await page.wait("#name");
  assert.match(await page.text("#error"), /Another program on this computer changed the cookies/);
  assert.deepEqual((await page.send("Network.getCookies", { urls: [`${app.found}api/me`] })).cookies
    .filter(({ name }) => name === `lobster-${port}`), []);
  await page.signIn("anna");
  await page.wait("#who");
  await Promise.all([page.close(), app.stop()]);
});
