// The start page of `honk web-view` without a database: a person writes a connection one time, and opens it again after
// a new start. The secrets are in a private file here, because the test has no Secret Service. On a Mac and on Windows
// they would go to the store of the person who runs the test, so it runs only on Linux.

import assert from "node:assert/strict";
import fs from "node:fs";
import net from "node:net";
import path from "node:path";
import { after, afterEach, before, test } from "node:test";
import { pathToFileURL } from "node:url";

import { chrome, end, shop, webView } from "./chrome.mjs";
import { until } from "./parts/covers.mjs";

const skip = process.platform !== "linux";
let data;
let browser;
let token;
const programs = [];

before(async () => {
  if (skip) return;
  data = await shop();
  // The program looks only at the first line.
  const keys = path.join(data.dir, ".ssh");
  fs.mkdirSync(keys, { mode: 0o700 });
  fs.writeFileSync(path.join(keys, "work"), "-----BEGIN OPENSSH PRIVATE KEY-----\n", { mode: 0o600 });
  token = data.run(["user", "add", "shop.honk", "web", "--role", "admin"]).toString().match(/hnk_\w+/)[0];
  browser = await chrome();
});
after(end);
afterEach(async () => {
  for (const program of programs.splice(0)) await program.stop();
});

const config = (name) => path.join(data.dir, ".config/HonkDB", name);
const read = (name) => fs.readFileSync(config(name), "utf8");

/** Starts the command, and opens its start page in a new browser. */
async function enter() {
  const program = await webView(data.dir);
  programs.push(program);
  const page = await browser.open("about:blank", await browser.newContext());
  await page.goto(pathToFileURL(program.found.start).href);
  await page.wait("#add");
  return { page, program };
}

const fill = (page, values) => page.run((values) => {
  for (const [id, value] of Object.entries(values)) {
    const input = document.getElementById(id);
    input.value = value;
    input.dispatchEvent(new Event("input", { bubbles: true }));
  }
}, values);
/** Takes pictures for a person who looks at the page, in both themes. */
const shot = async (page, name) => {
  if (!process.env.SHOTS) return;
  await page.send("Emulation.setDeviceMetricsOverride", { width: 900, height: 700, deviceScaleFactor: 1.5, mobile: false });
  for (const value of ["dark", "light"]) {
    await page.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value }] });
    await page.screenshot(path.join(process.env.SHOTS, `web-${name}-${value}.png`));
  }
  await page.send("Emulation.clearDeviceMetricsOverride");
};
const isOpen = (page) => until(async () => /Signed in as web-view/.test((await page.text("#who").catch(() => "")) ?? ""), "the database");
const names = (page) => page.run(() => [...document.querySelectorAll(".saved b")].map((one) => one.textContent));

test("a connection is written one time and opens after a new start", { skip }, async () => {
  const [host, port] = data.address.split(":");
  const first = await enter();
  const { page } = first;
  await page.click("#add");
  await shot(page, "1-ways");
  await page.click("#way-address");
  await until(async () => (await page.text("#next")) === "Write the host.", "the next step");
  // The page offers the keys of this computer, and an address that is there already goes to SSH.
  await fill(page, { host: "db.example.com" });
  await page.click("#back");
  await page.click("#way-ssh");
  const fields = () => page.run(() => ["host", "ssh-host"].map((id) => document.getElementById(id).value));
  assert.deepEqual(await fields(), ["localhost", "db.example.com"]);
  assert.equal(await page.text("#next"), "Ready to connect");
  assert.match(await page.text("#changes"), /new user/);
  await shot(page, "2-ssh");
  assert.deepEqual(await page.run(() => [...document.querySelectorAll("#keys option")].map(({ value }) => value)), [path.join(data.dir, ".ssh/work")]);
  await page.click("#back");
  await page.click("#way-address");
  // An address with a mistake stays in the form.
  await fill(page, { host: `me@${host}`, port, token, "connection-name": "my website" });
  await page.click("#connect");
  await until(async () => /has no user/.test(await page.text("#error").catch(() => "")), "the reason");
  assert.equal(await page.run(() => document.querySelector("#token").value), token);
  await fill(page, { host });
  await page.click("#connect");
  // The server has a certificate of its own, so the person decides one time.
  await page.wait("#trust");
  assert.match(await page.text("#secret"), /^[0-9a-f]{64}$/);
  assert.ok(!fs.existsSync(config("connections.json")), "nothing is saved before the first good answer");
  await page.click("#trust");
  await isOpen(page);
  for (const name of ["databases.json", "connections.json", "labels.json"]) assert.ok(!read(name).includes("hnk_"), name);
  assert.equal(fs.statSync(config("credentials.json")).mode & 0o777, 0o600);
  assert.ok(!page.requests.some((url) => url.includes("hnk_")));
  await first.program.stop();

  const second = await enter();
  assert.deepEqual(await names(second.page), ["my website"]);
  assert.equal(await second.page.text(".saved li .origin"), " Local");
  await second.page.click(".saved li button");
  await isOpen(second.page);

  // The page of the database has no way to the list and its secrets.
  const answers = await second.page.run(async (home) => {
    const own = await fetch("/api/saved", { method: "POST", headers: { "content-type": "application/json" }, body: "{}" }).then(({ status }) => status, () => "refused");
    const other = await fetch(`${home}api/saved`, { method: "POST", body: "{}" }).then(({ status }) => status, () => "refused");
    return [own, other];
  }, second.program.found.link);
  assert.deepEqual(answers, [404, "refused"]);
});

