// The session of the page. The proof is only in this module, and never in the storage of the browser.
// The browser stores one private key for this address, and no script can read it.

const PURPOSE = "lobster web: continue a session";
const ALGORITHM = { name: "ECDSA", namedCurve: "P-256" };
// The server refuses a proof after 15 minutes. The page gets a new one before that.
const RENEW = 13 * 60 * 1000;
// A page that nobody touches asks this often if its session is over.
const LOOK_AGAIN = 60 * 1000;
const TICK = 5000;
// Without a confirmation for this time, the page covers its data.
const MOST = LOOK_AGAIN + 2 * TICK;
// A check without an answer in this time has failed.
const ANSWER_TIME = 5000;
// After this time without a confirmation, one more failed check removes the data from the page. Until
// then, an unsaved edit stays behind the cover.
const GIVE_UP = 5 * 60 * 1000;
// A port without a program refuses a connection at once.
const REFUSED = 1000;
// The server ends a session after this time without a request.
const IDLE = 30 * 60 * 1000;
// It ends a session after this time in all cases.
export const LONGEST = 12 * 60 * 60 * 1000;
let proof = "";
let proofStart = null;
let renewal = null;
/** The key during a sign-out that the server did not confirm yet. */
let leaving = null;
/** A sign-out started, and the server did not confirm it yet. */
let isEnding = false;
/** Stops with the session. An answer for an earlier session never reaches a screen. */
let current = new AbortController();
/** When the page sent the last request that confirmed this session, or null without data on the page. */
let known = null;
/** The same for the last request that the server counts as a use. */
let used = null;
/** When the person signed in. */
let started = null;
let checking = null;
let isCovered = false;
/** All tabs of this address. They share one session, so its end must reach each of them. */
const tabs = new BroadcastChannel("lobster-session");
let isLost = false;
let isLeaving = false;
addEventListener("pagehide", () => (isLeaving = true));
addEventListener("pageshow", () => (isLeaving = false));

export class Failure extends Error {
  constructor(status, answer) {
    super(answer?.error?.message ?? "The web server does not answer. Is it running?");
    this.status = status;
    this.code = answer?.error?.code;
    this.hint = answer?.error?.hint;
    this.start = answer?.error?.start;
    this.end = answer?.error?.end;
  }
}

/** The time on two clocks. The first one can stand still while the computer sleeps, and a person can set the second one. */
export const clocks = () => [performance.now(), Date.now()];
const since = (start) => clocks().map((time, i) => time - start[i]);

/** The time since `start`, on the clock that shows more. */
export const elapsed = (start) => Math.max(...since(start));

/** The same for a confirmation. After a step back of the time of day, nobody knows how old it is. */
function age(start) {
  if (!start) return Infinity;
  const [steady, day] = since(start);
  return day < steady - TICK ? Infinity : Math.max(steady, day);
}

/** The time of the session is over, also without an answer of the server. */
function isOver() {
  return Boolean(used && elapsed(used) >= IDLE) || Boolean(started && elapsed(started) >= LONGEST);
}

/**
 * The server is gone. The page sends nothing more: another program can have the port now. The data
 * stays readable only after a refused connection. After all else, something can be there that answers.
 */
function lose(wasWrite, isRefused) {
  if (!isLost && !isLeaving) {
    isLost = true;
    proof = "";
    dispatchEvent(new CustomEvent("lobster-lost", { detail: { wasWrite } }));
    // Behind a cover, nobody reads the data any more, and nothing can confirm the session now.
    if (!isRefused || isCovered) drop();
  }
  return new Failure(0);
}

