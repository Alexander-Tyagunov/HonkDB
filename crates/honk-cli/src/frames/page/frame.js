// The page of a live frame. It swaps its pass for a session, draws the numbers and asks again. It is
// the last part of one script, so it uses the views and the small tools of the parts before it.
//
// The page asks each 30 seconds if it may still show the chart. After a refusal, or after 60 seconds
// without a good answer, it clears itself and asks nothing more.

const CHECK_TIME = 30_000;
const LOST_TIME = 60_000;
const RETRY_TIME = 5_000;
const ANSWER_TIME = 50_000;
/** A smaller change of the size only scales the picture. */
const NEW_LAYOUT = 0.05;
const GONE = "This chart is not available now. Load the page again to see it.";

// The pass leaves the address before anything else happens, so it is in no history.
const id = location.pathname.split("/").pop();
const pass = location.hash.slice(1);
history.replaceState(null, "", location.pathname);

const [title, state, view, note] = ["title", "state", "view", "note"].map((name) => document.getElementById(name));

/**
 * A moment on two clocks. The first one also goes on while a computer sleeps, but a person can set it
 * back. Nobody can set the second one, but it can stop while a computer sleeps.
 */
function moment() {
  return [Date.now(), performance.now()];
}

/** The milliseconds since a moment, by the clock that says more. */
function since(then) {
  return Math.max(...moment().map((now, i) => now - then[i]));
}

/** A time to do something, `wait` milliseconds from now. */
const after = (wait) => ({ from: moment(), wait });
const isDue = ({ from, wait }) => since(from) >= wait;

let session = "";
/** The start of the last request with a good answer. */
let good = moment();
let isOver = false;
let isBusy = false;
let nextData = after(0);
let nextCheck = after(0);
let shown = null;
/** The number of the result that the page shows. */
let result = 0;
let size = [0, 0];
let drawing = null;
let resizing = 0;

/** The server refused the page for ever. */
class Refused extends Error {}

async function post(path, body) {
  const headers = { "Content-Type": "application/json", ...(session && { Authorization: `Bearer ${session}` }) };
  const response = await fetch(path, {
    method: "POST", headers, body: JSON.stringify({ frame: id, ...body }), cache: "no-store", credentials: "omit",
    redirect: "error", signal: AbortSignal.timeout(ANSWER_TIME),
  });
  if ([429, 503].includes(response.status)) throw new Error("busy");
  if (!response.ok) throw new Refused();
  return response.json();
}

function say(text) {
  state.textContent = text;
  state.hidden = !text;
}

function show(element, text) {
  element.textContent = text;
  element.hidden = !text;
}

function clearView() {
  hideTip();
  drawing?.stop?.();
  drawing = null;
  view.replaceChildren();
}

function end() {
  isOver = true;
  session = "";
  shown = null;
  clearInterval(clock);
  clearTimeout(resizing);
  watch.disconnect();
  clearView();
  show(title, "");
  show(note, "");
  // The browser keeps the last text that a pattern fits, for example a number. Now this is an empty one.
  /^/.test("");
  say(GONE);
}

const measure = () => [Math.max(view.clientWidth, 1), Math.max(view.clientHeight, 1)];

const VIEWS = {
  flat(data, name) {
    view.append(paint(data, name));
  },
  blocks(data) {
    drawing = new Stage(blocksOf(data), null);
    view.append(drawing.works ? drawing.element : tableOfBlocks(data));
  },
  records(data) {
    drawing = new Cloud(data, (i) => linesOf(data, i));
    if (drawing.works) view.append(drawing.element, ...legendOf(data, drawing));
    else view.append(...tableOfRecords(data));
  },
};

function draw(answer) {
  // The same numbers stay as they are, so a view that a reader turned does not jump back.
  const text = JSON.stringify([answer.title, answer.view, answer.data]);
  if (text === shown) return;
  clearView();
  show(title, answer.title);
  const about = answer.note || (answer.data.note ? `${answer.data.note}.` : "");
  show(note, [about, answer.rounding].filter(Boolean).join(" "));
  view.classList.toggle("solid", answer.view !== "flat");
  VIEWS[answer.view](answer.data, answer.title);
  shown = text;
}

/** Runs one request. Only its start counts as the last good moment. */
async function ask(work, retry) {
  if (isBusy || isOver) return;
  isBusy = true;
  const start = moment();
  try {
    await work();
    good = start;
  } catch (error) {
    if (error instanceof Refused) end();
    else retry();
  } finally {
    isBusy = false;
  }
}

async function load() {
  size = measure();
  const answer = await post("/data", { width: size[0], height: size[1] });
  // The page can have ended while the answer was on its way.
  if (isOver) return;
  draw(answer);
  ({ result } = answer);
  say("");
  nextData = after(answer.next * 1000);
  nextCheck = after(CHECK_TIME);
}

async function check() {
  const { is_old: isOld } = await post("/check", { result });
  if (isOld) {
    // Nobody may read the old numbers any more, perhaps. So this is not a good answer, and the page
    // clears itself when the new numbers do not come in time.
    nextData = after(0);
    throw new Error("old");
  }
  nextCheck = after(CHECK_TIME);
}

function tick() {
  if (isOver) return;
  if (since(good) > LOST_TIME) end();
  else if (!session || isBusy) return;
  else if (isDue(nextData)) ask(load, () => { nextData = after(RETRY_TIME); });
  else if (shown && isDue(nextCheck)) ask(check, () => { nextCheck = after(RETRY_TIME); });
}

const watch = new ResizeObserver(() => {
  if (!shown || view.classList.contains("solid")) return;
  const isNear = measure().every((side, i) => Math.abs(side / size[i] - 1) < NEW_LAYOUT);
  clearTimeout(resizing);
  if (!isNear) resizing = setTimeout(() => { nextData = after(0); tick(); }, 400);
});
const clock = setInterval(tick, 1000);
document.addEventListener("visibilitychange", tick);

document.body.append(tip);
if (pass) {
  watch.observe(view);
  ask(async () => {
    ({ session } = await post("/session", { pass }));
  }, end).then(tick);
} else {
  end();
}
