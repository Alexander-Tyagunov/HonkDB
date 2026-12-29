// Starts the programs and Chrome for a test. It uses only Node 24 and no library: Chrome has a
// protocol over a WebSocket. The profile of Chrome is new and goes away, so a test never sees
// the data of a person.

import { spawn, execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const CHROME = process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
export const HONK = path.resolve(import.meta.dirname, "../../../../target", process.env.BUILD ?? "debug", "honk");
export const PASSWORD = "test shop sentence 7";
export const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

// The environment of a developer can have secrets. The programs get only what they need.
const env = Object.fromEntries(["PATH", "HOME", "TMPDIR"].map((name) => [name, process.env[name] ?? ""]));

const sockets = [];

let cleaner;

/** Tells the cleaner about a program or a directory of this run. */
function tell(message) {
  // `detached`: Ctrl-C in a terminal does not end it together with the test.
  cleaner ??= spawn(process.execPath, [path.join(import.meta.dirname, "parts/cleaner.mjs")], {
    stdio: ["pipe", "ignore", "inherit"],
    detached: true,
    env,
  });
  cleaner.stdin.write(`${JSON.stringify(message)}\n`);
}

export function newDir() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "honk-browser-"));
  tell({ dir });
  return dir;
}

/** Starts a program, and waits until `find` finds something in its output. */
async function start(command, args, find, options = {}) {
  const child = spawn(command, args, { stdio: ["ignore", "pipe", "pipe"], env, ...options });
  tell({ start: child.pid });
  child.once("exit", () => cleaner.stdin.writable && tell({ stop: child.pid }));
  const program = { child, out: "", log: "" };
  child.stdout.on("data", (data) => (program.out += data));
  child.stderr.on("data", (data) => (program.log += data));
  program.stop = () =>
    new Promise((done) => {
      if (child.exitCode !== null || child.signalCode !== null) return done();
      child.once("exit", done);
      child.kill();
    });
  // 30 seconds: on a busy computer, Chrome starts slowly.
  for (let i = 0; i < 1200; i++) {
    const found = find(program);
    if (found) return Object.assign(program, { found });
    if (child.exitCode !== null) throw new Error(`${command} stopped: ${program.log}`);
    await sleep(25);
  }
  throw new Error(`${command} is not ready: ${program.log}`);
}

/** Makes a database with example data and three people, one of them with a role of the database, and starts `honk serve`.
 * `more` has more people: a name, a role, and the rule of a role that is not there yet. With `views`, the server puts the
 * pages of live views into a folder with this name. */
export async function shop(more = [], views = null) {
  const dir = newDir();
  const run = (args, input = "", more = {}) => execFileSync(HONK, args, { cwd: dir, env: { ...env, ...more }, input, stdio: "pipe" });
  run(["demo", "shop.honk"]);
  run(["role", "shop.honk", "sales", "write customers; read orders"]);
  for (const [, role, rule] of more) if (rule) run(["role", "shop.honk", role, rule]);
  for (const [name, role] of [["anna", "write"], ["bo", "read"], ["cleo", "sales"], ...more]) {
    run(["web-account", "add", "shop.honk", name, "--role", role, "--from", "-"], PASSWORD);
  }
  const curve = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256"];
  const files = ["-keyout", "server-private", "-out", "server-cert"];
  const request = ["req", "-x509", ...curve, "-nodes", "-days", "2", "-subj", "/CN=localhost", ...files];
  execFileSync("openssl", request, { cwd: dir, env, stdio: "pipe" });
  for (const file of ["server-private", "server-cert"]) fs.chmodSync(path.join(dir, file), 0o600);
  const tls = ["--tls-cert", "server-cert", "--tls-key", "server-private"];
  const address = (program) => program.log.match(/https:\/\/([\d.]+:\d+)/)?.[1];
  const args = ["serve", "shop.honk", "--listen", "127.0.0.1:0", ...tls];
  if (views) {
    fs.mkdirSync(path.join(dir, views), { mode: 0o700 });
    args.push("--views", views, "--views-address", "https://views.example.com");
  }
  const server = await start(HONK, args, address, { cwd: dir });
  return { dir, address: server.found, server, run };
}

/** Starts `honk web`. `found` is the address for the browser. */
export function web(shop, port = 0) {
  const to = ["--server", shop.address, "--server-cert", "server-cert"];
  const args = ["web", "shop.honk", "--listen", `127.0.0.1:${port}`, ...to];
  return start(HONK, args, ({ out }) => out.match(/http:\S+/)?.[0], { cwd: shop.dir });
}

/** Starts the port for the readers of live views. `found` has its `address`. */
export function port(dir, views) {
  const find = ({ out }) => out.endsWith("\n") && JSON.parse(out);
  const args = ["views", "serve", "--from", views, "--listen", "127.0.0.1:0", "--app"];
  return start(HONK, args, find, { cwd: dir, stdio: ["pipe", "pipe", "pipe"] });
}

/** Starts `honk web-view` as the desktop app does. `found` is what it tells about itself. The home folder of the
 * person is `dir`, so that no test uses a real key ring. */
export function webView(dir, ...dbs) {
  const find = ({ out }) => out.endsWith("\n") && JSON.parse(out);
  // The programs of a test in `bin` come before the ones of the system.
  const PATH = [path.join(dir, "bin"), env.PATH].join(path.delimiter);
  const options = { cwd: dir, env: { ...env, HOME: dir, PATH }, stdio: ["pipe", "pipe", "pipe"] };
  return start(HONK, ["web-view", ...dbs, "--app"], find, options);
}

