// Tests of the screens with records, in Chrome and with the real programs. See security.mjs.

import assert from "node:assert/strict";
import { after, afterEach, before, test } from "node:test";
import { isDeepStrictEqual } from "node:util";

import { allCharts, chrome, end, PASSWORD, shop, sleep, web } from "./chrome.mjs";

let app;
let browser;

before(async () => {
  const data = await shop();
  [app, browser] = await Promise.all([web(data), chrome()]);
});
after(end);

// A page that stays open after a failure can hide the next one, and a hidden page draws nothing.
const pages = new Set();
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

/** Opens the page as anna, and waits for the records. */
async function open(collection) {
  const page = await signIn("anna");
  await show(page, collection);
  return page;
}

async function show(page, collection) {
  await page.click(`[data-collection="${collection}"]`);
  await page.wait(`[aria-label="Records of ${collection}"] .grid-row:not(.waiting)`);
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

const filter = (page, text) => page.run((value) => {
  const input = document.querySelector("#filter");
  input.value = value;
  input.form.requestSubmit();
}, text);

test("WEB-15: values of the database are only text", async () => {
  const page = await open("customers");
  const hostile = `<img src=x onerror="window.attacked=1"><script>window.attacked=1</script>`;
  const id = await page.run(async (name) => {
    const { call } = await import("/session.js");
    const record = { name, email: "javascript:window.attacked=1", country: "DE" };
    const changes = [{ op: "insert", collection: "customers", record }];
    return (await call("/api/write", { changes })).inserted_ids[0];
  }, hostile);
  await filter(page, `id = ${id}`);
  await expect(page, () => document.querySelector("#count").textContent, "1 record");
  await page.wait(".grid-row:not(.waiting)");
  await page.run(() => document.querySelector(".grid-row > div").click());
  await page.wait(".panel dl");
  for (const place of [".grid", ".panel"]) assert.ok((await page.text(place)).includes(hostile), place);
  const inside = () => document.querySelectorAll(":is(.grid, .panel) :is(img, script, a, iframe)").length;
  assert.equal(await page.run(inside), 0);

  // The query screen and the errors use the same texts.
  await page.run(() => document.querySelectorAll(".side button")[1].click());
  await page.wait("#query");
  await page.type("#query", `customers | where id = ${id}`);
  await page.click(".records .main");
  await page.wait(".grid-row:not(.waiting)");
  assert.ok((await page.text(".grid")).includes(hostile));
  await page.type("#query", `customers | where name = <img src=x onerror="window.attacked=1">`);
  await page.click(".records .main");
  await page.wait(".problem:not([hidden])");
  assert.equal(await page.run(inside), 0);
  assert.equal(await page.run(() => window.attacked), undefined);
  // WEB-24: neither the address nor the storage has a value.
  const places = () => [location.href, localStorage.length, sessionStorage.length].join(" ");
  assert.equal(await page.run(places), `${app.found} 0 0`);
});

test("a query has its values and its time zone apart from its text", async () => {
  const page = await open("orders");
  await page.run(() => document.querySelectorAll(".side button")[1].click());
  await page.wait("#query");
  const isOpen = () => page.run(() => document.querySelector("#query-more").open);
  assert.equal(await isOpen(), false);
  const query = "orders | take 1 | select n = $n, at = $at, on = date($at)";
  await page.type("#query", query);
  assert.equal(await isOpen(), true, "a name with a $ opens the inputs");

  const problem = () => page.run(() => document.querySelector(".records .problem:not([hidden])")?.textContent ?? "");
  for (const [text, message] of [["", /\$n|no value/], ["{", /not a JSON object/], ["[1]", /not a JSON object/]]) {
    await page.type("#query-values", text);
    await page.click(".records .main");
    await page.wait(".records .problem:not([hidden])");
    assert.match(await problem(), message);
  }
  // Both numbers have more digits than a number of the page.
  const cells = async (values, zone, first) => {
    await page.type("#query-values", values);
    await page.type("#query-zone", zone);
    await page.click(".records .main");
    await expect(page, () => document.querySelector(".grid-row:not(.waiting) > div")?.textContent, first);
    return page.run(() => [...document.querySelectorAll(".grid-row:not(.waiting) > div")].map((cell) => cell.textContent));
  };
  const at = '"at": {"type": "timestamp", "value": "2025-12-31T20:00:00Z"}';
  assert.deepEqual(await cells(`{"n": 9007199254740993, ${at}}`, "Asia/Tokyo", "9007199254740993"),
    ["9007199254740993", "2026-01-01 05:00:00+09:00", "2026-01-01"]);
  assert.equal(await problem(), "");
  assert.deepEqual(await cells(`{"n": 9007199254740995, ${at}}`, "America/New_York", "9007199254740995"),
    ["9007199254740995", "2025-12-31 15:00:00-05:00", "2025-12-31"]);

  // A plot would have no values, and an export has them.
  await page.run(() => [...document.querySelectorAll(".records .filter button")].find((one) => one.textContent === "Plot").click());
  assert.match(await problem(), /A plot uses no values/);
  await page.run(() => [...document.querySelectorAll(".records .filter button")].find((one) => one.textContent === "Export").click());
  await page.wait("dialog #export-kind");
  const shown = await page.text("dialog.ask");
  assert.ok(shown.includes(query) && shown.includes("9007199254740995") && shown.includes("America/New_York"), shown);
  assert.equal(await problem(), "");
  await page.run(() => {
    window.files = [];
    const make = URL.createObjectURL.bind(URL);
    URL.createObjectURL = (file) => (window.files.push(file.text()), make(file));
    document.querySelector("#export-kind").value = "csv";
    document.querySelector("dialog.ask .main").click();
  });
  await expect(page, () => window.files.length, 1);
  assert.match(await page.run(() => window.files[0]), /^n,at,on\n9007199254740995,.*,2025-12-31\n$/);
});

test("a query in a low window shows its rows", async () => {
  const page = await open("customers");
  await page.send("Emulation.setDeviceMetricsOverride", { width: 780, height: 430, deviceScaleFactor: 1, mobile: false });
  await page.run(() => document.querySelectorAll(".side button")[1].click());
  await page.wait("#query");
  await page.type("#query", "customers");
  await page.click(".records .main");
  await page.wait(".grid-row:not(.waiting)");
  assert.ok(await page.run(() => document.querySelector(".grid").clientHeight) >= 130);
});

test("a large table has few elements and shows the correct rows", async () => {
  const page = await open("orders");
  const total = await page.run(() => Number(document.querySelector(".grid").getAttribute("aria-rowcount")) - 1);
  assert.equal(total, 31_500);
  const rows = () => document.querySelectorAll(".grid-row").length;
  assert.ok((await page.run(rows)) < 100);
  // The ids go from 1 to 31,500 without a gap, so each row must have the id of its place.
  const isCorrect = () => [...document.querySelectorAll(".grid-row")]
    .every((row) => row.firstChild.textContent === String(Number(row.dataset.index) + 1));
  for (const part of [0.5, 0.9, 1, 0.1, 0]) {
    await page.run((at) => {
      const grid = document.querySelector(".grid");
      grid.scrollTop = at * grid.scrollHeight;
    }, part);
    await sleep(50);
    await expect(page, isCorrect, true);
  }
  assert.ok((await page.run(rows)) < 100);
  // The last row is complete on the screen after the key End.
  await page.run(() => {
    const grid = document.querySelector(".grid");
    grid.dispatchEvent(new KeyboardEvent("keydown", { key: "End" }));
  });
  await expect(page, () => {
    const row = document.querySelector('.grid-row[aria-selected="true"]');
    const edge = document.querySelector(".grid").getBoundingClientRect().bottom;
    return row?.firstChild.textContent === "31500" && row.getBoundingClientRect().bottom <= edge + 1;
  }, true);
});

test("a wrong filter shows its reason and keeps the list", async () => {
  const page = await open("orders");
  await filter(page, "total > 300");
  await expect(page, () => document.querySelector("#count").textContent !== "31,500 records", true);
  const count = await page.text("#count");
  await filter(page, "totl > 3");
  await page.wait(".problem:not([hidden])");
  assert.match(await page.text(".problem"), /totl.*total/);
  assert.equal(await page.text("#count"), count);
  assert.ok(await page.run(() => document.querySelector(".grid-row:not(.waiting)") !== null));
  // The next sort uses the filter of the list, and not the wrong one.
  await page.run(() => document.querySelector(".grid-title").click());
  await expect(page, () => document.querySelector('[aria-sort="ascending"]')?.textContent, "id");
  assert.equal(await page.text("#count"), count);
});

test("a link opens its record", async () => {
  const page = await open("orders");
  const name = await page.text(".grid-row .link");
  await page.click(".grid-row .link");
  await page.wait(".panel dl");
  assert.equal(await page.text("#title"), "customers");
  assert.ok((await page.text(".panel")).includes(name));
});

test("a person can take a change back after a preview", async () => {
  const page = await open("orders");
  const status = () => page.run(async () => {
    const { call } = await import("/session.js");
    return (await call("/api/query", { query: "orders | where id = 7 | select status" })).rows[0][0];
  });
  const before = await status();
  const after = before === "paid" ? "open" : "paid";
  await page.run(async (value) => {
    const { call } = await import("/session.js");
    const changes = [{ op: "update", collection: "orders", id: 7, record: { status: value } }];
    await call("/api/write", { reason: "the <b>bank</b> confirmed it", changes });
  }, after);
  await page.click(".side button:nth-of-type(3)");
  await page.wait(".changes li");
  assert.match(await page.text(".changes li"), /Changed 1 record.*Reason: the <b>bank<\/b> confirmed it/s);
  await page.click(".changes li .tools button");
  await page.wait(".changes li .difference");
  assert.equal(await page.text(".changes li .difference dd"), `${before} ${after}`);
  // The first click only asks. Cancel changes nothing.
  await page.click(".changes li .tools button:last-child");
  await page.wait("dialog.ask");
  assert.equal(await page.text("dialog .difference dd"), `${after} ${before}`);
  await page.click("dialog footer button");
  await expect(page, () => document.querySelector("dialog") === null, true);
  assert.equal(await status(), after);
  await page.click(".changes li .tools button:last-child");
  await page.wait("dialog.ask");
  await page.click("dialog footer .main");
  await expect(page, () => /^Took back change/.test(document.querySelector(".changes li")?.textContent), true);
  assert.equal(await status(), before);
});

test("a person who can only read sees records without the history", async () => {
  const page = await signIn("bo");
  await page.run(() => document.querySelector(".grid-row > div").click());
  await page.wait(".panel dl");
  await page.click(".side button:nth-of-type(3)");
  await page.wait(".history .problem:not([hidden])");
  assert.equal(await page.run(() => document.querySelectorAll(".tools button").length), 0);
});

/** Opens the charts of a collection and waits until all of them are there. */
async function charts(collection) {
  const page = await open(collection);
  await page.click(".stage > header .tabs button:nth-of-type(2)");
  await page.wait(".first .chart");
  await allCharts(page);
  return page;
}

const in3d = (page) => page.click(".first .tabs button:last-child");
/** The picture is complete when its texts are visible. */
const isOpen = () => document.querySelector(".labels")?.style.opacity === "1";

test("the flat chart, its table and the 3D view show the same numbers", async () => {
  const page = await charts("orders");
  await page.click(".first summary");
  await page.wait(".first .numbers td");
  const rows = await page.run(async () => {
    const { call } = await import("/session.js");
    return (await call("/api/query", { query: "orders | group status | agg sum(total)" })).rows;
  });
  const names = () => [...document.querySelectorAll(".first .numbers thead th:not(:first-child)")].map((cell) => cell.textContent);
  const inTable = await page.run(names);
  assert.deepEqual([...inTable].sort(), rows.map(([name]) => name).sort());
  const highest = await page.run(() => {
    const cells = [...document.querySelectorAll(".first .numbers td")];
    return `${Math.round(Math.max(...cells.map((cell) => Number(cell.textContent.replaceAll(",", "")))) / 1000)}k`;
  });
  const values = () => [...document.querySelectorAll(".first .chart .value")].map((text) => text.textContent);
  assert.ok((await page.run(values)).includes(highest), highest);
  await in3d(page);
  await expect(page, isOpen, true);
  assert.equal(await page.text(".labels .top strong"), highest);
  const inPicture = () => [...document.querySelectorAll(".labels .row")].map((label) => label.textContent);
  assert.deepEqual(await page.run(inPicture), inTable);
  assert.deepEqual(page.console, []);
});

test("the 3D view keeps its shape and its texts in each window size and turn", async () => {
  // This collection has the most rows in the picture.
  const page = await charts("customers");
  await in3d(page);
  await expect(page, isOpen, true);
  const turn = (key, times) => page.run(async (name, count) => {
    const canvas = document.querySelector(".stage3d canvas");
    for (let i = 0; i < count; i++) canvas.dispatchEvent(new KeyboardEvent("keydown", { key: name }));
  }, key, times);
  for (const [width, height] of [[1400, 900], [900, 700], [420, 800]]) {
    await page.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
    for (const key of ["ArrowLeft", "ArrowUp", "ArrowRight", "ArrowDown"]) {
      await turn(key, 20);
      const look = () => page.run(() => {
        const canvas = document.querySelector(".stage3d canvas");
        const area = canvas.getBoundingClientRect();
        const texts = [...document.querySelectorAll(".labels span:not([hidden])")];
        const outside = texts.filter((text) => {
          const box = text.getBoundingClientRect();
          return box.left < area.left - 1 || box.right > area.right + 1 || box.top < area.top - 1 || box.bottom > area.bottom + 1;
        });
        const boxes = texts.filter((text) => !text.matches(".top")).map((text) => [text.textContent, text.getBoundingClientRect()]);
        const touch = (a, b) => a.left < b.right && b.left < a.right && a.top + 2 < b.bottom && b.top + 2 < a.bottom;
        const covered = boxes.flatMap(([name, box], i) => (
          boxes.slice(0, i).filter(([, other]) => touch(box, other)).map(([other]) => `${other}, ${name}`)));
        const stretch = (canvas.width / canvas.height) / (area.width / area.height);
        return { outside: outside.map((text) => text.textContent), covered, isTrue: Math.abs(stretch - 1) < 0.01 };
      });
      const good = { outside: [], covered: [], isTrue: true };
      let found;
      // The picture turns for a moment, and longer on a computer without a graphics card.
      for (let i = 0; i < 8; i++) {
        await sleep(700);
        found = await look();
        if (isDeepStrictEqual(found, good)) break;
      }
      assert.deepEqual(found, good, `${width} ${key}`);
    }
  }
});

test("a click on a bar or on a block opens exactly its records", async () => {
  const page = await charts("orders");
  const count = async () => {
    await page.wait('[aria-label="Records of orders"] .grid-row:not(.waiting)');
    await expect(page, () => / of |record/.test(document.querySelector("#count").textContent), true);
    return page.text("#count");
  };
  const expected = async () => page.run(async () => {
    const { call } = await import("/session.js");
    const where = document.querySelector("#filter").value;
    return Number((await call("/api/query", { query: `orders | where ${where} | agg count()` })).rows[0][0]).toLocaleString("en-US");
  });
  await in3d(page);
  await expect(page, isOpen, true);
  await page.run(() => document.querySelector(".first .stage3d").scrollIntoView());
  // The lower end of the line of the highest block is just above this block.
  const [x, y] = await page.run(() => {
    const top = document.querySelector(".labels .top");
    const box = top.getBoundingClientRect();
    return [top.classList.contains("right") ? box.right : box.left, box.bottom + 16];
  });
  for (const type of ["mousePressed", "mouseReleased"]) {
    await page.send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 });
  }
  const text = await count();
  assert.match(await page.run(() => document.querySelector("#filter").value), /status.*shipped/);
  assert.ok(text.startsWith(await expected()), text);
});

