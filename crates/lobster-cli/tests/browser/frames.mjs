// The example for the server of a website in docs/frames.md, against a false socket. No browser runs here.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const GUIDE = new URL("../../../../docs/frames.md", import.meta.url);
const FRAME = "0123456789abcdef".repeat(2);
const KEY = `lfk_${"a".repeat(64)}`;
const PASS = `lfp_${"b".repeat(64)}`;
const GOOD = `http://frames.localhost:7710/frame/${FRAME}#${PASS}`;
const NOTHING = "The chart is not available.";

/** The code of the example, with its values changed for this test. */
function example(socket, port) {
  const code = readFileSync(GUIDE, "utf8").match(/```js\n([\s\S]*?)```/)[1];
  const changes = [
    ['"the name of the frame"', JSON.stringify(FRAME)],
    ['join(homedir(), ".lobster", "frames", "lobster.sock")', JSON.stringify(socket)],
    [".listen(3000,", `.listen(${port},`],
  ];
  return changes.reduce((text, [from, to]) => {
    assert.equal(text.split(from).length, 2, from);
    return text.replace(from, () => to);
  }, code);
}

const listen = (server, ...at) => new Promise((done) => { server.listen(...at, done); });

async function freePort() {
  const server = http.createServer();
  await listen(server, 0, "127.0.0.1");
  const { port } = server.address();
  await new Promise((done) => { server.close(done); });
  return port;
}

async function pageAt(port) {
  for (let i = 0; i < 100; i += 1) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}/`);
      return [response.headers.get("cache-control"), await response.text()];
    } catch {
      await new Promise((done) => { setTimeout(done, 50); });
    }
  }
  throw new Error("the example does not answer");
}

test("the example of the guide shows only an address with the right form", async (t) => {
  const dir = mkdtempSync(join(tmpdir(), "lf-"));
  const socket = join(dir, "lobster.sock");
  let [status, answer] = [200, ""];
  const seen = [];
  const server = http.createServer((request, response) => {
    seen.push([request.method, request.url, request.headers.host, request.headers.authorization]);
    request.resume().on("end", () => response.writeHead(status).end(answer));
  });
  await listen(server, socket);
  const port = await freePort();
  writeFileSync(join(dir, "frame.key"), `${KEY}\n`);
  writeFileSync(join(dir, "website.mjs"), example(socket, port));
  const website = spawn(process.execPath, ["website.mjs"], { cwd: dir, stdio: "ignore" });
  t.after(() => {
    website.kill();
    server.close();
    server.closeAllConnections();
    rmSync(dir, { recursive: true });
  });

  answer = JSON.stringify({ address: GOOD, seconds: 300 });
  const [cache, page] = await pageAt(port);
  assert.equal(cache, "no-store");
  assert.ok(page.includes(`src="${GOOD}"`), page);
  assert.ok(page.includes('sandbox="allow-scripts allow-same-origin"'));
  assert.deepEqual(seen[0], ["POST", "/pass", "lobster.sock", `Bearer ${KEY}`]);

  for (const address of [
    `${GOOD}" onload="alert(1)`,
    `${GOOD}\n`,
    GOOD.replace("7710", "7711"),
    GOOD.replace("frames.localhost", "framesxlocalhost"),
    GOOD.replace("http:", "https:"),
    GOOD.replace(FRAME, "f".repeat(32)),
    GOOD.replace("lfp_", "lfs_"),
    "javascript:alert(1)",
    [GOOD],
    null,
  ]) {
    answer = JSON.stringify({ address });
    const [, text] = await pageAt(port);
    assert.ok(text.includes(NOTHING) && !text.includes("<iframe"), JSON.stringify(address));
  }
  for (const text of ["", "{", "null"]) {
    answer = text;
    assert.ok((await pageAt(port))[1].includes(NOTHING), text);
  }
  [status, answer] = [403, JSON.stringify({ address: GOOD })];
  assert.ok((await pageAt(port))[1].includes(NOTHING));
});