/** Sends a request. A `Blob` goes out as it is, and `isWrite` marks one that can save something. */
async function send(path, body, signal, session) {
  if (isLost) throw new Failure(0);
  const isFile = body instanceof Blob;
  const isWrite = path === "/api/write" || Boolean(body.isWrite);
  const asked = clocks();
  let answer;
  try {
    answer = await fetch(path, {
      method: "POST",
      headers: {
        "Content-Type": isFile ? "application/octet-stream" : "application/json",
        "X-Lobster-Proof": proof,
      },
      body: isFile ? body : JSON.stringify(body),
      cache: "no-store",
      // The browser does not follow it, and the page sees that something answered.
      redirect: "manual",
      // A write goes on: without its answer, nobody knows if the server saved it.
      signal: isWrite ? signal : AbortSignal.any([session, signal].filter(Boolean)),
    });
  } catch (error) {
    // The page stopped this request, for example because a newer one replaces it.
    if (signal?.aborted || session.aborted) throw error;
    // The browser gives no reason. A refusal comes at once, and a connection that breaks usually later.
    throw lose(isWrite, elapsed(asked) < REFUSED);
  }
  // This address belongs to an earlier start of the program, or another program answers.
  if (answer.status === 421 || answer.type === "opaqueredirect") throw lose(isWrite, false);
  if (!answer.ok) {
    throw new Failure(answer.status, await answer.json().catch(() => null));
  }
  return answer;
}

/** The answer can arrive after the end of the session that asked. Then nobody gets it. */
async function read(path, body, signal, kind = "json", session = current.signal) {
  try {
    const content = await (await send(path, body, signal, session))[kind]();
    checkOpen(session);
    signal?.throwIfAborted();
    return content;
  } catch (error) {
    checkOpen(session);
    throw error;
  }
}

function checkOpen(session) {
  if (session.aborted) throw new Failure(401, { error: { message: "This session is over." } });
}

/** Sends a request of a person who is signed in. Returns the answer: "json", "text" or "blob". */
export function call(path, body = {}, signal, kind) {
  return ask(path, body, signal, kind, current.signal);
}

/**
 * The requests of one screen. Make one with the screen, ask only with its `call`, and `stop()` it with
 * the screen. After that, or after the end of the session, it sends nothing and gives no answer.
 * For a write, use the function `call`: its answer matters also when the screen is gone.
 */