test("the 3D view stays correct when the measure and the split change while it turns", async () => {
  const page = await charts("orders");
  await page.send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false });
  await in3d(page);
  await expect(page, isOpen, true);
  const box = await page.run(() => {
    document.querySelector(".first").scrollIntoView();
    // Each drawn frame must have the proportions of its place on the screen.
    window.wrong = 0;
    window.frames = 0;
    const draw = WebGL2RenderingContext.prototype.clearColor;
    WebGL2RenderingContext.prototype.clearColor = function (...color) {
      const { canvas } = this;
      window.frames++;
      if (Math.abs(canvas.width / canvas.height / (canvas.clientWidth / canvas.clientHeight) - 1) > 0.01) window.wrong++;
      return draw.apply(this, color);
    };
    const { x, y, width, height } = document.querySelector(".stage3d canvas").getBoundingClientRect();
    return { x: x + width / 2, y: y + height / 2 };
  });
  const mouse = (type, x) => page.send("Input.dispatchMouseEvent", { type, x, y: box.y, button: "left", buttons: 1, clickCount: 1 });
  await mouse("mousePressed", box.x);
  const measures = ["", "total", "", "total", "", "total", ""];
  const splits = ["status", "customer.country", "status", "", "customer.country", "status", "customer.country"];
  for (const [i, measure] of measures.entries()) {
    await page.run((value) => {
      const select = document.querySelector("#measure");
      select.value = value;
      select.dispatchEvent(new Event("change"));
    }, measure);
    await page.run((value) => {
      const select = document.querySelector("#split");
      select.value = value;
      select.dispatchEvent(new Event("change"));
    }, splits[i]);
    // Some changes come before the answer to the last one, and some after it.
    for (let step = 0; step < 4; step++) {
      await mouse("mouseMoved", box.x + (i % 2 ? -1 : 1) * step * 12);
      await sleep(i * 12);
    }
  }
  // The hand still has the picture after the last answer.
  await page.wait(".analysis:not([aria-busy])");
  const place = () => document.querySelector(".labels .row").style.transform;
  const before = await page.run(place);
  await mouse("mouseMoved", box.x + 90);
  await sleep(400);
  assert.notEqual(await page.run(place), before);
  await mouse("mouseReleased", box.x + 90);
  await page.wait(".analysis:not([aria-busy])");
  await expect(page, isOpen, true);
  await sleep(400);
  const found = await page.run(() => ({
    wrong: window.wrong, hasFrames: window.frames > 10, stages: document.querySelectorAll(".stage3d").length,
    what: document.querySelector(".first article .note").textContent.split(" by ")[0],
    top: document.querySelector(".labels .top strong").textContent,
  }));
  assert.match(await page.text(".first article .note"), /and customer country\./);
  // A field with a name for each record cannot split a chart, and the next choice works again.
  const split = (value) => page.run((value) => {
    const select = document.querySelector("#split");
    select.value = value;
    select.dispatchEvent(new Event("change"));
  }, value);
  const highest = await page.run(async () => {
    document.querySelector(".first summary").click();
    await new Promise((done) => setTimeout(done, 100));
    const cells = [...document.querySelectorAll(".first .numbers td")];
    return Math.max(...cells.map((cell) => Number(cell.textContent.replaceAll(",", "")))).toLocaleString("en-US");
  });
  assert.deepEqual(found, { wrong: 0, hasFrames: true, stages: 1, what: "Number of records", top: highest });
  await split("customer.name");
  await expect(page, () => /cannot split by/.test(document.querySelector(".first").textContent), true);
  await split("status");
  await page.wait(".first .stage3d");
  assert.deepEqual(page.console, []);
});

