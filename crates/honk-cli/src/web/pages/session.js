// The session of the page. The proof is only in this module, and never in the storage of the browser.
// The browser stores one private key for this address, and no script can read it.

const PURPOSE = "honk web: continue a session";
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
// A little less than the time of a challenge on the server.
const CHALLENGE = 25 * 1000;
// The server ends a session after this time without a request.
const IDLE = 30 * 60 * 1000;
// It ends a session after this time in all cases.
export const LONGEST = 12 * 60 * 60 * 1000;
let proof = "";
/** Names the session that the data of this page comes from. It gives no access. All tabs share one
 * cookie, so another person can sign in while this page still has the data of the last one. */
let own = "";
let proofStart = null;
let renewal = null;
/** The private key of this session. No script can read it. Another tab can remove the one in the storage,
 * so the page keeps its own until the session ends. */
let kept = null;
/** The key during a sign-out that the server did not confirm yet. */
let leaving = null;
/** A sign-out started, and the server did not confirm it yet. */
let isEnding = false;
/** Stops with the session. An answer for an earlier session never reaches a screen. */
let current = new AbortController();
/** The signals of the sessions that ended because of a new sign-in, in this tab or another one. */
const replaced = new WeakSet();
/** The sign-in of this page that is under way: true when it succeeds. */
let entering = null;
/** Another tab reported a sign-in or an end during the sign-in of this page. */
let inDoubt = false;
/** When the page sent the last request that confirmed this session, or null without data on the page. */
let known = null;
/** The same for the last request that the server counts as a use. */
let used = null;
/** When the person signed in. */
let started = null;
let checking = null;
/** What leaves the page only after a yes of the server, such as the file of an export. */
const waiting = new Set();
let isCovered = false;
/** When somebody last came back to this page. A question from before that does not uncover it. */
let returned = null;
/** When a person last pressed a key or a button in this page. */
let touched = null;
/** All tabs of this address. They share one session, so its end must reach each of them. */
const tabs = new BroadcastChannel("honk-session");
let isLost = false;
/** The number of writes without an answer. Another request can be the first to find out that the server is gone. */
let writes = 0;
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

/** The style sheet hides all data at once. Each end of a session starts with this, because the steps
 * after it can fail. */
function hide() {
  document.documentElement.classList.add("covered");
}

/**
 * The server is gone. The page sends nothing more: another program can have the port now. The data
 * stays readable only after a refused connection. After all else, something can be there that answers.
 */
function lose(isRefused) {
  if (!isLost && !isLeaving) {
    // Behind a cover, nobody reads the data any more, and nothing can confirm the session now.
    const isOut = !isRefused || isCovered;
    if (isOut) hide();
    isLost = true;
    proof = "";
    kept = null;
    dispatchEvent(new CustomEvent("honk-lost", { detail: { wasWrite: writes > 0 } }));
    if (isOut) drop();
    waiting.forEach((one) => one.fail(new Failure(0)));
  }
  return new Failure(0);
}

/** Sends a request. A `Blob` and a text with JSON go out as they are, and `isWrite` marks one that can save something. */
async function send(path, body, signal, session) {
  if (isLost) throw new Failure(0);
  if (path !== "/api/write" && !body.isWrite) return exchange(path, body, signal, session, false);
  writes++;
  try {
    return await exchange(path, body, signal, session, true);
  } finally {
    writes--;
  }
}