test("a person changes and removes a connection", { skip }, async () => {
  const { page } = await enter();
  await page.click(".saved .more button");
  await page.wait("#host");
  // The page gets no secret back.
  assert.ok(!(await page.run(() => document.body.outerHTML)).includes(token));
  assert.equal(await page.run(() => document.querySelector("#token").value), "");
  await fill(page, { "connection-name": "<b>shop" });
  await page.click("#colors [value=green]");
  await page.click("#save");
  await until(async () => (await names(page).catch(() => []))[0] === "<b>shop", "the new name");
  assert.equal(await page.run(() => document.querySelector(".saved li button").dataset.color), "green");
  // A saved token does not go to another address.
  await page.click(".saved .more button");
  await page.wait("#host");
  await fill(page, { host: "localhost.example" });
  await page.click("#connect");
  await until(async () => /paste the token again/.test(await page.text("#error").catch(() => "")), "the reason");
  await page.click("#cancel");
  await page.wait(".saved");
  await page.click(".saved .more button:last-child");
  await page.click("#forget");
  await until(async () => /no connection yet/.test(await page.text("#app")), "the empty list");
  assert.deepEqual(JSON.parse(read("databases.json")).databases, []);
  assert.ok(!read("credentials.json").includes("cloud") && read("credentials.json").trim() === "{}");
});

test("a person can cancel a connection that does not come", { skip }, async () => {
  const { page, program } = await enter();
  await page.click("#add");
  await page.click("#way-address");
  // This server takes a connection and never answers.
  const silent = net.createServer(() => {}).listen(0, "127.0.0.1");
  await new Promise((done) => silent.once("listening", done));
  silent.unref();
  await fill(page, { host: "127.0.0.1", port: String(silent.address().port), token });
  await page.click("#connect");
  // The page says what it does now, and no field is there.
  await page.wait("#steps .waiting");
  assert.match(await page.text("#steps"), /Open the database/);
  assert.equal(await page.run(() => document.querySelector("input")), null);
  await shot(page, "7-connecting");
  const children = () => fs.readFileSync(`/proc/${program.child.pid}/task/${program.child.pid}/children`, "utf8").trim();
  await until(() => children() !== "", "the process");
  await page.click("#cancel");
  await page.wait("#host");
  assert.equal(await page.run(() => document.querySelector("#host").value), "127.0.0.1");
  await until(() => children() === "", "the end of the process");
});

/** The longest name that Google permits. */
const LONG = "a-machine-with-the-longest-name-that-google-cloud-permits-to-it";

/** Says what the real program says, and writes each of its commands to a file. The file `projects` has the projects, and each
 * project has a file with its machines. */
const GCLOUD = `#!/bin/sh
echo "$*" >> "$HOME/gcloud-words"
case "$*" in
"auth list "*) if [ -e "$HOME/account" ]; then echo '[{"account":"anna@example.com","status":"ACTIVE"}]'; else echo '[]'; fi ;;
"auth login "*) touch "$HOME/account" ;;
"projects list "*) cat "$HOME/projects" ;;
"compute instances list "*) for word in "$@"; do case $word in --project=*) cat "$HOME/in-\${word#--project=}" ;; esac; done ;;
"compute ssh honk-1 "*) echo 'ERROR: (gcloud.compute.ssh) run: $ gcloud auth login' >&2; exit 1 ;;
*) echo "ERROR: (gcloud) no" >&2; exit 1 ;;
esac
`;
const machine = (name, zone, more = {}) => ({ name, zone, status: "RUNNING", ...more });
const HAS_HONK = { labels: { honkdb: "server" } };