test("reduced motion shows the 3D view at once and draws no more frames", async () => {
  const page = await charts("orders");
  await page.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] });
  const frames = await page.run(async () => {
    let count = 0;
    const draw = WebGL2RenderingContext.prototype.clearColor;
    WebGL2RenderingContext.prototype.clearColor = function (...color) {
      count++;
      return draw.apply(this, color);
    };
    document.querySelector(".first .tabs button:last-child").click();
    await new Promise((done) => setTimeout(done, 1500));
    return [count, document.querySelector(".labels").style.opacity];
  });
  assert.ok(frames[0] >= 1 && frames[0] <= 2, `${frames[0]} frames`);
  assert.equal(frames[1], "1");
});

test("WEB-15: names of categories in the charts are only text", async () => {
  const page = await open("orders");
  const hostile = `<img src=x onerror="window.attacked=1">' or 1 = 1`;
  await page.run(async (name) => {
    const { call } = await import("/session.js");
    const choices = ["open", "paid", "shipped", "refunded", name];
    const changes = [5, 6].map((id) => ({ op: "update", collection: "orders", id, record: { status: name } }));
    await call("/api/write", { changes: [{ op: "set_choices", collection: "orders", field: "status", choices }, ...changes] });
  }, hostile);
  await page.click(".stage > header .tabs button:nth-of-type(2)");
  await page.wait(".first .chart");
  await allCharts(page);
  assert.ok((await page.text(".charts")).includes(hostile));
  await in3d(page);
  await expect(page, isOpen, true);
  assert.equal(await page.run(() => document.querySelectorAll(".analysis :is(img, script, a, iframe)").length), 0);
  assert.equal(await page.run(() => window.attacked), undefined);
  // The name is a value in the filter, and never a part of the query.
  await page.run((name) => [...document.querySelectorAll(".bars button")]
    .find((bar) => bar.textContent.includes(name)).click(), hostile);
  await page.wait('[aria-label="Records of orders"] .grid-row:not(.waiting)');
  await expect(page, () => document.querySelector("#count").textContent, "2 records");
});

