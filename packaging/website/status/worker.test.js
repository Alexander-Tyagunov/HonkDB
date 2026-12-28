// node --test packaging/website/status/worker.test.js
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { REQUESTS, RUNS_A_DAY, SOURCES, current, round, version } from "./sources.js";
import worker from "./worker.js";

console.log = () => {}; // The Worker says which source failed.
const AT = "https://github.com/Alexander-Tyagunov/HonkDB";
const good = (v, tests = "passing") => ({
  [`${AT}/releases/latest`]: () => new Response(null, { status: 302, headers: { Location: `${AT}/releases/tag/v${v}` } }),
  [`${AT}/actions/workflows/ci.yml/badge.svg?branch=main`]: () => new Response(`<svg><title>CI - ${tests}</title></svg>`),
  "https://ghcr.io/token?scope=repository:alexander-tyagunov/honkdb:pull": () => Response.json({ token: "t" }),
  "https://ghcr.io/v2/alexander-tyagunov/honkdb/tags/list?n=1000": () => Response.json({ tags: ["0.0.9", v, "latest", "0.0.10"] }),
  "https://pypi.org/pypi/honkdb/json": () => Response.json({ info: { version: v } }),
  "https://registry.npmjs.org/honkdb/latest": () => Response.json({ version: v }),
  "https://proxy.golang.org/github.com/!alexander-!tyagunov/honkdb-go/@latest": () => Response.json({ Version: `v${v}` }),
  "https://repo1.maven.org/maven2/com/honkdb/honkdb/maven-metadata.xml": () => new Response(`<release>${v}</release>`),
  "https://index.crates.io/ho/nk/honkdb": () =>
    new Response(`{"vers":"0.0.9","yanked":false}\n{"vers":"${v}","yanked":false}\n{"vers":"99.0.0","yanked":true}\n`),
});
const from = (answers, seen = []) => async (address) => {
  seen.push(address);
  return answers[address]();
};
const values = (found) => Object.fromEntries(Object.entries(found).map(([name, { value }]) => [name, value]));

test("each source gives its value, with the promised number of requests", async () => {
  const seen = [];
  const found = await round(null, from(good("0.10.2"), seen), 5);
  assert.deepEqual(values(found), Object.fromEntries(Object.keys(SOURCES).map((name) => [name, name === "tests" ? "passing" : "0.10.2"])));
  assert.equal(seen.length, REQUESTS);
  const [, minutes] = /"crons": \["\*\/(\d+) \* \* \* \*"\]/.exec(await readFile(new URL("wrangler.jsonc", import.meta.url), "utf8"));
  assert.equal(RUNS_A_DAY, 24 * 60 / minutes);
});

test("a wrong answer never becomes a value", async () => {
  const before = await round(null, from(good("0.4.0")), 1);
  const wrong = [
    () => new Response("", { status: 429 }), () => new Response("<html>"), () => Response.json({}), () => Response.json(null),
    () => { throw new Error("no way to the host"); }, () => new Response("x".repeat(600_000)),
    () => new Response(null, { status: 302, headers: { Location: "https://example.com/releases/tag/v9.9.9" } }),
    () => Response.json({ version: "<b>1</b>", info: { version: "1.0.0-beta" }, Version: "v1", tags: ["edge"], vers: "2" }),
  ];
  for (const answer of wrong) {
    const all = Object.fromEntries(Object.keys(good("1.0.0")).map((address) => [address, answer]));
    assert.deepEqual(await round(before, from(all), 2), before);
  }
  for (const text of ["", "1.2", "v1.2.3", "1.2.3-rc1", "1.2.3\n", "123456.0.0", 1, null, undefined]) assert.equal(version(text), null);
});

test("any mix of failures gives the same as a list of all good answers", async () => {
  let seed = 7;
  const random = () => (seed = (seed * 48271) % 2147483647) / 2147483647;
  const step = 15 * 60_000;
  const names = Object.keys(SOURCES);
  const address = Object.keys(good("0.0.0")).filter((key) => !key.includes("token")); // in the order of SOURCES
  const history = []; // the slow model: every good answer, never removed
  let stored = null, down = {};
  for (let i = 1; i <= 3000; i++) {
    const now = i * step, v = `1.${i}.0`, tests = random() < 0.5 ? "passing" : "failing";
    const answers = good(v, tests);
    names.forEach((name, n) => {
      if (random() < 0.01) down[name] = random() < 0.5 ? 0 : i + Math.floor(random() * 1500);
      if (random() < 0.2 || down[name] > i) answers[address[n]] = () => new Response("", { status: 503 });
      else history.push({ name, at: now, value: name === "tests" ? tests : v });
    });
    stored = JSON.parse(JSON.stringify(await round(stored, from(answers), now)));
    const later = now + Math.floor(random() * step);
    const expected = {};
    for (const { name, at, value } of history) if (later - at <= SOURCES[name][0]) expected[name] = { value, at };
    assert.deepEqual(current(stored, later), expected);
  }
});

test("the address only reads, and a store that fails loses nothing", async () => {
  const store = (value) => ({ STATUS: { get: async () => value, put: () => assert.fail("a visitor must not write") } });
  const kept = { release: { value: "0.4.0", at: Date.now() }, tests: { value: "passing", at: 1 }, other: { value: "x", at: Date.now() } };
  const answer = await worker.fetch(new Request("https://honkdb.com/status.json"), store(kept));
  assert.deepEqual(await answer.json(), { release: kept.release });
  assert.equal(answer.headers.get("Cache-Control"), "public, max-age=300");
  assert.deepEqual(await (await worker.fetch(new Request("https://honkdb.com/status.json"), store(null))).json(), {});
  assert.equal((await worker.fetch(new Request("https://honkdb.com/status.json", { method: "POST" }), store(kept))).status, 405);
  const broken = { STATUS: { get: async () => { throw new Error("KV"); }, put: () => assert.fail("this would lose the last answers") } };
  await assert.rejects(worker.scheduled({}, broken), /KV/);
});