/** Puts the false program into the home folder of the test. */
function cloud(projects) {
  const bin = path.join(data.dir, "bin");
  fs.mkdirSync(bin, { recursive: true });
  fs.writeFileSync(path.join(bin, "gcloud"), GCLOUD, { mode: 0o700 });
  fs.rmSync(config("projects.json"), { force: true });
  fs.writeFileSync(path.join(data.dir, "projects"), JSON.stringify(Object.keys(projects).map((projectId) => ({ projectId, name: projects[projectId].name }))));
  for (const [id, { machines }] of Object.entries(projects)) fs.writeFileSync(path.join(data.dir, `in-${id}`), JSON.stringify(machines));
}
const words = () => fs.readFileSync(path.join(data.dir, "gcloud-words"), "utf8");
const lines = (page, list = ".machines") => page.run((list) => [...document.querySelectorAll(`${list} > li`)].filter((li) => li.checkVisibility()).map((li) => li.querySelector("b").textContent), list);
const isWide = (page) => page.run(() => document.documentElement.scrollWidth > innerWidth);

test("a person selects the project and then the database, and nothing changes before the person agrees", { skip }, async () => {
  const many = Array.from({ length: 30 }, (_, at) => machine(`worker-${at + 1}`, "us-central1-a"));
  const projects = {
    "shop-1": { name: "My shop", machines: [...many, machine("honk-1", "us-central1-a", HAS_HONK), machine(LONG, "northamerica-northeast1-a", { disks: [{ deviceName: "honk-data" }] })] },
    empty: { name: "empty", machines: [] },
    plain: { name: "Old things", machines: [machine("mail", "us-central1-a"), machine("web", "us-central1-a")] },
  };
  for (let at = 1; at < 20; at += 1) projects[`customer-${at}`] = { name: `Customer ${at}`, machines: [] };
  cloud(projects);
  const { page } = await enter();
  await page.click("#add");
  const isHidden = (id) => page.run((id) => !document.getElementById(id)?.checkVisibility(), id);
  assert.ok(await isHidden("connect"), "nothing to connect yet");
  // The search starts at once, and the page says what comes next.
  await page.click("#way-google");
  await page.wait(".machines .choice");
  for (const id of ["project", "ssh-user", "token"]) assert.ok(await isHidden(id), `the account knows the ${id}`);
  assert.equal(await page.text("#next"), "Select your project above.");
  assert.equal((await lines(page)).length, 22);
  assert.ok(!words().includes("compute"), "nobody asks for the machines of all projects");
  await shot(page, "3-projects");
  await page.type("#find", "MY SH");
  assert.deepEqual(await lines(page), ["My shop"]);
  await page.click(".machines li:not([hidden]) .choice");

  // The ones with HonkDB come first, and the others need one more click.
  await page.wait("#others");
  assert.equal(await page.text("#next"), "Select your database above.");
  assert.deepEqual(await lines(page), [LONG, "honk-1"]);
  assert.equal(await page.text("#others summary"), "Other machines (30)");
  await shot(page, "4-many");
  await page.type("#find", "worker-2");
  assert.equal(await page.text("#others summary"), "Other machines (11)");
  assert.equal((await lines(page)).length, 11);
  await shot(page, "4-search");
  const count = words().split("\n").length;

  // An empty project, and one where nothing has the mark.
  const other = async (name) => {
    await page.click("#chosen-project button");
    await page.type("#find", name);
    await page.click(".machines li:not([hidden]) .choice");
  };
  await other("empty");
  await until(async () => /No machine runs in this project/.test(await page.text("#cloud")), "the empty project");
  assert.equal(await page.text("#next"), "Select a project with a machine that runs.");
  await shot(page, "4-empty");
  await other("plain");
  await until(async () => (await lines(page)).join() === "mail,web", "the machines without a mark");
  assert.match(await page.text("#cloud"), /Google does not say which machine has HonkDB/);
  await shot(page, "4-plain");
  await other("shop-1");
  await page.wait("#others");
  assert.equal(words().split("\n").length, count + 2, "the page keeps the answers");

  await page.click(".machines li:first-child .choice");
  // Nothing is left to do, and the changes are there before the click.
  await page.wait("#chosen");
  assert.equal(await page.text("#next"), "Ready to connect");
  assert.match(await page.text("#changes"), /SSH key of this computer.*new user, \S+\. .*90 days/s);
  assert.equal(await isWide(page), false, "the long name is in the window");
  const seen = () => page.run(() => ["next", "connect"].every((id) => document.getElementById(id).getBoundingClientRect().bottom <= innerHeight));
  assert.ok(await seen(), "the button is in a low window too");
  await shot(page, "4-long");
  await page.click("#chosen button");
  await page.click(".machines li:nth-child(2) .choice");
  await page.wait("#chosen");
  assert.match(await page.text("#cloud"), /Google Cloud.*anna@example\.com.*My shop.*shop-1.*honk-1.*us-central1-a/s);
  await shot(page, "5-ready");
  const fields = () => page.run(() => ["machine", "project", "zone"].map((id) => document.getElementById(id).value));
  assert.ok(!words().includes("compute ssh"), words());
  await page.click("#connect");
  await page.wait("#sign-in-google");
  const text = await page.text("#error");
  assert.ok(/You are not signed in to Google/.test(text) && !/gcloud auth/.test(text), text);
  await shot(page, "6-no-account");
  const before = words().split("\n").length;
  await page.click("#edit");
  await page.wait("#chosen");
  assert.ok(await isHidden("token"), "a problem of the account needs no field");
  // The step of the account is open again, the server stays, and only the sign-in stands out.
  assert.equal(await page.text("#next"), "Sign in to Google.");
  assert.ok(await isHidden("chosen-provider"));
  assert.equal(await page.run(() => [...document.querySelectorAll(".connection button.main")].map((one) => one.id).join()), "sign-in-google");
  await page.click("#connect");
  assert.equal(await page.text("#next"), "Sign in to Google.");
  await shot(page, "7-signed-out");
  assert.equal(words().split("\n").length, before, "nobody asked again");
  await page.click("#sign-in-google");
  await until(async () => (await page.text("#next")) === "Ready to connect", "the sign-in");
  assert.match(await page.text("#cloud"), /anna@example\.com.*honk-1/s);
  await page.run(() => (document.getElementById("advanced").open = true));
  assert.equal(await page.run(() => document.getElementById("connection-name").value), "honk-1");
  await shot(page, "8-advanced");
  await page.click("#chosen button");
  await page.click("#by-hand");
  assert.deepEqual(await fields(), ["honk-1", "shop-1", "us-central1-a"]);
  await page.click("#from-list");
  await page.wait("#cloud");

  // Another form starts at the project of the last time.
  const next = await enter();
  await next.page.click("#add");
  await next.page.click("#way-google");
  await next.page.wait("#others");
  await until(async () => /My shop/.test(await next.page.text("#chosen-project")), "the name of the project");
});