test("the menu closes before its action opens a window, and the window has the focus", async () => {
  const page = await open("orders");
  const isOpen = () => page.run(() => !!document.querySelector(".actions .menu:popover-open"));
  await page.click(".actions span button");
  assert.equal(await isOpen(), true);
  await page.click("#rename");
  await page.wait("dialog[open]");
  assert.equal(await isOpen(), false);
  assert.equal(await page.run(() => !!document.activeElement.closest("dialog")), true);
});

test("the picture of the first page stops, and it leaves with the page", async () => {
  const page = await browser.open(app.found, await browser.newContext());
  pages.add(page);
  await page.send("Page.bringToFront");
  await page.wait(".scene canvas");
  await sleep(1500);
  const frames = await page.run(async () => {
    window.canvas = document.querySelector(".scene canvas");
    let count = 0;
    const real = requestAnimationFrame;
    window.requestAnimationFrame = (work) => {
      count++;
      return real(work);
    };
    await new Promise((resolve) => setTimeout(resolve, 400));
    return count;
  });
  assert.equal(frames, 0);
  await page.signIn("anna");
  await page.wait("#who");
  assert.equal(await page.run(() => window.canvas.getContext("webgl2").isContextLost()), true);
});

test("WEB-07: after the time of a session, only the same person comes back to the same place", async () => {
  const page = await open("orders");
  const endSession = (minutes = 31) => page.run(async (minutes) => {
    const { call } = await import("/session.js");
    // The server forgets the session, as after 30 minutes.
    await call("/api/sign-out");
    const now = Date.now;
    Date.now = () => now() + minutes * 60_000;
    await call("/api/me").catch(() => {});
  }, minutes);
  await filter(page, "total > 300");
  await expect(page, () => document.querySelector("#count").textContent !== "31,500 records", true);
  await endSession();
  await page.wait("#name");
  // WEB-24: no data stays on the page.
  assert.equal(await page.run(() => document.querySelector(".grid, .side, .panel")), null);
  assert.match(await page.text("#error"), /Your session ended/);
  await page.signIn("anna");
  await page.wait('[aria-label="Records of orders"] .grid-row:not(.waiting)');
  // The collection is open again, but without the filter, because its text can have data.
  assert.equal(await page.run(() => document.querySelector("#filter").value), "");
  await expect(page, () => document.querySelector("#count").textContent, "31,500 records");

  await page.click(".side button:nth-of-type(2)");
  await page.type("#query", "orders | take 3");
  await endSession();
  await page.signIn("anna");
  await page.wait("#query");
  assert.equal(await page.run(() => document.querySelector("#query").value), "");

  await page.type("#query", "orders | take 3");
  await endSession();
  await page.wait("#name");
  const shown = await page.run(() => [document.documentElement.outerHTML, document.title, location.href,
    JSON.stringify(history.state), document.querySelector("#name").value].join(" "));
  assert.ok(!shown.includes("take 3") && !shown.includes("anna"), shown);
  // Another person does not see where the first one was, and the first one does not come back there later.
  await page.signIn("bo");
  await page.wait(".grid-row:not(.waiting)");
  assert.equal(await page.text("#title"), "customers");
  await endSession();
  await page.signIn("anna");
  await page.wait(".grid-row:not(.waiting)");
  assert.equal(await page.text("#title"), "customers");

  // The session ends before its time, for example because the account is gone.
  await page.click(".side button:nth-of-type(2)");
  await page.type("#query", "orders | take 3");
  await endSession(0);
  await page.signIn("anna");
  await page.wait(".grid-row:not(.waiting)");
  assert.equal(await page.text("#title"), "customers");
});

test("a person can change the password", async () => {
  const page = await signIn("bo");
  const next = "another shop sentence 8";
  const change = async (old, first, second = first) => {
    await page.wait("dialog.password");
    await page.type("#old-password", old);
    await page.type("#new-password", first);
    await page.type("#again-password", second);
    await page.click("dialog.password .main");
  };
  const problem = async (text) => {
    await page.wait("dialog.password .problem:not([hidden])");
    assert.match(await page.text("dialog.password .problem"), text);
  };
  await page.click('[title="Your account"]');
  await page.click(".foot .menu button");
  await change(PASSWORD, next, `${next}9`);
  await problem(/two new passwords are different/);
  await change("a wrong password", next);
  await expect(page, () => /old password is not correct/.test(document.querySelector("dialog.password .problem").textContent), true);
  // No password stays in the form.
  assert.equal(await page.run(() => [...document.querySelectorAll("dialog [type=password]")].map(({ value }) => value).join("")), "");
  await change(PASSWORD, next);
  await page.wait("#name");
  assert.match(await page.text("#error"), /Your password is changed/);
  await page.signIn("bo");
  await expect(page, () => /not correct/.test(document.querySelector("#error")?.textContent), true);
  await page.signIn("bo", next);
  await page.wait("#who");
});