export class Requests {
  #end = new AbortController();
  #session = current.signal;
  /** Stops with the screen or with the session. */
  signal = AbortSignal.any([this.#end.signal, this.#session]);

  /** Use this between two steps that wait: it throws when the screen is gone. */
  check() {
    this.signal.throwIfAborted();
  }

  async call(path, body = {}, signal = null, kind = "json") {
    this.check();
    const both = AbortSignal.any([this.signal, signal].filter(Boolean));
    return ask(path, body, both, kind, this.#session);
  }

  stop() {
    this.#end.abort();
  }
}

async function ask(path, body, signal, kind, session) {
  if (age(proofStart) > RENEW) await resume();
  let content;
  let asked = clocks();
  try {
    checkOpen(session);
    content = await read(path, body, signal, kind, session);
  } catch (error) {
    // After a sleep of the computer, the proof can be too old. The server did nothing yet, so the
    // request can go out again, also a write.
    if (session.aborted || !(error instanceof Failure) || error.status !== 401) throw error;
    const isBack = await resume();
    checkOpen(session);
    if (!isBack) {
      if (!isEnding) tellEnd(error);
      throw error;
    }
    asked = clocks();
    content = await read(path, body, signal, kind, session);
  }
  if (known) used = asked;
  confirm(asked);
  tabs.postMessage({ alive: asked[1], isUse: true });
  return content;
}

/** The server gives no reason for the end. Only the page can know that the time was over, and not the account. */
function tellEnd(error) {
  dispatchEvent(new CustomEvent("lobster-signed-out", { detail: { error, isByTime: isOver() } }));
}

/** The name of the person, and a value that no other account ever has, also not one with the same name. */
export async function whoIsIt() {
  const asked = clocks();
  const { name, account, age: seconds } = await call("/api/me");
  started = asked.map((time) => time - seconds * 1000);
  return { name, account };
}

/** The server knew the session, for a request from the time `asked`. The answer can be much later. */
function confirm(asked) {
  if (known && asked[0] >= known[0]) known = asked;
}

/** Drops all that runs for the session of this page. */
function stopSession() {
  current.abort();
  current = new AbortController();
  renewal = known = used = started = null;
}

tabs.onmessage = ({ data }) => {
  if (data.alive) {
    const late = Date.now() - data.alive;
    if (!known || late < 0) return;
    const asked = [performance.now() - late, data.alive];
    if (data.isUse && asked[1] > used[1]) used = asked;
    // A tab that was frozen gets old messages, and they confirm nothing.
    if (late < ANSWER_TIME) confirm(asked);
    return;
  }
  if (isEnding) return;
  stopSession();
  proof = "";
  dispatchEvent(new CustomEvent("lobster-other-tab", { detail: data }));
};

/** Hides the data until the server confirms the session. The data and unsaved edits stay behind it. */
export function cover(text = "Checking your session") {
  if (!known) return;
  isCovered = true;
  dispatchEvent(new CustomEvent("lobster-cover", { detail: text }));
}

/** Use this only for a page without data. After a confirmation, this module does it. */
export function uncover() {
  isCovered = false;
  dispatchEvent(new CustomEvent("lobster-cover", { detail: null }));
}

/** Nobody confirms the session, so its data must leave the page. The key stays for a new try. */
function drop() {
  const isByTime = isOver();
  stopSession();
  proof = "";
  dispatchEvent(new CustomEvent("lobster-unconfirmed", { detail: { isByTime } }));
}

/**
 * Asks if the session is over, so that its data does not stay on a page that nobody touches. The
 * server does not count this as a use. One tab asks for all of them.
 */
function check() {
  if (!known) return;
  if (checking) {
    // The timer of the browser can stand still during a sleep of the computer.
    if (age(checking.asked) > ANSWER_TIME) checking.stop.abort();
    return;
  }
  const mine = { asked: clocks(), stop: new AbortController() };
  checking = mine;
  look(mine).finally(() => checking === mine && (checking = null));
}

async function look({ asked, stop }) {
  const session = current.signal;
  // The last chance of an edit behind the cover.
  const isLast = isCovered && age(known) > GIVE_UP;
  try {
    await read("/api/challenge", {}, AbortSignal.any([stop.signal, AbortSignal.timeout(ANSWER_TIME)]));
    // After a sleep of the computer, the answer says nothing about now.
    if (age(asked) > ANSWER_TIME) throw new Failure(0);
  } catch (error) {
    if (session.aborted || isLost) return;
    if (error.status === 401) tellEnd(error);
    else if (isLast) drop();
    else cover("The server does not confirm your session. This page asks again.");
    return;
  }
  confirm(asked);
  tabs.postMessage({ alive: asked[1] });
  if (isCovered && isSeen()) uncover();
}

/** A page with the focus is in use, also when the browser still calls it hidden. */
export function isSeen() {
  return document.visibilityState === "visible" || document.hasFocus();
}

/** Somebody comes back to the page. */
function comeBack() {
  if (!known) return;
  cover();
  if (isLost || isOver()) drop();
  else check();
}

setInterval(() => {
  if (!known) return;
  // The page behind the message of a stopped server stays for a person who copies an edit, but not
  // longer than a session.
  if (isOver() || (isLost && isCovered)) return drop();
  if (isLost) return;
  if (age(known) > MOST) cover();
  if (age(known) > LOOK_AGAIN || (isCovered && isSeen())) check();
}, TICK);

// The cover comes when the page goes out of sight, so the first picture after a return has no data.
document.addEventListener("visibilitychange", () => (document.visibilityState === "visible" ? comeBack() : cover()));
document.addEventListener("freeze", () => cover());
addEventListener("pagehide", () => cover());
document.addEventListener("resume", comeBack);
addEventListener("pageshow", ({ persisted }) => persisted && comeBack());
// The browser can miss the event of a return, or send it late.
const notice = () => known && (isCovered || age(known) > LOOK_AGAIN) && comeBack();
addEventListener("focus", notice);
addEventListener("pointerdown", notice, true);
addEventListener("keydown", notice, true);

/** Gets a new proof for the session. Returns false when the person must sign in. */
export function resume() {
  if (!renewal) {
    const mine = renew().finally(() => renewal === mine && (renewal = null));
    renewal = mine;
  }
  return renewal;
}

async function renew() {
  const session = current.signal;
  try {
    const { challenge } = await read("/api/challenge", {});
    const key = leaving ?? (await stored((keys) => keys.get("browser"), "readonly"));
    if (!key) return false;
    const text = new TextEncoder().encode(`${PURPOSE}\n${location.origin}\n${challenge}`);
    const signature = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, key, text);
    const asked = clocks();
    ({ proof } = await read("/api/resume", { challenge, signature: hex(signature) }, undefined, "json", session));
    proofStart = asked;
    // During a sign-out, there is no data on the page.
    if (!isEnding) known ??= used ??= asked;
    confirm(asked);
    return true;
  } catch (error) {
    // The person must know why the session ended when another program changed the cookies.
    const isExpected = error.status === 401 && error.code !== "cookies_changed";
    if (error instanceof Failure && !isExpected) throw error;
    return false;
  }
}

/** Says if this browser has all that a session needs. Nothing replaces a missing part. */
export function canSignIn() {
  return isSecureContext && Boolean(globalThis.crypto?.subtle && globalThis.indexedDB);
}

/** Makes a new key and signs in. Without a place for the key, there is no sign-in. */
export async function signIn(name, password) {
  stopSession();
  const pair = await crypto.subtle.generateKey(ALGORITHM, false, ["sign"]);
  await stored((keys) => keys.put(pair.privateKey, "browser"), "readwrite");
  const browser = hex(await crypto.subtle.exportKey("raw", pair.publicKey));
  const asked = clocks();
  const answer = await read("/api/sign-in", { name, password, browser });
  proof = answer.proof;
  known = used = started = proofStart = asked;
  // The cookie of another person can be new now, so no tab may go on with the data of the last one.
  tabs.postMessage("started");
  return answer.name;
}

/**
 * Ends the session on the server. Without its confirmation, this throws, and the page can call it
 * again: the key leaves the storage at once, and stays in the memory of this page until then.
 */
export async function signOut() {
  // At another try, a tab can have a new session already. Its key and its data stay.
  if (!isEnding) {
    isEnding = true;
    stopSession();
    tabs.postMessage("left");
    leaving = (await stored((keys) => keys.get("browser"), "readonly").catch(() => null)) ?? null;
    await removeKey();
  }
  try {
    await call("/api/sign-out");
  } catch (error) {
    // The server does not know this session any more, so it is over.
    if (!(error instanceof Failure) || error.status !== 401) throw error;
  }
  proof = "";
  leaving = null;
  isEnding = false;
}

/** Removes the key and the proof of this browser. */
export async function forget() {
  stopSession();
  proof = "";
  leaving = null;
  isEnding = false;
  await removeKey();
}

/** The session is over on the server. This tells all tabs at once. */
export function endAll(isByTime = false) {
  tabs.postMessage(isByTime ? "expired" : "ended");
  return forget();
}

async function removeKey() {
  await new Promise((resolve) => {
    const request = indexedDB.deleteDatabase("lobster");
    request.onsuccess = request.onerror = request.onblocked = resolve;
  });
}

function hex(buffer) {
  return Array.from(new Uint8Array(buffer), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function stored(work, mode) {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open("lobster", 1);
    open.onupgradeneeded = () => open.result.createObjectStore("keys");
    open.onerror = () => reject(open.error);
    open.onsuccess = () => {
      const change = open.result.transaction("keys", mode);
      const request = work(change.objectStore("keys"));
      change.oncomplete = () => {
        open.result.close();
        resolve(request.result);
      };
      change.onabort = () => {
        open.result.close();
        reject(change.error);
      };
    };
  });
}
