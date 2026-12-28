// Which versions are public, and if the automatic tests pass. worker.js runs `round` every 15 minutes, and a visitor only
// reads the last answers, so:
// - The sources get at most RUNS_A_DAY * REQUESTS requests a day, for any number of visitors, and never a visitor's address.
// - A source that does not answer changes nothing: its last answer stays, with its own time.
// - An answer is never older than its limit in SOURCES, because `current` leaves it out then.
// worker.test.js compares both functions with a simple model, also with sources that fail.

const REPOSITORY = "https://github.com/Alexander-Tyagunov/HonkDB";
const IMAGE = "alexander-tyagunov/honkdb";
const HOUR = 3_600_000;
const WEEK = 7 * 24 * HOUR;
const MOST_BYTES = 500_000;
const PATIENCE = 10_000; // milliseconds for one source
export const RUNS_A_DAY = 96; // the cron of wrangler.jsonc
export const REQUESTS = 9; // one for each source, and one for the token of the image

/** The numbers of a version such as 0.4.0, and nothing for a preview or another text. */
export function version(text) {
  return typeof text === "string" && /^\d{1,5}\.\d{1,5}\.\d{1,5}$/.test(text) ? text : null;
}

function newest(texts) {
  const order = (a, b) => a.split(".").reduce((found, part, i) => found || part - b.split(".")[i], 0);
  return texts.filter(version).sort(order).at(-1) ?? null;
}

/** The text of an answer, up to a limit. */
async function text(answer) {
  if (!answer.ok) throw new Error(`status ${answer.status}`);
  const parts = [];
  let size = 0;
  for await (const part of answer.body) {
    size += part.length;
    if (size > MOST_BYTES) throw new Error("the answer is too long");
    parts.push(part);
  }
  return new TextDecoder().decode(await new Blob(parts).arrayBuffer());
}

async function image(ask) {
  const { token } = JSON.parse(await text(await ask(`https://ghcr.io/token?scope=repository:${IMAGE}:pull`)));
  const tags = await text(await ask(`https://ghcr.io/v2/${IMAGE}/tags/list?n=1000`, { Authorization: `Bearer ${token}` }));
  return newest(JSON.parse(tags).tags);
}

// How to read each value, and how long it may stay without a new answer. These addresses need no account.
export const SOURCES = {
  release: [WEEK, async (ask) => {
    const answer = await ask(`${REPOSITORY}/releases/latest`);
    const start = `${REPOSITORY}/releases/tag/v`, place = answer.headers.get("Location") ?? "";
    return place.startsWith(start) ? version(place.slice(start.length)) : null;
  }],
  tests: [6 * HOUR, async (ask) => {
    const badge = await text(await ask(`${REPOSITORY}/actions/workflows/ci.yml/badge.svg?branch=main`));
    return /<title>[^<]* - (passing|failing)<\/title>/.exec(badge)?.[1] ?? null;
  }],
  docker: [WEEK, image],
  python: [WEEK, async (ask) => version(JSON.parse(await text(await ask("https://pypi.org/pypi/honkdb/json"))).info.version)],
  javascript: [WEEK, async (ask) => version(JSON.parse(await text(await ask("https://registry.npmjs.org/honkdb/latest"))).version)],
  go: [WEEK, async (ask) => {
    const found = JSON.parse(await text(await ask("https://proxy.golang.org/github.com/!alexander-!tyagunov/honkdb-go/@latest")));
    return version(found.Version.replace(/^v/, ""));
  }],
  java: [WEEK, async (ask) => {
    const found = await text(await ask("https://repo1.maven.org/maven2/com/honkdb/honkdb/maven-metadata.xml"));
    return version(/<release>([^<]*)<\/release>/.exec(found)?.[1]);
  }],
  rust: [WEEK, async (ask) => {
    const lines = (await text(await ask("https://index.crates.io/ho/nk/honkdb"))).trim().split("\n");
    return newest(lines.map((line) => JSON.parse(line)).filter((entry) => !entry.yanked).map((entry) => entry.vers));
  }],
};

function askWith(fetcher) {
  // A redirect is an answer here: the one of GitHub names the newest release, and no other source may lead elsewhere.
  return (address, headers = {}) =>
    fetcher(address, { headers: { "User-Agent": "honkdb.com status", ...headers }, redirect: "manual", signal: AbortSignal.timeout(PATIENCE) });
}

/** The answers after one more round. A value changes only with a good answer of its own source. */
export async function round(before, fetcher, now) {
  const ask = askWith(fetcher);
  const after = {};
  await Promise.all(Object.entries(SOURCES).map(async ([name, [, read]]) => {
    let value = null;
    try {
      value = await read(ask);
      if (!value) throw new Error("no value in the answer");
    } catch (error) {
      console.log(`${name}: ${error.message}`);
    }
    if (value) after[name] = { value, at: now };
    else if (before?.[name]) after[name] = before[name];
  }));
  return after;
}

/** The answers that are still young enough. */
export function current(stored, now) {
  return Object.fromEntries(Object.entries(stored ?? {}).filter(([name, { at }]) => name in SOURCES && now - at <= SOURCES[name][0]));
}