async function exchange(path, body, signal, session, isWrite) {
  const isFile = body instanceof Blob;
  const asked = clocks();
  let answer;
  try {
    answer = await fetch(path, {
      method: "POST",
      headers: {
        "Content-Type": isFile ? "application/octet-stream" : "application/json",
        "X-Honk-Proof": proof,
        // The server refuses a request with the data of one person and the cookie of another one.
        ...(own && { "X-Honk-Session": own }),
      },
      body: isFile || typeof body === "string" ? body : JSON.stringify(body),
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
    throw lose(elapsed(asked) < REFUSED);
  }
  // This address belongs to an earlier start of the program, or another program answers.
  if (answer.status === 421 || answer.type === "opaqueredirect") throw lose(false);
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

/** The code of an error when a new sign-in took the place of the session. */
export const REPLACED = "session_replaced";

function checkOpen(session) {
  if (!session.aborted) return;
  const code = replaced.has(session) ? REPLACED : undefined;
  throw new Failure(401, { error: { code, message: "This session is over." } });
}

/** 256 bits, as the server writes them. */
const isValue = (text) => typeof text === "string" && /^[0-9a-f]{64}$/.test(text);

/**
 * Reads an answer that confirms a session: the value `name`, and the name of the session. A program
 * that took the port can answer 200 to everything, so an answer in another form is not from the server.
 */
async function readNamed(path, body, name, signal, session = current.signal) {
  const text = await read(path, body, signal, "text", session);
  let answer = null;
  try {
    answer = JSON.parse(text);
  } catch {
    // It is no JSON, so it has no value.
  }
  if (!isValue(answer?.[name]) || !isValue(answer.session)) throw lose(false);
  return answer;
}

/**
 * Reads a file of the program that is the same for everybody. `hash` is its SHA-256, in a script that came with
 * the page. Another program on the port gets no cookie and no proof, and nothing of its answer reaches a screen.
 */
export async function readFile(path, hash) {
  if (isLost) throw new Failure(0);
  const asked = clocks();
  let answer;
  try {
    answer = await fetch(path, { cache: "no-store", redirect: "manual", credentials: "omit" });
  } catch {
    throw lose(elapsed(asked) < REFUSED);
  }
  if ([429, 503].includes(answer.status)) {
    throw new Failure(answer.status, { error: { message: "The server is busy. Try again in a moment." } });
  }
  const content = answer.ok ? await answer.arrayBuffer().catch(() => null) : null;
  if (!content || hex(await crypto.subtle.digest("SHA-256", content)) !== hash) throw lose(false);
  return new TextDecoder().decode(content);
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
  // The answer has no fixed form, so it is only a use, and `look` still asks each minute.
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
  tabs.postMessage({ alive: asked[1], isUse: true, session: own });
  return content;
}

/** The server gives no reason for the end. Only the page can know that the time was over, and not the account. */
function tellEnd(error) {
  hide();
  dispatchEvent(new CustomEvent("honk-signed-out", { detail: { error, isByTime: isOver() } }));
}

/** The name of the person, if the start page signed them in, and a value that no other account ever has, also not one with the same name. */
export async function whoIsIt() {
  const asked = clocks();
  const { name, account, age: seconds, home } = await call("/api/me");
  started = asked.map((time) => time - seconds * 1000);
  return { name, account, isLed: home === true };
}

/** The server knew the session, for a request from the time `asked`. The answer can be much later. */
function confirm(asked) {
  if (known && asked[0] >= known[0]) known = asked;
}

/** Drops all that runs for the session of this page. `isReplaced` says that a new sign-in is the reason. */
function stopSession(isReplaced = false) {
  if (isReplaced) replaced.add(current.signal);
  current.abort();
  current = new AbortController();
  renewal = known = used = started = kept = null;
}

tabs.onmessage = ({ data }) => {
  if (data.alive) {
    const late = Date.now() - data.alive;
    if (!known || late < 0) return;
    // One of the two tabs has an old session. Only the server knows which one.
    if (data.session !== own) return check();
    const asked = [performance.now() - late, data.alive];
    if (data.isUse && asked[1] > used[1]) used = asked;
    // A tab that was frozen gets old messages, and they confirm nothing.
    if (!data.isUse && late < ANSWER_TIME) confirm(asked);
    return;
  }
  makeWay(data);
};

/** The session of this page is over, or the browser has another one now. The data goes at once. `kind`
 * is "started", "left", "ended" or "expired". */
function makeWay(kind) {
  // During a sign-out, the page has no data, and still needs its key and the name of its session.
  if (isEnding) return;
  // The message can be about the session before this sign-in. The page has no data yet, and asks the
  // server before it goes on.
  if (entering) {
    inDoubt = true;
  } else {
    hide();
    stopSession(kind === "started");
    proof = own = "";
  }
  dispatchEvent(new CustomEvent("honk-other-tab", { detail: kind }));
}

/** Hides the data until the server confirms the session. The data and unsaved edits stay behind it. */
export function cover(text = "Checking your session") {
  if (!known) return;
  hide();
  isCovered = true;
  dispatchEvent(new CustomEvent("honk-cover", { detail: text }));
}

/** Use this only for a page without data. After a confirmation, this module does it. */
export function uncover() {
  isCovered = false;
  dispatchEvent(new CustomEvent("honk-cover", { detail: null }));
}

/** Nobody confirms the session, so its data must leave the page. The key stays for a new try. */
function drop() {
  hide();
  const isByTime = isOver();
  stopSession();
  proof = own = "";
  dispatchEvent(new CustomEvent("honk-unconfirmed", { detail: { isByTime } }));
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
  look(mine).finally(() => {
    if (checking === mine) checking = null;
    if (isCovered && isSeen() && !isAfterReturn(mine.asked) && !isLost) return check();
    // This question went out before something started to wait. A failed one covers the page, so this ends.
    if (waiting.size && !isCovered && !isLost) check();
  });
}

/**
 * Runs `work` in the moment when the server says yes to a question from after this call, on a page without
 * a cover. Use it before data leaves the page: the page can still be unaware that its session is over.
 * Behind a cover, it waits. It throws, and never runs `work`, when the data leaves the page first.
 */
export function whenConfirmed(work, signal) {
  const session = current.signal;
  return new Promise((done, fail) => {
    // A listener that stays would keep the file of an export in memory.
    const over = new AbortController();
    const stop = (error) => {
      waiting.delete(one);
      over.abort();
      fail(error);
    };
    const one = {
      from: clocks(),
      fail: stop,
      run() {
        waiting.delete(one);
        over.abort();
        try {
          done(work());
        } catch (error) {
          fail(error);
        }
      },
    };
    if (isLost || !known) return stop(new Failure(0));
    if (signal.aborted) return stop(signal.reason);
    waiting.add(one);
    session.addEventListener("abort", () => stop(new Failure(401)), { signal: over.signal });
    signal.addEventListener("abort", () => stop(signal.reason), { signal: over.signal });
    if (isOver()) drop();
    else check();
  });
}

/** Ends the wait of a file after 5 minutes, also when the server says yes all the time. */
function dropOld() {
  for (const one of [...waiting]) {
    if (elapsed(one.from) > GIVE_UP) one.fail(new Failure(0, { error: { message: "The file waited for more than 5 minutes, so the page threw it away. Export it again." } }));
  }
}

async function look({ asked, stop }) {
  const session = current.signal;
  // The last chance of an edit behind the cover.
  const isLast = isCovered && age(known) > GIVE_UP;
  let idle;
  try {
    const limit = AbortSignal.any([stop.signal, AbortSignal.timeout(ANSWER_TIME)]);
    const answer = await readNamed("/api/challenge", {}, "challenge", limit);
    idle = answer.idle;
    // The yes is for another session, for example of a person who signed in at another tab.
    if (answer.session !== own) return makeWay("started");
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
  // With one sign-in for several databases, a use of another one counts here too.
  if (Number.isSafeInteger(idle) && idle > 0) {
    const last = asked.map((time) => time - idle * 1000);
    if (used && last[1] > used[1]) used = last;
  }
  storeAgain(session);
  tabs.postMessage({ alive: asked[1], session: own });
  if (isCovered && isSeen() && isAfterReturn(asked)) uncover();
  if (isCovered) return;
  dropOld();
  for (const one of [...waiting]) if (asked[0] >= one.from[0]) one.run();
}

/**
 * Somebody can look at the page, so the cover can go. The browser can still call a page hidden after
 * the return of a person. Then only a real key or button counts, and only for the time of one answer.
 * The focus does not count: a hidden page can have it.
 */
export function isSeen() {
  return document.visibilityState === "visible" || age(touched) < ANSWER_TIME;
}

const isAfterReturn = (asked) => !returned || asked[0] >= returned[0];

/** The page is in sight again, so it needs a yes to a question from now on. */
function appear() {
  returned = clocks();
  comeBack();
}

/** Somebody uses the page, or can see it again. */
function comeBack() {
  if (!known) return;
  cover();
  if (isLost || isOver()) drop();
  else check();
}

setInterval(() => {
  if (!known) return;
  dropOld();
  // After a key uncovered a page that the browser calls hidden, no new event tells that the person left.
  if (!isCovered && document.visibilityState !== "visible" && age(touched) > LOOK_AGAIN) cover();
  // The page behind the message of a stopped server stays for a person who copies an edit, but not
  // longer than a session.
  if (isOver() || (isLost && isCovered)) return drop();
  if (isLost) return;
  if (age(known) > MOST) cover();
  if (age(known) > LOOK_AGAIN || (isCovered && isSeen())) check();
}, TICK);

// The cover comes when the page goes out of sight, so the first picture after a return has no data.
const goAway = () => {
  touched = null;
  cover();
};
document.addEventListener("visibilitychange", () => (document.visibilityState === "visible" ? appear() : goAway()));
document.addEventListener("freeze", goAway);
addEventListener("pagehide", goAway);
document.addEventListener("resume", appear);
addEventListener("pageshow", ({ persisted }) => persisted && appear());
// The browser can miss the event of a return, or send it late. Before `MOST`, the timer asks without a
// cover, so that nobody loses a key.
const notice = () => known && (isCovered || age(known) > MOST) && comeBack();
const touch = ({ isTrusted }) => {
  if (isTrusted) {
    // The first key or button on a page that nobody saw is a return too.
    if (isCovered && !isSeen()) returned = clocks();
    touched = clocks();
  }
  notice();
};
addEventListener("focus", notice);
addEventListener("pointerdown", touch, true);
addEventListener("keydown", touch, true);

/** Gets a new proof for the session. Returns false when the person must sign in. During a sign-in of this
 * page, it waits for the new session, and touches neither its key nor its requests. */
export function resume() {
  if (entering) return entering;
  if (!renewal) {
    const mine = renew().finally(() => renewal === mine && (renewal = null));
    renewal = mine;
  }
  return renewal;
}

/** The server takes the answer to a challenge for 30 seconds. After a sleep of the computer between the two
 * requests, the session can still be good, so the page then asks one more time with a new challenge. */
async function renew(isAgain = false) {
  const session = current.signal;
  const start = clocks();
  try {
    const { challenge, session: named } = await readNamed("/api/challenge", {}, "challenge");
    // The key in the storage can be from another person now. A request of this page must not go out again
    // with a proof of that person.
    if (own && named !== own) {
      makeWay("started");
      return false;
    }
    const key = leaving ?? kept ?? (await stored((keys) => keys.get("browser"), "readonly"));
    checkOpen(session);
    if (!key) return false;
    const text = new TextEncoder().encode(`${PURPOSE}\n${location.origin}\n${challenge}`);
    const signature = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, key, text);
    const asked = clocks();
    const answer = await readNamed("/api/resume", { challenge, signature: hex(signature) }, "proof", undefined, session);
    // A challenge is good for one session only.
    if (answer.session !== named) throw lose(false);
    proof = answer.proof;
    own = named;
    proofStart = asked;
    // During a sign-out, there is no data on the page, and the key must not come back.
    if (!isEnding) {
      known ??= used ??= asked;
      kept = key;
      storeAgain(session);
    }
    confirm(asked);
    return true;
  } catch (error) {
    // Nobody may take this for a missing session, and remove the key of the new one.
    if (replaced.has(session)) checkOpen(session);
    // The person must know why the session ended when another program changed the cookies.
    const isExpected = error.status === 401 && error.code !== "cookies_changed";
    if (error instanceof Failure && !isExpected) throw error;
    if (isExpected && !isAgain && !session.aborted && elapsed(start) > CHALLENGE) return renew(true);
    return false;
  }
}

/** Stores the key after a yes of the server for this session, because another tab can have removed it. */
async function storeAgain(session) {
  if (!kept) return;
  try {
    await store(kept);
  } catch {
    // The page still has its key, and the next yes tries it again.
  }
  // The session ended during this, so the key goes again. After a new sign-in, the place has the new key.
  if (session.aborted && !replaced.has(session)) await removeKey();
}

/** Says if this browser has all that a session needs. Nothing replaces a missing part. */
export function canSignIn() {
  return isSecureContext && Boolean(globalThis.crypto?.subtle && globalThis.indexedDB);
}

/** The only form of an address of `honk web-view`. */
export const ADDRESS = /^http:\/\/[0-9a-f]{32}\.localhost:[1-9]\d{0,4}\/$/;

/** Asks the server for the address of the start page, which signs people in, and for the place of this database in
 * its list. `home` is null when this page asks for the password itself. */
export async function findHome() {
  const { home, here } = (await read("/api/home", {})) ?? {};
  if (home !== null && !(ADDRESS.test(home) && Number.isSafeInteger(here))) throw lose(false);
  return { home, here };
}

/** Makes a new key and signs in. Without a place for the key, there is no sign-in. */
export const signIn = (name, password) => begin("/api/sign-in", { name, password });

/** The same with a code of the start page and the secret of this tab. */
export const signInWithCode = ({ code, secret }) => begin("/api/enter", { code, secret });

function begin(path, args) {
  const work = enter(path, args);
  const mine = work.then(() => true, () => false);
  entering = mine;
  return work.finally(() => entering === mine && (entering = null));
}

async function enter(path, args) {
  stopSession(true);
  own = "";
  inDoubt = false;
  const session = current.signal;
  const pair = await crypto.subtle.generateKey(ALGORITHM, false, ["sign"]);
  await store(pair.privateKey);
  const browser = hex(await crypto.subtle.exportKey("raw", pair.publicKey));
  const asked = clocks();
  const answer = await readNamed(path, { ...args, browser }, "proof", undefined, session);
  do {
    if (inDoubt) await checkNew(answer.session, session);
    // Another tab can have removed the key, or stored its own, before the cookie of this sign-in came.
    await store(pair.privateKey);
  } while (inDoubt);
  checkOpen(session);
  kept = pair.privateKey;
  proof = answer.proof;
  own = answer.session;
  known = used = started = proofStart = asked;
  // The cookie of another person can be new now, so no tab may go on with the data of the last one.
  tabs.postMessage("started");
  return answer.name;
}

/** Throws unless the server says that the browser still has the new session `named`. This comes before the page
 * stores its key again, because the place can have the key of another person now. */
async function checkNew(named, session) {
  inDoubt = false;
  let answer;
  try {
    answer = await readNamed("/api/challenge", {}, "challenge", undefined, session);
  } catch (error) {
    if (session.aborted || error.status !== 401) throw error;
    throw new Failure(401, { error: { message: "Your session ended. Sign in again." } });
  }
  if (answer.session === named) return;
  stopSession(true);
  checkOpen(session);
}

/**
 * Ends the session on the server. Without its confirmation, this throws, and the page can call it
 * again: the key leaves the storage at once, and stays in the memory of this page until then.
 */
export async function signOut() {
  // At another try, a tab can have a new session already. Its key and its data stay.
  if (!isEnding) {
    isEnding = true;
    leaving = kept;
    stopSession();
    tabs.postMessage("left");
    leaving ??= (await stored((keys) => keys.get("browser"), "readonly").catch(() => null)) ?? null;
    await removeKey();
  }
  try {
    await call("/api/sign-out");
  } catch (error) {
    // The server does not know this session any more, so it is over.
    if (!(error instanceof Failure) || error.status !== 401) throw error;
  }
  proof = own = "";
  leaving = null;
  isEnding = false;
}

/** Drops all that this page knows about a session. The key in the storage stays: another tab can have
 * stored it a moment ago for a sign-in. Without a session, the server tells the browser to remove it. */
export function reset() {
  stopSession();
  proof = own = "";
  leaving = null;
  isEnding = false;
}

/** The session is over on the server. This tells all tabs at once, and removes the key. */
export function endAll(isByTime = false) {
  tabs.postMessage(isByTime ? "expired" : "ended");
  reset();
  return removeKey();
}

const store = (key) => stored((keys) => keys.put(key, "browser"), "readwrite");

async function removeKey() {
  await new Promise((resolve) => {
    const request = indexedDB.deleteDatabase("honk");
    request.onsuccess = request.onerror = request.onblocked = resolve;
  });
}

function hex(buffer) {
  return Array.from(new Uint8Array(buffer), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function stored(work, mode) {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open("honk", 1);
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