test("the only project and its only database need no click", { skip }, async () => {
  cloud({ "shop-1": { name: "<b>My</b> shop", machines: [machine("web", "us-central1-a"), machine("honk-1", "us-central1-a", HAS_HONK)] } });
  const { page } = await enter();
  await page.click("#add");
  await page.click("#way-google");
  await page.wait("#chosen");
  assert.equal(await page.text("#next"), "Ready to connect");
  assert.match(await page.text("#chosen-project"), /<b>My<\/b> shop/, "a name is only a text");
  await shot(page, "5-only");
});

test("an account without a project says what to do", { skip }, async () => {
  cloud({});
  const { page } = await enter();
  await page.click("#add");
  await page.click("#way-google");
  await until(async () => /This account sees no project/.test(await page.text("#cloud")), "the text");
  assert.equal(await page.text("#next"), "Use an account with a project.");
  await shot(page, "4-no-project");
});

// Run it by hand with a real server from the package:
// HONK_HOST=10.0.0.7 HONK_USER=anna HONK_PASSWORD=x node --test --test-name-pattern="needs only an address" saved.mjs
// `ssh` takes the home folder from the account, so the account must not know the server.
const { HONK_HOST: far, HONK_USER: user, HONK_PASSWORD: password } = process.env;
test("a new person needs only an address", { skip: skip || !far }, async () => {
  const { page, program } = await enter();
  await page.click("#add");
  await page.click("#way-ssh");
  await fill(page, { "ssh-host": far, "ssh-user": user, "ssh-secret": password });
  assert.match(await page.text("#changes"), /new user/);
  await page.click("#connect");
  await page.wait("#trust");
  await page.click("#trust");
  await isOpen(page);
  for (const name of ["databases.json", "connections.json"]) assert.ok(!read(name).includes("hnk_"), name);
  await program.stop();
  const second = await enter();
  await second.page.click(".saved li button");
  await isOpen(second.page);
});