/** Starts Chrome without a window. */
export async function chrome(extra = []) {
  // The reporter of crashes can outlive Chrome, and the test then waits for its output for ever.
  // On Linux, Chrome opens no page without the reporter.
  const noReporter = process.platform === "linux" ? [] : ["--disable-crashpad-for-testing"];
  const quiet = ["--no-first-run", "--no-default-browser-check", "--disable-background-networking",
    "--disable-backgrounding-occluded-windows", ...noReporter];
  const args = ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${newDir()}`];
  const address = ({ log }) => log.match(/ws:\/\/\S+/)?.[0];
  const program = await start(CHROME, [...args, ...quiet, ...extra, "about:blank"], address);
  const socket = new WebSocket(program.found);
  sockets.push(socket);
  await new Promise((done, fail) => Object.assign(socket, { onopen: done, onerror: fail }));
  const waiting = new Map();
  const pages = new Map();
  let last = 0;
  const send = (method, params = {}, sessionId) =>
    new Promise((done, fail) => {
      waiting.set(++last, { done, fail });
      socket.send(JSON.stringify({ id: last, method, params, sessionId }));
    });
  socket.onmessage = ({ data }) => {
    const { id, result, error, method, params, sessionId } = JSON.parse(data);
    if (id) {
      const { done, fail } = waiting.get(id);
      waiting.delete(id);
      return error ? fail(new Error(error.message)) : done(result);
    }
    pages.get(sessionId)?.event(method, params);
  };
  const { product } = await send("Browser.getVersion");

  /** Opens a tab. Two contexts share no cookies and no storage. */
  async function open(url, browserContextId) {
    const { targetId } = await send("Target.createTarget", { url: "about:blank", browserContextId });
    const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
    const page = { requests: [], console: [] };
    let loaded = () => {};
    page.event = (method, params) => {
      if (method === "Page.loadEventFired") loaded();
      if (method === "Fetch.requestPaused") page.paused(params);
      if (method === "Network.requestWillBeSent") page.requests.push(params.request.url);
      if (method === "Runtime.consoleAPICalled") {
        page.console.push(params.args.map((arg) => arg.value ?? arg.description).join(" "));
      }
      if (method === "Runtime.exceptionThrown") {
        page.console.push(params.exceptionDetails.exception?.description ?? "exception");
      }
    };
    page.send = (method, params) => send(method, params, sessionId);
    const load = async (method, params) => {
      const done = new Promise((ready) => (loaded = ready));
      await page.send(method, params);
      await Promise.race([done, sleep(10_000)]);
    };
    page.goto = (url) => load("Page.navigate", { url });
    page.reload = () => load("Page.reload");
    page.close = () => send("Target.closeTarget", { targetId });
    /** Runs a function in the page, and returns its result as JSON. */
    page.run = async (work, ...args) => {
      const expression = `(${work})(...${JSON.stringify(args)})`;
      const options = { expression, awaitPromise: true, returnByValue: true, userGesture: true,
        allowUnsafeEvalBlockedByCSP: false };
      const { result, exceptionDetails } = await page.send("Runtime.evaluate", options);
      if (exceptionDetails) throw new Error(exceptionDetails.exception?.description);
      return result.value;
    };
    page.wait = async (selector) => {
      for (let i = 0; i < 400; i++) {
        if (await page.run((s) => !!document.querySelector(s), selector)) return;
        await sleep(25);
      }
      const text = await page.run(() => document.body.innerText.slice(0, 500));
      throw new Error(`${selector} does not come. ${text} ${page.console.join("\n")}`);
    };
    page.text = (selector) => page.run((s) => document.querySelector(s)?.textContent, selector);
    page.click = (selector) => page.run((s) => document.querySelector(s).click(), selector);
    page.type = async (selector, text) => {
      await page.run((s) => {
        document.querySelector(s).focus();
        document.querySelector(s).select?.();
      }, selector);
      await page.send("Input.insertText", { text });
    };
    page.signIn = async (name, password = PASSWORD) => {
      await page.wait("#name");
      await page.type("#name", name);
      await page.type("#password", password);
      await page.click("form button");
    };
    page.screenshot = async (file) => {
      const { data } = await page.send("Page.captureScreenshot", { format: "png" });
      fs.writeFileSync(file, Buffer.from(data, "base64"));
    };
    pages.set(sessionId, page);
    for (const domain of ["Page", "Runtime", "Network"]) await page.send(`${domain}.enable`);
    // A page behind another one counts as hidden, and Chrome then draws no frame of it.
    await page.send("Emulation.setFocusEmulationEnabled", { enabled: true });
    if (url) await page.goto(url);
    return page;
  }
  const newContext = async () => (await send("Target.createBrowserContext")).browserContextId;
  return { ...program, send, open, newContext, product };
}

/** A chart reads its numbers when it comes near the view, so this goes to each one, and then back. */
export async function allCharts(page) {
  for (let i = 0; i < 100; i++) {
    const left = await page.run(() => {
      const left = document.querySelectorAll(".waiting-chart");
      left[0]?.scrollIntoView();
      return left.length;
    });
    if (!left) {
      await page.wait(".analysis:not([aria-busy])");
      return page.run(() => void (document.querySelector(".analysis").scrollTop = 0));
    }
    await sleep(100);
  }
  throw new Error("some charts do not come");
}

/** Stops all that this module started, and removes its directories. */
export async function end() {
  for (const socket of sockets) socket.close();
  if (!cleaner) return;
  const done = new Promise((ready) => cleaner.once("exit", ready));
  cleaner.stdin.end();
  if ((await done) !== 0) throw new Error("the test run could not remove its files");
}
